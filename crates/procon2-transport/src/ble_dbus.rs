use std::collections::HashMap;

pub use crate::ble_gatt::{
    subscribe_device_props, subscribe_interfaces_added, subscribe_interfaces_removed,
};
use crate::ble_gatt::{with_timeout, DBUS_OP_TIMEOUT};
use crate::TransportError;
use procon2_protocol::{
    BLE_CMD_NOTIFY_UUID, BLE_INPUT_NOTIFY_UUID, BLE_PROCON2_INPUT_UUID, BLE_PROCON2_OUTPUT_UUID,
    BLE_RUMBLE_CMD_UUID, BLE_RUMBLE_WRITE_UUID, BLE_SERVICE_UUID, NS2_BLE_COMPANY_ID,
    PROCON2_ALT_PID, PROCON2_PID,
};

use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, Proxy};

pub const BLUEZ_SERVICE: &str = "org.bluez";
pub const IFACE_ADAPTER: &str = "org.bluez.Adapter1";
pub const IFACE_BEARER_LE: &str = "org.bluez.Bearer.LE1";
pub const IFACE_DEVICE: &str = "org.bluez.Device1";
pub const IFACE_CHAR: &str = "org.bluez.GattCharacteristic1";
pub const IFACE_OBJ_MGR: &str = "org.freedesktop.DBus.ObjectManager";
pub const IFACE_PROPS: &str = "org.freedesktop.DBus.Properties";
pub const BLE_FRIENDLY_ALIAS: &str = "Nintendo Switch 2 Pro Controller";

