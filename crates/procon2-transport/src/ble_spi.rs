use std::collections::HashMap;
use std::time::Duration;

use futures_util::StreamExt;
use procon2_protocol::{
    parse_spi_gyro_bias, parse_spi_response, parse_spi_stick_cal, parse_spi_user_stick_cal,
    spi_read_command, ControllerCalibration, StickCalibration, Transport, SPI_ADDR_GYRO_BIAS,
    SPI_ADDR_LEFT_STICK, SPI_ADDR_RIGHT_STICK, SPI_ADDR_USER_LEFT_STICK, SPI_ADDR_USER_RIGHT_STICK,
};
use zbus::proxy::SignalStream;
use zbus::zvariant::OwnedValue;
use zbus::Connection;

use crate::ble_dbus::IFACE_CHAR;
use crate::ble_gatt::write_char_command;

const BLE_SPI_TIMEOUT: Duration = Duration::from_millis(150);
const BLE_ACK_TIMEOUT: Duration = Duration::from_millis(80);
const BLE_CMD_DELAY: Duration = Duration::from_millis(25);

pub async fn send_ble_command_ack(
    conn: &Connection,
    cmd_write: &str,
    stream: Option<&mut SignalStream<'static>>,
    pkt: &[u8],
) {
    let cmd_id = pkt.first().copied().unwrap_or(0);
    if let Err(err) = write_char_command(conn, cmd_write, pkt).await {
        tracing::warn!("ble cmd 0x{cmd_id:02x} write failed: {err}");
        return;
    }
    let Some(rx) = stream else {
        tokio::time::sleep(BLE_CMD_DELAY).await;
        return;
    };
    match tokio::time::timeout(BLE_ACK_TIMEOUT, next_char_value(rx)).await {
        Ok(Some(ack)) => tracing::debug!("ble cmd 0x{cmd_id:02x} ack ({}B)", ack.len()),
        _ => tracing::debug!("ble cmd 0x{cmd_id:02x} ack timeout"),
    }
}

#[derive(Default)]
pub struct InputRateTracker {
    start: Option<std::time::Instant>,
    count: u16,
    logged: u8,
}

impl InputRateTracker {
    pub fn record_frame(&mut self, payload: &[u8]) {
        if self.logged < 3 {
            self.logged += 1;
            let end = self.preview_len(payload.len());
            tracing::info!(
                "BLE L2CAP input frame #{} ({}B): {:02x?}",
                self.logged,
                payload.len(),
                &payload[..end]
            );
        }
        if self.count == 60 {
            return;
        }
        let now = std::time::Instant::now();
        let start = *self.start.get_or_insert(now);
        self.count += 1;
        if self.count == 60 {
            let elapsed = now.duration_since(start);
            let hz = 60.0 / elapsed.as_secs_f32().max(0.001);
            tracing::info!(
                "BLE L2CAP input rate: {:.0} Hz (60 frames in {} ms)",
                hz,
                elapsed.as_millis()
            );
        }
    }

    fn preview_len(&self, len: usize) -> usize {
        if self.logged == 1 {
            len
        } else {
            len.min(16)
        }
    }
}

pub async fn read_ble_calibration_on_stream(
    conn: &Connection,
    cmd_write: &str,
    stream: &mut SignalStream<'static>,
) -> ControllerCalibration {
    let mut cal = ControllerCalibration::default();
    let left_user = spi_read_ble(conn, cmd_write, stream, SPI_ADDR_USER_LEFT_STICK, 11)
        .await
        .and_then(|d| parse_spi_user_stick_cal(&d, true));
    let right_user = spi_read_ble(conn, cmd_write, stream, SPI_ADDR_USER_RIGHT_STICK, 11)
        .await
        .and_then(|d| parse_spi_user_stick_cal(&d, false));
    cal.left_stick = resolve_ble_stick(
        conn,
        cmd_write,
        stream,
        left_user,
        SPI_ADDR_LEFT_STICK,
        true,
    )
    .await
    .unwrap_or(cal.left_stick);
    cal.right_stick = resolve_ble_stick(
        conn,
        cmd_write,
        stream,
        right_user,
        SPI_ADDR_RIGHT_STICK,
        false,
    )
    .await
    .unwrap_or(cal.right_stick);
    if let Some(data) = spi_read_ble(conn, cmd_write, stream, SPI_ADDR_GYRO_BIAS, 12).await {
        if let Some(bias) = parse_spi_gyro_bias(&data) {
            cal.imu.gyro_bias = bias;
        }
    }
    cal
}

