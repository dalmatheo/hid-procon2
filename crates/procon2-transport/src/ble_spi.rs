use std::collections::HashMap;
use std::time::Duration;

use futures_util::StreamExt;
use procon2_protocol::{
    parse_spi_gyro_bias, parse_spi_response, parse_spi_stick_cal, spi_read_command,
    ControllerCalibration, Transport, SPI_ADDR_GYRO_BIAS, SPI_ADDR_LEFT_STICK,
    SPI_ADDR_RIGHT_STICK, SPI_ADDR_USER_STICK,
};
use zbus::zvariant::OwnedValue;
use zbus::{Connection, Proxy};

use crate::ble_dbus::{BLUEZ_SERVICE, IFACE_CHAR, IFACE_PROPS};
use crate::ble_gatt::{start_notify, write_char_command};

const BLE_SPI_TIMEOUT: Duration = Duration::from_millis(150);

pub async fn read_ble_calibration(
    conn: &Connection,
    cmd_write: &str,
    cmd_notify: &str,
) -> ControllerCalibration {
    let mut cal = ControllerCalibration::default();
    let _ = start_notify(conn, cmd_notify).await;
    let Ok(proxy) = Proxy::new(conn, BLUEZ_SERVICE, cmd_notify.to_string(), IFACE_PROPS).await
    else {
        return cal;
    };
    let Ok(mut stream) = proxy.receive_signal("PropertiesChanged").await else {
        return cal;
    };
    let user = spi_read_ble(conn, cmd_write, &mut stream, SPI_ADDR_USER_STICK, 18).await;
    let left_user = user
        .as_deref()
        .and_then(|d| d.get(0..9))
        .and_then(|d| parse_spi_stick_cal(d, true));
    let right_user = user
        .as_deref()
        .and_then(|d| d.get(9..18))
        .and_then(|d| parse_spi_stick_cal(d, false));
    cal.left_stick = resolve_ble_stick(
        conn,
        cmd_write,
        &mut stream,
        left_user,
        SPI_ADDR_LEFT_STICK,
        true,
    )
    .await
    .unwrap_or(cal.left_stick);
    cal.right_stick = resolve_ble_stick(
        conn,
        cmd_write,
        &mut stream,
        right_user,
        SPI_ADDR_RIGHT_STICK,
        false,
    )
    .await
    .unwrap_or(cal.right_stick);
    if let Some(data) = spi_read_ble(conn, cmd_write, &mut stream, SPI_ADDR_GYRO_BIAS, 12).await {
        if let Some(bias) = parse_spi_gyro_bias(&data) {
            cal.imu.gyro_bias = bias;
        }
    }
    cal
}

async fn resolve_ble_stick(
    conn: &Connection,
    cmd_write: &str,
    stream: &mut zbus::proxy::SignalStream<'static>,
    user: Option<procon2_protocol::StickCalibration>,
    addr: u32,
    is_left: bool,
) -> Option<procon2_protocol::StickCalibration> {
    if user.is_some() {
        return user;
    }
    let data = spi_read_ble(conn, cmd_write, stream, addr, 9).await?;
    parse_spi_stick_cal(&data, is_left)
}

async fn spi_read_ble(
    conn: &Connection,
    cmd_write: &str,
    stream: &mut zbus::proxy::SignalStream<'static>,
    addr: u32,
    size: u8,
) -> Option<Vec<u8>> {
    let cmd = spi_read_command(Transport::Ble, addr, size);
    write_char_command(conn, cmd_write, &cmd).await.ok()?;
    let result = tokio::time::timeout(BLE_SPI_TIMEOUT, async {
        while let Some(msg) = stream.next().await {
            let Ok((iface, changed, _)): Result<
                (String, HashMap<String, OwnedValue>, Vec<String>),
                _,
            > = msg.body().deserialize() else {
                continue;
            };
            if iface != IFACE_CHAR {
                continue;
            }
            let Some(val) = changed.get("Value") else {
                continue;
            };
            let Ok(bytes) = Vec::<u8>::try_from(val.try_clone().ok()?) else {
                continue;
            };
            if let Some(slice) = parse_spi_response(&bytes, usize::from(size)) {
                return Some(slice.to_vec());
            }
        }
        None
    })
    .await;
    result.ok().flatten()
}
