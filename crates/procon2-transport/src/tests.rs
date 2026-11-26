use std::collections::HashMap;
use std::mem::size_of;
use std::path::PathBuf;

use procon2_protocol::{
    BLE_PROCON2_INPUT_UUID, BLE_PROCON2_OUTPUT_UUID, BLE_SERVICE_UUID, NINTENDO_VID,
    NS2_BLE_COMPANY_ID, PROCON2_PID,
};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use crate::ble_dbus::{
    extract_mfg_data, find_candidates, matches_switch2_ble, needs_friendly_alias,
    select_input_characteristic, select_rumble_characteristic, GattCharInfo, ManagedMap,
    IFACE_DEVICE,
};
use crate::ble_gatt::{is_already_connected_err, is_already_notifying_err, is_not_connected_err};
use crate::hotplug::{parse_uevent, HotplugEvent};
use crate::sysfs::format_usb_dev_path;
use crate::usbfs::{UsbdevfsBulkTransfer, UsbdevfsIoctl};
use crate::{DiscoveredDevice, TransportKind};

#[test]
fn usbfs_kernel_abi_sizes() {
    assert_eq!(size_of::<UsbdevfsBulkTransfer>(), 24);
    assert_eq!(size_of::<UsbdevfsIoctl>(), 16);
}

#[test]
fn uevent_parsing() {
    let add_usb = b"add@/devices/usb\0ACTION=add\0SUBSYSTEM=usb\0DEVNAME=bus/usb/001/004\0";
    assert_eq!(parse_uevent(add_usb), Some(HotplugEvent::Added));

    let rm_hid = b"remove@/devices/hidraw\0ACTION=remove\0SUBSYSTEM=hidraw\0";
    assert_eq!(parse_uevent(rm_hid), Some(HotplugEvent::Removed));

    let net = b"add@/devices/net\0ACTION=add\0SUBSYSTEM=net\0";
    assert_eq!(parse_uevent(net), None);
}

#[test]
fn sysfs_formatting_and_cal_keys() {
    assert_eq!(
        format_usb_dev_path(1, 7),
        PathBuf::from("/dev/bus/usb/001/007")
    );
    let dev = DiscoveredDevice {
        id: "usb-001-007".into(),
        kind: TransportKind::Usb,
        bus: 1,
        addr: 7,
        vendor: NINTENDO_VID,
        product: PROCON2_PID,
        serial: Some("ABC123".into()),
        usb_dev_path: format_usb_dev_path(1, 7),
        hidraw_path: None,
        evdev_path: None,
    };
    assert_eq!(dev.phys_path(), "usb-1-7");
    assert_eq!(dev.cal_key(), "057e:2069:ABC123");
}

#[test]
fn ble_matching_uuid_and_manufacturer() {
    assert!(matches_switch2_ble(&[BLE_SERVICE_UUID.to_uppercase()], &[]));
    assert!(matches_switch2_ble(
        &[],
        &[(NS2_BLE_COMPANY_ID, vec![0x01, 0x69, 0x20, 0x00])]
    ));
    assert!(matches_switch2_ble(
        &[],
        &[(NS2_BLE_COMPANY_ID, vec![0x01])]
    ));
    assert!(!matches_switch2_ble(
        &["00001800-0000-1000-8000-00805f9b34fb".into()],
        &[(0x004c, vec![0x02, 0x15])]
    ));
    assert!(!matches_switch2_ble(
        &[],
        &[(NS2_BLE_COMPANY_ID, vec![0x09, 0x20])]
    ));
}

