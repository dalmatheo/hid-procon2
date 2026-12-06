use std::collections::HashMap;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};

use futures_util::StreamExt;
use tokio::io::unix::AsyncFd;
use zbus::proxy::SignalStream;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{Connection, Proxy};

use crate::ble_dbus::{BLUEZ_SERVICE, IFACE_CHAR, IFACE_DEVICE, IFACE_PROPS};
use crate::ble_gatt::{acquire_notify_fd, start_notify};
use crate::TransportError;

pub enum NotifyStream {
    Dbus(Box<SignalStream<'static>>),
    Fd(AsyncFd<OwnedFd>),
}

pub async fn open_notify_stream(
    conn: &Connection,
    char_path: &str,
) -> Result<NotifyStream, TransportError> {
    if start_notify(conn, char_path).await.is_ok() {
        let proxy = Proxy::new(conn, BLUEZ_SERVICE, char_path.to_string(), IFACE_PROPS).await?;
        let stream = proxy.receive_signal("PropertiesChanged").await?;
        return Ok(NotifyStream::Dbus(Box::new(stream)));
    }
    let (owned, _) = acquire_notify_fd(conn, char_path).await?;
    set_nonblocking(owned.as_raw_fd())?;
    // SAFETY: OwnedFd owns the BlueZ notify socket for AsyncFd lifetime.
    let async_fd = unsafe { AsyncFd::register(owned) }.map_err(|e| e.into_parts().1)?;
    Ok(NotifyStream::Fd(async_fd))
}

pub async fn open_cmd_notify_stream(
    conn: &Connection,
    char_path: &str,
) -> Result<SignalStream<'static>, TransportError> {
    start_notify(conn, char_path).await?;
    let proxy = Proxy::new(conn, BLUEZ_SERVICE, char_path.to_string(), IFACE_PROPS).await?;
    Ok(proxy.receive_signal("PropertiesChanged").await?)
}

pub async fn read_notify_raw(
    notify: &mut NotifyStream,
    buf: &mut [u8],
) -> Result<Vec<u8>, TransportError> {
    match notify {
        NotifyStream::Fd(fd) => read_notify_fd(fd, buf).await,
        NotifyStream::Dbus(stream) => read_notify_signal(stream).await,
    }
}

async fn read_notify_fd(
    fd: &mut AsyncFd<OwnedFd>,
    buf: &mut [u8],
) -> Result<Vec<u8>, TransportError> {
    loop {
        let mut guard = fd.readable().await?;
        // SAFETY: fd owns a valid non-blocking notify socket.
        let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        if n == 0 {
            return Err(TransportError::Disconnected);
        }
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::WouldBlock {
                guard.clear_ready();
                continue;
            }
            return Err(TransportError::Io(err));
        }
        guard.retain_ready();
        return Ok(buf[..n as usize].to_vec());
    }
}

async fn read_notify_signal(stream: &mut SignalStream<'static>) -> Result<Vec<u8>, TransportError> {
    while let Some(msg) = stream.next().await {
        let Ok((iface, changed, _)): Result<(String, HashMap<String, OwnedValue>, Vec<String>), _> =
            msg.body().deserialize()
        else {
            continue;
        };
        if iface != IFACE_CHAR {
            continue;
        }
        if let Some(val) = changed.get("Value") {
            if let Ok(bytes) = val.try_clone().and_then(Vec::<u8>::try_from) {
                return Ok(bytes);
            }
        }
    }
    Err(TransportError::Disconnected)
}

pub async fn wait_disconnected(
    props: &mut Option<Box<SignalStream<'static>>>,
    removed: &mut Option<Box<SignalStream<'static>>>,
    device_path: &str,
) {
    tokio::select! {
        _ = wait_props_disconnected(props) => {}
        _ = wait_iface_removed(removed, device_path) => {}
    }
}

async fn wait_props_disconnected(props: &mut Option<Box<SignalStream<'static>>>) {
    let Some(stream) = props else {
        std::future::pending::<()>().await;
        return;
    };
    while let Some(msg) = stream.next().await {
        let Ok((iface, changed, _)): Result<(String, HashMap<String, OwnedValue>, Vec<String>), _> =
            msg.body().deserialize()
        else {
            continue;
        };
        if iface != IFACE_DEVICE {
            continue;
        }
        if changed
            .get("Connected")
            .and_then(|v| v.try_clone().ok())
            .and_then(|v| bool::try_from(v).ok())
            == Some(false)
        {
            return;
        }
    }
}

async fn wait_iface_removed(removed: &mut Option<Box<SignalStream<'static>>>, device_path: &str) {
    let Some(stream) = removed else {
        std::future::pending::<()>().await;
        return;
    };
    while let Some(msg) = stream.next().await {
        let Ok((path, _ifaces)): Result<(OwnedObjectPath, Vec<String>), _> =
            msg.body().deserialize()
        else {
            continue;
        };
        if path.as_str() == device_path {
            return;
        }
    }
}

fn set_nonblocking(fd: libc::c_int) -> io::Result<()> {
    // SAFETY: Standard fcntl F_GETFL/F_SETFL to enable O_NONBLOCK on owned fd.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Setting O_NONBLOCK on owned notify socket fd.
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn log_gatt_chars(stage: &str, chars: &[crate::ble_dbus::GattCharInfo], resolved: bool) {
    let summary: Vec<String> = chars
        .iter()
        .map(|c| format!("{} {:?}", c.uuid, c.flags))
        .collect();
    if resolved && !chars.is_empty() {
        tracing::info!(
            "GATT {stage}: {} chars (resolved={resolved}): {summary:?}",
            chars.len()
        );
    } else {
        tracing::warn!(
            "GATT {stage}: {} chars (resolved={resolved}): {summary:?}",
            chars.len()
        );
    }
}