pub type ManagedMap = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterInfo {
    pub path: String,
    pub powered: bool,
    pub discovering: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BleCandidate {
    pub path: String,
    pub address: String,
    pub address_type_random: bool,
    pub name: Option<String>,
    pub alias: Option<String>,
    pub connected: bool,
    pub paired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GattCharInfo {
    pub uuid: String,
    pub path: String,
    pub flags: Vec<String>,
}

pub fn matches_switch2_ble(uuids: &[String], mfg_data: &[(u16, Vec<u8>)]) -> bool {
    if uuids
        .iter()
        .any(|u| u.eq_ignore_ascii_case(BLE_SERVICE_UUID))
    {
        return true;
    }
    mfg_data.iter().any(|(id, bytes)| {
        if *id != NS2_BLE_COMPANY_ID {
            return false;
        }
        bytes.len() < 2
            || bytes.windows(2).any(|w| {
                matches!(
                    u16::from_le_bytes([w[0], w[1]]),
                    PROCON2_PID | PROCON2_ALT_PID
                )
            })
    })
}

pub fn needs_friendly_alias(address: &str, alias: Option<&str>) -> bool {
    let Some(trimmed) = alias.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    trimmed
        .replace('-', ":")
        .eq_ignore_ascii_case(&address.trim().replace('-', ":"))
}

pub fn select_input_characteristic(chars: &[GattCharInfo]) -> Option<String> {
    let procon2 = BLE_PROCON2_INPUT_UUID.to_ascii_lowercase();
    let basic = BLE_INPUT_NOTIFY_UUID.to_ascii_lowercase();
    let excluded = [
        BLE_CMD_NOTIFY_UUID.to_ascii_lowercase(),
        basic.clone(),
        BLE_RUMBLE_WRITE_UUID.to_ascii_lowercase(),
        BLE_RUMBLE_CMD_UUID.to_ascii_lowercase(),
    ];
    let has_notify = |c: &&GattCharInfo| c.flags.iter().any(|f| f == "notify");
    chars
        .iter()
        .find(|c| c.uuid == procon2 && has_notify(c))
        .or_else(|| {
            chars.iter().find(|c| {
                has_notify(c) && c.uuid.starts_with("ab7de9be-") && !excluded.contains(&c.uuid)
            })
        })
        .or_else(|| chars.iter().find(|c| c.uuid == basic))
        .map(|c| c.path.clone())
}

pub fn select_rumble_characteristic(chars: &[GattCharInfo]) -> Option<String> {
    [
        BLE_PROCON2_OUTPUT_UUID,
        BLE_RUMBLE_CMD_UUID,
        BLE_RUMBLE_WRITE_UUID,
    ]
    .iter()
    .find_map(|u| {
        chars
            .iter()
            .find(|c| c.uuid.eq_ignore_ascii_case(u))
            .map(|c| c.path.clone())
    })
}

pub async fn get_managed_objects(conn: &Connection) -> Result<ManagedMap, TransportError> {
    with_timeout(DBUS_OP_TIMEOUT, "GetManagedObjects", async {
        let proxy = Proxy::new(conn, BLUEZ_SERVICE, "/", IFACE_OBJ_MGR).await?;
        Ok(proxy.call("GetManagedObjects", &()).await?)
    })
    .await
}

pub fn find_adapter_info(objects: &ManagedMap) -> Option<AdapterInfo> {
    objects.iter().find_map(|(path, ifaces)| {
        let props = ifaces.get(IFACE_ADAPTER)?;
        Some(AdapterInfo {
            path: path.as_str().to_string(),
            powered: extract_bool(props, "Powered").unwrap_or(false),
            discovering: extract_bool(props, "Discovering").unwrap_or(false),
        })
    })
}

pub async fn start_le_discovery(conn: &Connection, adapter: &str) -> Result<(), TransportError> {
    with_timeout(DBUS_OP_TIMEOUT, "Adapter1.StartDiscovery", async {
        let proxy = Proxy::new(conn, BLUEZ_SERVICE, adapter, IFACE_ADAPTER).await?;
        let mut filter: HashMap<&str, Value<'_>> = HashMap::new();
        filter.insert("Transport", Value::from("le"));
        filter.insert("DuplicateData", Value::from(true));
        proxy
            .call::<_, _, ()>("SetDiscoveryFilter", &(filter,))
            .await?;
        let _ = proxy.call::<_, _, ()>("StartDiscovery", &()).await;
        Ok(())
    })
    .await
}

pub fn find_candidates(objects: &ManagedMap) -> Vec<BleCandidate> {
    objects
        .iter()
        .filter_map(|(path, ifaces)| {
            let props = ifaces.get(IFACE_DEVICE)?;
            if !matches_switch2_ble(&extract_str_vec(props, "UUIDs"), &extract_mfg_data(props)) {
                return None;
            }
            let address =
                extract_string(props, "Address").unwrap_or_else(|| path.as_str().to_string());
            Some(BleCandidate {
                path: path.as_str().to_string(),
                address,
                address_type_random: extract_string(props, "AddressType").as_deref()
                    == Some("random"),
                name: extract_string(props, "Name"),
                alias: extract_string(props, "Alias"),
                connected: extract_bool(props, "Connected").unwrap_or(false),
                paired: extract_bool(props, "Paired").unwrap_or(false),
            })
        })
        .collect()
}

pub fn list_characteristics(objects: &ManagedMap, device_path: &str) -> Vec<GattCharInfo> {
    let prefix = format!("{device_path}/");
    let mut list: Vec<_> = objects
        .iter()
        .filter(|(path, _)| path.as_str().starts_with(&prefix))
        .filter_map(|(path, ifaces)| {
            let props = ifaces.get(IFACE_CHAR)?;
            let uuid = extract_string(props, "UUID")?;
            Some(GattCharInfo {
                uuid: uuid.to_ascii_lowercase(),
                path: path.as_str().to_string(),
                flags: extract_str_vec(props, "Flags"),
            })
        })
        .collect();
    list.sort_by(|a, b| a.path.cmp(&b.path));
    list
}

fn unwrap_value(mut v: Value<'_>) -> Value<'_> {
    while let Value::Value(inner) = v {
        v = *inner;
    }
    v
}

pub fn extract_bool(props: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    let inner = unwrap_value(props.get(key)?.try_clone().ok()?.into());
    bool::try_from(inner).ok()
}

pub fn extract_string(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let inner = unwrap_value(props.get(key)?.try_clone().ok()?.into());
    String::try_from(inner).ok()
}

pub fn extract_str_vec(props: &HashMap<String, OwnedValue>, key: &str) -> Vec<String> {
    props
        .get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<String>::try_from(unwrap_value(v.into())).ok())
        .unwrap_or_default()
}

pub fn extract_mfg_data(props: &HashMap<String, OwnedValue>) -> Vec<(u16, Vec<u8>)> {
    let Some(cloned) = props
        .get("ManufacturerData")
        .and_then(|v| v.try_clone().ok())
    else {
        return Vec::new();
    };
    let Ok(map) = HashMap::<u16, OwnedValue>::try_from(unwrap_value(cloned.into())) else {
        return Vec::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| {
            Vec::<u8>::try_from(unwrap_value(v.into()))
                .ok()
                .map(|b| (k, b))
        })
        .collect()
}