async fn resolve_ble_stick(
    conn: &Connection,
    cmd_write: &str,
    stream: &mut SignalStream<'static>,
    user: Option<StickCalibration>,
    addr: u32,
    is_left: bool,
) -> Option<StickCalibration> {
    if user.is_some() {
        return user;
    }
    let data = spi_read_ble(conn, cmd_write, stream, addr, 9).await?;
    parse_spi_stick_cal(&data, is_left)
}

async fn spi_read_ble(
    conn: &Connection,
    cmd_write: &str,
    stream: &mut SignalStream<'static>,
    addr: u32,
    size: u8,
) -> Option<Vec<u8>> {
    let cmd = spi_read_command(Transport::Ble, addr, size);
    write_char_command(conn, cmd_write, &cmd).await.ok()?;
    let res = tokio::time::timeout(BLE_SPI_TIMEOUT, async {
        while let Some(bytes) = next_char_value(stream).await {
            if let Some(slice) = parse_spi_response(&bytes, usize::from(size)) {
                return Some(slice.to_vec());
            }
        }
        None
    })
    .await;
    res.ok().flatten()
}

async fn next_char_value(stream: &mut SignalStream<'static>) -> Option<Vec<u8>> {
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
                return Some(bytes);
            }
        }
    }
    None
}

pub fn check_so_error(fd: libc::c_int) -> Result<(), crate::TransportError> {
    let mut so_err: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    let ptr = (&mut so_err as *mut libc::c_int).cast();
    // SAFETY: Checking SO_ERROR on owned L2CAP socket fd.
    let rc = unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_ERROR, ptr, &mut len) };
    if rc < 0 {
        return Err(crate::TransportError::Io(std::io::Error::last_os_error()));
    }
    if so_err != 0 {
        return Err(crate::TransportError::Io(
            std::io::Error::from_raw_os_error(so_err),
        ));
    }
    Ok(())
}

pub fn map_sock_err(err: std::io::Error) -> crate::TransportError {
    match err.raw_os_error() {
        Some(
            libc::ENOTCONN
            | libc::ECONNRESET
            | libc::ECONNABORTED
            | libc::ETIMEDOUT
            | libc::EHOSTDOWN
            | libc::EHOSTUNREACH
            | libc::ENODEV
            | libc::EPIPE
            | libc::ESHUTDOWN,
        ) => crate::TransportError::Disconnected,
        _ => crate::TransportError::Io(err),
    }
}

pub fn start_connect(
    fd: libc::c_int,
    dst: &crate::ble_l2cap::SockAddrL2,
) -> Result<(), crate::TransportError> {
    let len = std::mem::size_of::<crate::ble_l2cap::SockAddrL2>() as libc::socklen_t;
    let ptr = (dst as *const crate::ble_l2cap::SockAddrL2).cast();
    // SAFETY: Valid socket fd and initialized SockAddrL2 destination.
    let rc = unsafe { libc::connect(fd, ptr, len) };
    if rc == 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EINPROGRESS) {
        return Ok(());
    }
    Err(crate::TransportError::Io(err))
}

pub async fn wait_connected(
    fd: &tokio::io::unix::AsyncFd<std::os::fd::OwnedFd>,
) -> Result<(), crate::TransportError> {
    tokio::time::timeout(Duration::from_secs(10), async {
        let _guard = fd.writable().await?;
        check_so_error(std::os::fd::AsRawFd::as_raw_fd(fd))
    })
    .await
    .map_err(|_| crate::TransportError::Timeout("L2CAP connect"))?
}
