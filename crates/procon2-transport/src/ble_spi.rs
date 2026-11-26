use std::collections::HashMap;
use std::time::Duration;

use futures_util::StreamExt;
use procon2_protocol::{
    ble_init_packets, parse_spi_gyro_bias, parse_spi_response, parse_spi_stick_cal,
    set_player_leds, spi_read_command, ControllerCalibration, StickCalibration, Transport,
    BLE_CMD_WRITE_UUID, SPI_ADDR_GYRO_BIAS, SPI_ADDR_LEFT_STICK, SPI_ADDR_RIGHT_STICK,
    SPI_ADDR_USER_STICK,
};
use zbus::proxy::SignalStream;
use zbus::zvariant::OwnedValue;
use zbus::Connection;

use crate::ble_dbus::{
    get_managed_objects, list_characteristics, needs_friendly_alias, select_input_characteristic,
    subscribe_device_props, subscribe_interfaces_removed, BleCandidate, GattCharInfo,
    BLE_FRIENDLY_ALIAS, IFACE_CHAR,
};
use crate::ble_gatt::{
    connect_device, device_is_connected, device_services_resolved, set_device_alias,
    write_char_command,
};
use crate::ble_notify::{open_cmd_notify_stream, open_notify_stream, NotifyStream};

const BLE_SPI_TIMEOUT: Duration = Duration::from_millis(150);
const BLE_ACK_TIMEOUT: Duration = Duration::from_millis(80);
const BLE_CMD_DELAY: Duration = Duration::from_millis(25);
const GATT_SETTLE_DELAY: Duration = Duration::from_millis(50);

pub struct BleStreams {
    pub notify: NotifyStream,
    pub dev_props: Option<Box<zbus::proxy::SignalStream<'static>>>,
    pub removed: Option<Box<zbus::proxy::SignalStream<'static>>>,
}

pub async fn send_ble_command_ack(
    conn: &Connection,
    cmd_write: &str,
    stream: Option<&mut SignalStream<'static>>,
    pkt: &[u8],
) {
    if write_char_command(conn, cmd_write, pkt).await.is_err() {
        return;
    }
    let Some(rx) = stream else {
        tokio::time::sleep(BLE_CMD_DELAY).await;
        return;
    };
    let _ = tokio::time::timeout(BLE_ACK_TIMEOUT, next_char_value(rx)).await;
}

pub async fn read_ble_calibration_on_stream(
    conn: &Connection,
    cmd_write: &str,
    stream: &mut SignalStream<'static>,
) -> ControllerCalibration {
    let mut cal = ControllerCalibration::default();
    let user = spi_read_ble(conn, cmd_write, stream, SPI_ADDR_USER_STICK, 18).await;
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

pub async fn ensure_connected(
    conn: &Connection,
    cand: &BleCandidate,
) -> Result<(), crate::TransportError> {
    if needs_friendly_alias(&cand.address, cand.alias.as_deref()) {
        let _ = set_device_alias(conn, &cand.path, BLE_FRIENDLY_ALIAS).await;
    }
    if !device_is_connected(conn, &cand.path).await {
        connect_device(conn, &cand.path).await?;
    }
    Ok(())
}

pub async fn setup_streams_and_init(
    conn: &Connection,
    device_path: &str,
    input_char: &str,
    cmd_write: Option<&str>,
    cmd_notify: Option<&str>,
    player: u8,
) -> Result<(BleStreams, ControllerCalibration), crate::TransportError> {
    let mut cmd_stream = match cmd_notify {
        Some(p) => open_cmd_notify_stream(conn, p).await.ok(),
        None => None,
    };
    let notify = open_notify_stream(conn, input_char).await?;
    tokio::time::sleep(GATT_SETTLE_DELAY).await;
    let cal = init_and_calibrate(conn, cmd_write, cmd_stream.as_mut(), player).await;
    drop(cmd_stream);
    let dev_props = subscribe_device_props(conn, device_path)
        .await
        .ok()
        .map(Box::new);
    let removed = subscribe_interfaces_removed(conn).await.ok().map(Box::new);
    Ok((
        BleStreams {
            notify,
            dev_props,
            removed,
        },
        cal,
    ))
}

pub fn find_char_path(chars: &[GattCharInfo], uuid: &str) -> Option<String> {
    chars
        .iter()
        .find(|c| c.uuid.eq_ignore_ascii_case(uuid))
        .map(|c| c.path.clone())
}

async fn init_and_calibrate(
    conn: &Connection,
    cmd_write: Option<&str>,
    mut cmd_stream: Option<&mut SignalStream<'static>>,
    player: u8,
) -> ControllerCalibration {
    let Some(write_path) = cmd_write else {
        return ControllerCalibration::default();
    };
    for pkt in ble_init_packets(player) {
        send_ble_command_ack(conn, write_path, cmd_stream.as_deref_mut(), &pkt).await;
    }
    let cal = match cmd_stream.as_deref_mut() {
        Some(stream) => read_ble_calibration_on_stream(conn, write_path, stream).await,
        None => ControllerCalibration::default(),
    };
    let led = set_player_leds(Transport::Ble, player);
    send_ble_command_ack(conn, write_path, cmd_stream, &led).await;
    cal
}

pub async fn wait_for_characteristics(
    conn: &Connection,
    device_path: &str,
) -> Result<Vec<GattCharInfo>, crate::TransportError> {
    let mut last_with_input = None;
    for _ in 0..40 {
        let objects = get_managed_objects(conn).await?;
        let chars = list_characteristics(&objects, device_path);
        if select_input_characteristic(&chars).is_some() {
            if find_char_path(&chars, BLE_CMD_WRITE_UUID).is_some()
                || device_services_resolved(conn, device_path).await
            {
                return Ok(chars);
            }
            last_with_input = Some(chars);
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    last_with_input.ok_or_else(|| crate::TransportError::NotFound("GATT services".into()))
}