#[test]
fn ble_input_characteristic_prefers_full_imu() {
    let chars = vec![
        GattCharInfo {
            uuid: procon2_protocol::BLE_INPUT_NOTIFY_UUID.to_string(),
            path: "/org/bluez/hci0/dev/service0008/char000a".into(),
            flags: vec!["read".into(), "notify".into()],
        },
        GattCharInfo {
            uuid: "ab7de9be-89fe-49ad-828f-118f09df7fd4".into(),
            path: "/org/bluez/hci0/dev/service0008/char000d".into(),
            flags: vec!["notify".into()],
        },
        GattCharInfo {
            uuid: BLE_PROCON2_INPUT_UUID.to_string(),
            path: "/org/bluez/hci0/dev/service0008/char000e".into(),
            flags: vec!["read".into(), "notify".into()],
        },
        GattCharInfo {
            uuid: BLE_PROCON2_OUTPUT_UUID.to_string(),
            path: "/org/bluez/hci0/dev/service0008/char0012".into(),
            flags: vec!["write-without-response".into()],
        },
        GattCharInfo {
            uuid: procon2_protocol::BLE_CMD_NOTIFY_UUID.to_string(),
            path: "/org/bluez/hci0/dev/service0008/char001a".into(),
            flags: vec!["notify".into()],
        },
    ];
    assert_eq!(
        select_input_characteristic(&chars).as_deref(),
        Some("/org/bluez/hci0/dev/service0008/char000e")
    );
    assert_eq!(
        select_input_characteristic(&chars[..2]).as_deref(),
        Some("/org/bluez/hci0/dev/service0008/char000d")
    );
    assert_eq!(
        select_input_characteristic(&chars[..1]).as_deref(),
        Some("/org/bluez/hci0/dev/service0008/char000a")
    );
    assert_eq!(select_input_characteristic(&chars[4..]), None);
    assert_eq!(
        select_rumble_characteristic(&chars).as_deref(),
        Some("/org/bluez/hci0/dev/service0008/char0012")
    );
}

#[test]
fn extract_mfg_data_unwraps_nested_zvariant_dict() {
    let payload: Vec<u8> = vec![0x01, 0x00, 0x03, 0x7e, 0x05, 0x69, 0x20, 0x00];
    let mut raw_map: HashMap<u16, Value<'_>> = HashMap::new();
    raw_map.insert(
        NS2_BLE_COMPANY_ID,
        Value::Value(Box::new(Value::from(payload.clone()))),
    );
    let wrapped = OwnedValue::try_from(Value::Value(Box::new(Value::from(raw_map)))).unwrap();
    let mut props: HashMap<String, OwnedValue> = HashMap::new();
    props.insert("ManufacturerData".into(), wrapped);
    props.insert(
        "Address".into(),
        OwnedValue::try_from(Value::from("AA:BB:CC:DD:EE:FF")).unwrap(),
    );
    assert_eq!(
        extract_mfg_data(&props),
        vec![(NS2_BLE_COMPANY_ID, payload)]
    );

    let mut ifaces = HashMap::new();
    ifaces.insert(IFACE_DEVICE.to_string(), props);
    let mut objects = ManagedMap::new();
    objects.insert(
        OwnedObjectPath::try_from("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF").unwrap(),
        ifaces,
    );
    let cands = find_candidates(&objects);
    assert_eq!(cands.len(), 1);
    assert_eq!(cands[0].address, "AA:BB:CC:DD:EE:FF");
    assert!(!cands[0].connected && !cands[0].paired);
}

#[test]
fn friendly_alias_detection_and_dbus_err_matching() {
    assert!(needs_friendly_alias("AA:BB:CC:DD:EE:FF", None));
    assert!(needs_friendly_alias("AA:BB:CC:DD:EE:FF", Some("  ")));
    assert!(needs_friendly_alias(
        "AA:BB:CC:DD:EE:FF",
        Some("aa-bb-cc-dd-ee-ff")
    ));
    assert!(!needs_friendly_alias(
        "AA:BB:CC:DD:EE:FF",
        Some("Nintendo Switch 2 Pro Controller")
    ));
    assert!(is_already_connected_err(
        "org.bluez.Error.Failed: Already Connected"
    ));
    assert!(is_not_connected_err("No matching connection for device"));
    assert!(is_not_connected_err(
        "org.freedesktop.DBus.Error.UnknownObject"
    ));
    assert!(is_already_notifying_err("Already notifying"));
    assert!(is_already_notifying_err("Operation already in progress"));
    assert!(!is_not_connected_err("Timeout"));
}
