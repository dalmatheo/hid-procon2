use std::mem::size_of;
use std::path::PathBuf;

use procon2_protocol::{BLE_SERVICE_UUID, NINTENDO_VID, NS2_BLE_COMPANY_ID, PROCON2_PID};

use crate::ble_dbus::matches_switch2_ble;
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
