use std::collections::HashMap;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::time::Duration;

use futures_util::StreamExt;
use procon2_protocol::{
    ble_init_packets, build_ble_rumble_report, build_ble_stop_report, parse_ble_report,
    InputReport, RumblePair, BLE_CMD_WRITE_UUID, BLE_INPUT_NOTIFY_UUID, BLE_RUMBLE_CMD_UUID,
    BLE_RUMBLE_WRITE_UUID,
};
use tokio::io::unix::AsyncFd;
use zbus::{Connection, Proxy};

use crate::ble_dbus::{
    acquire_notify_fd, connect_device, disconnect_device, find_adapter_path, find_candidates,
    find_characteristics, get_managed_objects, start_le_discovery, start_notify,
    write_char_command, BleCandidate, IFACE_CHAR,
};
use crate::TransportError;

pub struct BleScanner {
    conn: Connection,
}

impl BleScanner {
    pub async fn connect() -> Result<Self, TransportError> {
        let conn = Connection::system().await?;
        let objects = get_managed_objects(&conn).await?;
        if let Some(adapter) = find_adapter_path(&objects) {
            let _ = start_le_discovery(&conn, &adapter).await;
        }
        Ok(Self { conn })
    }

    pub async fn scan(&self) -> Result<Vec<BleCandidate>, TransportError> {
        let objects = get_managed_objects(&self.conn).await?;
        Ok(find_candidates(&objects))
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }
}

enum NotifyStream {
    Fd(AsyncFd<OwnedFd>),
    Dbus(Box<zbus::proxy::SignalStream<'static>>),
}

pub struct BleController {
    conn: Connection,
    device_path: String,
    rumble_char: Option<String>,
    notify: NotifyStream,
    rumble_counter: u8,
    buf: [u8; 128],
}

impl BleController {
    pub async fn connect(
        conn: Connection,
        candidate: &BleCandidate,
        player: u8,
    ) -> Result<Self, TransportError> {
        connect_device(&conn, &candidate.path).await?;
        let chars = wait_for_characteristics(&conn, &candidate.path).await?;
        let input_char = chars
            .get(&BLE_INPUT_NOTIFY_UUID.to_ascii_lowercase())
            .cloned()
            .ok_or_else(|| TransportError::NotFound("BLE input notify characteristic".into()))?;
        let cmd_char = chars.get(&BLE_CMD_WRITE_UUID.to_ascii_lowercase()).cloned();
        let rumble_char = chars
            .get(&BLE_RUMBLE_WRITE_UUID.to_ascii_lowercase())
            .or_else(|| chars.get(&BLE_RUMBLE_CMD_UUID.to_ascii_lowercase()))
            .cloned();
        if let Some(path) = cmd_char.as_deref() {
            for pkt in ble_init_packets(player) {
                let _ = write_char_command(&conn, path, &pkt).await;
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        }
        let notify = open_notify_stream(&conn, &input_char).await?;
        Ok(Self {
            conn,
            device_path: candidate.path.clone(),
            rumble_char,
            notify,
            rumble_counter: 0,
            buf: [0u8; 128],
        })
    }

    pub async fn next_report(&mut self) -> Result<InputReport, TransportError> {
        match &mut self.notify {
            NotifyStream::Fd(fd) => read_notify_fd(fd, &mut self.buf).await,
            NotifyStream::Dbus(stream) => read_notify_signal(stream).await,
        }
    }

    pub async fn send_rumble(&mut self, pair: RumblePair) -> Result<(), TransportError> {
        let Some(path) = self.rumble_char.as_deref() else {
            return Ok(());
        };
        let pkt = build_ble_rumble_report(pair, self.rumble_counter);
        self.rumble_counter = self.rumble_counter.wrapping_add(1) & 0x0f;
        write_char_command(&self.conn, path, &pkt).await
    }

    pub async fn stop_rumble(&mut self) -> Result<(), TransportError> {
        let Some(path) = self.rumble_char.as_deref() else {
            return Ok(());
        };
        let pkt = build_ble_stop_report();
        write_char_command(&self.conn, path, &pkt).await
    }

    pub async fn disconnect(self) {
        let _ = disconnect_device(&self.conn, &self.device_path).await;
    }
}

async fn wait_for_characteristics(
    conn: &Connection,
    device_path: &str,
) -> Result<HashMap<String, String>, TransportError> {
    for _ in 0..10 {
        let objects = get_managed_objects(conn).await?;
        let chars = find_characteristics(&objects, device_path);
        if chars.contains_key(&BLE_INPUT_NOTIFY_UUID.to_ascii_lowercase()) {
            return Ok(chars);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Err(TransportError::NotFound("GATT services".into()))
}

async fn open_notify_stream(
    conn: &Connection,
    char_path: &str,
) -> Result<NotifyStream, TransportError> {
    if let Ok((owned, _mtu)) = acquire_notify_fd(conn, char_path).await {
        set_nonblocking(owned.as_raw_fd())?;
        // SAFETY: OwnedFd owns the BlueZ notify socket for AsyncFd lifetime.
        let async_fd = unsafe { AsyncFd::register(owned) }.map_err(|e| e.into_parts().1)?;
        return Ok(NotifyStream::Fd(async_fd));
    }
    start_notify(conn, char_path).await?;
    let proxy = Proxy::new(
        conn,
        "org.bluez",
        char_path.to_string(),
        "org.freedesktop.DBus.Properties",
    )
    .await?;
    let stream = proxy.receive_signal("PropertiesChanged").await?;
    Ok(NotifyStream::Dbus(Box::new(stream)))
}

async fn read_notify_fd(
    async_fd: &mut AsyncFd<OwnedFd>,
    buf: &mut [u8],
) -> Result<InputReport, TransportError> {
    loop {
        let mut guard = async_fd.readable().await?;
        // SAFETY: async_fd owns a valid non-blocking seqpacket/socket fd.
        let n = unsafe { libc::read(async_fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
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
        if let Some(report) = parse_ble_report(&buf[..n as usize]) {
            return Ok(report);
        }
    }
}

async fn read_notify_signal(
    stream: &mut zbus::proxy::SignalStream<'static>,
) -> Result<InputReport, TransportError> {
    while let Some(msg) = stream.next().await {
        let Ok((iface, changed, _)): Result<
            (
                String,
                HashMap<String, zbus::zvariant::OwnedValue>,
                Vec<String>,
            ),
            _,
        > = msg.body().deserialize() else {
            continue;
        };
        if iface != IFACE_CHAR {
            continue;
        }
        if let Some(val) = changed.get("Value") {
            if let Ok(bytes) =
                Vec::<u8>::try_from(val.try_clone().unwrap_or_else(|_| val.to_owned()))
            {
                if let Some(report) = parse_ble_report(&bytes) {
                    return Ok(report);
                }
            }
        }
    }
    Err(TransportError::Disconnected)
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
