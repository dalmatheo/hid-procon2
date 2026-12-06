use std::collections::HashMap;
use std::future::Future;
use std::os::fd::OwnedFd as StdOwnedFd;
use std::time::Duration;

use zbus::proxy::SignalStream;
use zbus::zvariant::{ObjectPath, OwnedFd, OwnedValue, Value};
use zbus::{Connection, Proxy};

use crate::ble_dbus::{
    find_adapter_info, get_managed_objects, BLUEZ_SERVICE, IFACE_ADAPTER, IFACE_BEARER_LE,
    IFACE_CHAR, IFACE_DEVICE, IFACE_OBJ_MGR, IFACE_PROPS,
};
use crate::TransportError;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub const DBUS_OP_TIMEOUT: Duration = Duration::from_secs(3);
pub const STOP_NOTIFY_TIMEOUT: Duration = Duration::from_secs(2);

pub async fn with_timeout<T, F>(
    dur: Duration,
    op: &'static str,
    fut: F,
) -> Result<T, TransportError>
where
    F: Future<Output = Result<T, TransportError>>,
{
    match tokio::time::timeout(dur, fut).await {
        Ok(res) => res,
        Err(_) => Err(TransportError::Timeout(op)),
    }
}

pub fn is_already_connected_err(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("already connected") || lower.contains("alreadyexists")
}

pub fn is_not_connected_err(msg: &str) -> bool {
    let l = msg.to_ascii_lowercase();
    l.contains("not connected")
        || l.contains("no matching connection")
        || l.contains("unknownobject")
}

pub fn is_already_notifying_err(msg: &str) -> bool {
    let l = msg.to_ascii_lowercase();
    l.contains("already notifying") || l.contains("in progress")
}

pub async fn connect_device(conn: &Connection, path: &str) -> Result<(), TransportError> {
    let le_res = call_connect(conn, path, IFACE_BEARER_LE, "Bearer.LE1.Connect").await;
    match le_res {
        Ok(()) => Ok(()),
        Err(TransportError::Dbus(err)) if is_missing_iface_err(&err.to_string()) => {
            call_connect(conn, path, IFACE_DEVICE, "Device1.Connect").await
        }
        Err(other) => Err(other),
    }
}

async fn call_connect(
    conn: &Connection,
    path: &str,
    iface: &str,
    op: &'static str,
) -> Result<(), TransportError> {
    let res = with_timeout(CONNECT_TIMEOUT, op, async {
        let proxy = Proxy::new(conn, BLUEZ_SERVICE, path, iface).await?;
        proxy.call::<_, _, ()>("Connect", &()).await?;
        Ok(())
    })
    .await;
    match res {
        Err(TransportError::Dbus(err)) if is_already_connected_err(&err.to_string()) => Ok(()),
        other => other,
    }
}

fn is_missing_iface_err(msg: &str) -> bool {
    let l = msg.to_ascii_lowercase();
    l.contains("unknowninterface") || l.contains("unknownmethod") || l.contains("unknownobject")
}

