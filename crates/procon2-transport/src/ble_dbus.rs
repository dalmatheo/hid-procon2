use std::collections::HashMap;
use std::os::fd::OwnedFd as StdOwnedFd;

use procon2_protocol::{BLE_SERVICE_UUID, NS2_BLE_COMPANY_ID, PROCON2_ALT_PID, PROCON2_PID};
use zbus::zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, Proxy};

use crate::TransportError;

pub const BLUEZ_SERVICE: &str = "org.bluez";
pub const IFACE_ADAPTER: &str = "org.bluez.Adapter1";
pub const IFACE_DEVICE: &str = "org.bluez.Device1";
pub const IFACE_CHAR: &str = "org.bluez.GattCharacteristic1";
pub const IFACE_OBJ_MGR: &str = "org.freedesktop.DBus.ObjectManager";

pub type ManagedMap = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BleCandidate {
    pub path: String,
    pub address: String,
    pub name: Option<String>,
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

pub async fn get_managed_objects(conn: &Connection) -> Result<ManagedMap, TransportError> {
    let proxy = Proxy::new(conn, BLUEZ_SERVICE, "/", IFACE_OBJ_MGR).await?;
    Ok(proxy.call("GetManagedObjects", &()).await?)
}

pub fn find_adapter_path(objects: &ManagedMap) -> Option<String> {
    objects
        .iter()
        .find(|(_, ifaces)| ifaces.contains_key(IFACE_ADAPTER))
        .map(|(path, _)| path.as_str().to_string())
}

pub async fn start_le_discovery(conn: &Connection, adapter: &str) -> Result<(), TransportError> {
    let proxy = Proxy::new(conn, BLUEZ_SERVICE, adapter, IFACE_ADAPTER).await?;
    let mut filter: HashMap<&str, Value<'_>> = HashMap::new();
    filter.insert("Transport", Value::from("le"));
    filter.insert("DuplicateData", Value::from(false));
    proxy
        .call::<_, _, ()>("SetDiscoveryFilter", &(filter,))
        .await?;
    let _ = proxy.call::<_, _, ()>("StartDiscovery", &()).await;
    Ok(())
}

pub fn find_candidates(objects: &ManagedMap) -> Vec<BleCandidate> {
    let mut out = Vec::new();
    for (path, ifaces) in objects {
        let Some(props) = ifaces.get(IFACE_DEVICE) else {
            continue;
        };
        let uuids = extract_uuids(props);
        let mfg = extract_mfg_data(props);
        if !matches_switch2_ble(&uuids, &mfg) {
            continue;
        }
        let address = extract_string(props, "Address").unwrap_or_else(|| path.as_str().to_string());
        out.push(BleCandidate {
            path: path.as_str().to_string(),
            address,
            name: extract_string(props, "Name"),
        });
    }
    out
}

pub fn find_characteristics(objects: &ManagedMap, device_path: &str) -> HashMap<String, String> {
    let prefix = format!("{device_path}/");
    let mut chars = HashMap::new();
    for (path, ifaces) in objects {
        if !path.as_str().starts_with(&prefix) {
            continue;
        }
        let Some(props) = ifaces.get(IFACE_CHAR) else {
            continue;
        };
        if let Some(uuid) = extract_string(props, "UUID") {
            chars.insert(uuid.to_ascii_lowercase(), path.as_str().to_string());
        }
    }
    chars
}

pub async fn connect_device(conn: &Connection, path: &str) -> Result<(), TransportError> {
    let proxy = Proxy::new(conn, BLUEZ_SERVICE, path, IFACE_DEVICE).await?;
    proxy.call::<_, _, ()>("Connect", &()).await?;
    Ok(())
}

pub async fn disconnect_device(conn: &Connection, path: &str) -> Result<(), TransportError> {
    let proxy = Proxy::new(conn, BLUEZ_SERVICE, path, IFACE_DEVICE).await?;
    proxy.call::<_, _, ()>("Disconnect", &()).await?;
    Ok(())
}

pub async fn write_char_command(
    conn: &Connection,
    char_path: &str,
    data: &[u8],
) -> Result<(), TransportError> {
    let proxy = Proxy::new(conn, BLUEZ_SERVICE, char_path, IFACE_CHAR).await?;
    let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
    opts.insert("type", Value::from("command"));
    proxy
        .call::<_, _, ()>("WriteValue", &(data.to_vec(), opts))
        .await?;
    Ok(())
}

pub async fn acquire_notify_fd(
    conn: &Connection,
    char_path: &str,
) -> Result<(StdOwnedFd, u16), TransportError> {
    let proxy = Proxy::new(conn, BLUEZ_SERVICE, char_path, IFACE_CHAR).await?;
    let opts: HashMap<&str, Value<'_>> = HashMap::new();
    let (fd, mtu): (OwnedFd, u16) = proxy.call("AcquireNotify", &(opts,)).await?;
    Ok((StdOwnedFd::from(fd), mtu))
}

pub async fn start_notify(conn: &Connection, char_path: &str) -> Result<(), TransportError> {
    let proxy = Proxy::new(conn, BLUEZ_SERVICE, char_path, IFACE_CHAR).await?;
    proxy.call::<_, _, ()>("StartNotify", &()).await?;
    Ok(())
}

pub fn extract_string(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let val = props.get(key)?;
    String::try_from(val.try_clone().ok()?).ok()
}

fn extract_uuids(props: &HashMap<String, OwnedValue>) -> Vec<String> {
    let Some(val) = props.get("UUIDs") else {
        return Vec::new();
    };
    let Ok(cloned) = val.try_clone() else {
        return Vec::new();
    };
    Vec::<String>::try_from(cloned).unwrap_or_default()
}

fn extract_mfg_data(props: &HashMap<String, OwnedValue>) -> Vec<(u16, Vec<u8>)> {
    let Some(val) = props.get("ManufacturerData") else {
        return Vec::new();
    };
    let Ok(cloned) = val.try_clone() else {
        return Vec::new();
    };
    let Ok(map) = HashMap::<u16, OwnedValue>::try_from(cloned) else {
        return Vec::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| Vec::<u8>::try_from(v).ok().map(|b| (k, b)))
        .collect()
}