pub async fn pause_discovery_if_active(conn: &Connection) {
    let Ok(objects) = get_managed_objects(conn).await else {
        return;
    };
    let Some(info) = find_adapter_info(&objects).filter(|i| i.discovering) else {
        return;
    };
    let _ = with_timeout(DBUS_OP_TIMEOUT, "Adapter1.StopDiscovery", async {
        let proxy = Proxy::new(conn, BLUEZ_SERVICE, info.path, IFACE_ADAPTER).await?;
        proxy.call::<_, _, ()>("StopDiscovery", &()).await?;
        Ok(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(150)).await;
}

pub async fn disconnect_device(conn: &Connection, path: &str) -> Result<(), TransportError> {
    let res = with_timeout(DBUS_OP_TIMEOUT, "Device1.Disconnect", async {
        let proxy = Proxy::new(conn, BLUEZ_SERVICE, path, IFACE_DEVICE).await?;
        proxy.call::<_, _, ()>("Disconnect", &()).await?;
        Ok(())
    })
    .await;
    match res {
        Err(TransportError::Dbus(err)) if is_not_connected_err(&err.to_string()) => Ok(()),
        other => other,
    }
}

pub async fn set_device_alias(
    conn: &Connection,
    path: &str,
    alias: &str,
) -> Result<(), TransportError> {
    with_timeout(DBUS_OP_TIMEOUT, "Device1.Alias", async {
        let proxy = Proxy::new(conn, BLUEZ_SERVICE, path, IFACE_PROPS).await?;
        proxy
            .call::<_, _, ()>("Set", &(IFACE_DEVICE, "Alias", Value::from(alias)))
            .await?;
        Ok(())
    })
    .await
}

pub async fn remove_device(
    conn: &Connection,
    adapter_path: &str,
    device_path: &str,
) -> Result<(), TransportError> {
    let obj = ObjectPath::try_from(device_path)
        .map_err(|e| TransportError::NotFound(format!("invalid object path: {e}")))?;
    with_timeout(DBUS_OP_TIMEOUT, "Adapter1.RemoveDevice", async {
        let proxy = Proxy::new(conn, BLUEZ_SERVICE, adapter_path, IFACE_ADAPTER).await?;
        proxy.call::<_, _, ()>("RemoveDevice", &(obj,)).await?;
        Ok(())
    })
    .await
}

pub async fn device_is_connected(conn: &Connection, path: &str) -> bool {
    get_device_bool(conn, path, "Connected").await
}

pub async fn device_services_resolved(conn: &Connection, path: &str) -> bool {
    get_device_bool(conn, path, "ServicesResolved").await
}

async fn get_device_bool(conn: &Connection, path: &str, prop: &str) -> bool {
    let res = with_timeout(DBUS_OP_TIMEOUT, "Device1.Get", async {
        let proxy = Proxy::new(conn, BLUEZ_SERVICE, path, IFACE_PROPS).await?;
        let val: OwnedValue = proxy.call("Get", &(IFACE_DEVICE, prop)).await?;
        Ok(bool::try_from(val).unwrap_or(false))
    })
    .await;
    res.unwrap_or(false)
}

pub async fn write_char_command(
    conn: &Connection,
    char_path: &str,
    data: &[u8],
) -> Result<(), TransportError> {
    with_timeout(DBUS_OP_TIMEOUT, "GattCharacteristic1.WriteValue", async {
        let proxy = Proxy::new(conn, BLUEZ_SERVICE, char_path, IFACE_CHAR).await?;
        let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
        opts.insert("type", Value::from("command"));
        proxy
            .call::<_, _, ()>("WriteValue", &(data.to_vec(), opts))
            .await?;
        Ok(())
    })
    .await
}

pub async fn acquire_notify_fd(
    conn: &Connection,
    char_path: &str,
) -> Result<(StdOwnedFd, u16), TransportError> {
    with_timeout(
        DBUS_OP_TIMEOUT,
        "GattCharacteristic1.AcquireNotify",
        async {
            let proxy = Proxy::new(conn, BLUEZ_SERVICE, char_path, IFACE_CHAR).await?;
            let opts: HashMap<&str, Value<'_>> = HashMap::new();
            let (fd, mtu): (OwnedFd, u16) = proxy.call("AcquireNotify", &(opts,)).await?;
            Ok((StdOwnedFd::from(fd), mtu))
        },
    )
    .await
}

pub async fn start_notify(conn: &Connection, char_path: &str) -> Result<(), TransportError> {
    let res = with_timeout(DBUS_OP_TIMEOUT, "GattCharacteristic1.StartNotify", async {
        let proxy = Proxy::new(conn, BLUEZ_SERVICE, char_path, IFACE_CHAR).await?;
        proxy.call::<_, _, ()>("StartNotify", &()).await?;
        Ok(())
    })
    .await;
    match res {
        Err(TransportError::Dbus(err)) if is_already_notifying_err(&err.to_string()) => Ok(()),
        other => other,
    }
}

pub async fn stop_notify(conn: &Connection, char_path: &str) {
    let _ = with_timeout(
        STOP_NOTIFY_TIMEOUT,
        "GattCharacteristic1.StopNotify",
        async {
            let proxy = Proxy::new(conn, BLUEZ_SERVICE, char_path, IFACE_CHAR).await?;
            proxy.call::<_, _, ()>("StopNotify", &()).await?;
            Ok(())
        },
    )
    .await;
}

pub async fn subscribe_interfaces_added(
    conn: &Connection,
) -> Result<SignalStream<'static>, TransportError> {
    sub_signal(conn, "/", IFACE_OBJ_MGR, "InterfacesAdded").await
}

pub async fn subscribe_interfaces_removed(
    conn: &Connection,
) -> Result<SignalStream<'static>, TransportError> {
    sub_signal(conn, "/", IFACE_OBJ_MGR, "InterfacesRemoved").await
}

pub async fn subscribe_device_props(
    conn: &Connection,
    device_path: &str,
) -> Result<SignalStream<'static>, TransportError> {
    sub_signal(conn, device_path, IFACE_PROPS, "PropertiesChanged").await
}

async fn sub_signal(
    conn: &Connection,
    path: &str,
    iface: &str,
    member: &str,
) -> Result<SignalStream<'static>, TransportError> {
    let proxy = Proxy::new(conn, BLUEZ_SERVICE, path.to_string(), iface.to_string()).await?;
    Ok(proxy.receive_signal(member.to_string()).await?)
}
