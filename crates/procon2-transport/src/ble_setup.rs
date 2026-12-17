use std::time::Duration;

use procon2_protocol::{
    ble_init_packets, enable_features, set_player_leds, ControllerCalibration, Transport,
    BLE_CMD_NOTIFY_UUID, BLE_CMD_WRITE_UUID, FEATURE_MASK_FULL,
};
use zbus::proxy::SignalStream;
use zbus::Connection;

use crate::ble_dbus::{
    get_managed_objects, list_characteristics, needs_friendly_alias, select_input_characteristic,
    select_rumble_characteristic, subscribe_device_props, subscribe_interfaces_removed,
    BleCandidate, GattCharInfo, BLE_FRIENDLY_ALIAS,
};
use crate::ble_gatt::{
    connect_device, device_is_connected, device_services_resolved, disconnect_device,
    pause_discovery_if_active, set_device_alias, stop_notify,
};
use crate::ble_notify::{
    log_gatt_chars, open_cmd_notify_stream, open_notify_stream, read_notify_raw, wait_disconnected,
    NotifyStream,
};
use crate::ble_spi::{read_ble_calibration_on_stream, send_ble_command_ack};
use crate::TransportError;

const GATT_SETTLE_DELAY: Duration = Duration::from_millis(50);
const DBUS_CONNECT_TIMEOUT: Duration = Duration::from_secs(18);

pub struct DbusSession {
    pub conn: Connection,
    pub device_path: String,
    pub input_char: String,
    pub cmd_notify: Option<String>,
    pub rumble_char: Option<String>,
    pub notify: Option<NotifyStream>,
    pub dev_props: Option<Box<SignalStream<'static>>>,
    pub removed: Option<Box<SignalStream<'static>>>,
    pub buf: [u8; 128],
}

pub async fn next_dbus_frame(s: &mut DbusSession) -> Result<Vec<u8>, TransportError> {
    let Some(notify) = s.notify.as_mut() else {
        return Err(TransportError::Disconnected);
    };
    tokio::select! {
        frame = read_notify_raw(notify, &mut s.buf) => frame,
        _ = wait_disconnected(&mut s.dev_props, &mut s.removed, &s.device_path) => {
            Err(TransportError::Disconnected)
        }
    }
}

pub async fn disconnect_dbus_session(mut s: DbusSession) {
    s.notify = None;
    s.dev_props = None;
    s.removed = None;
    stop_notify(&s.conn, &s.input_char).await;
    if let Some(path) = s.cmd_notify.as_deref() {
        stop_notify(&s.conn, path).await;
    }
    let _ = disconnect_device(&s.conn, &s.device_path).await;
}

pub async fn connect_dbus_session(
    conn: &Connection,
    candidate: &BleCandidate,
    player: u8,
) -> Result<(DbusSession, ControllerCalibration), TransportError> {
    let res = match tokio::time::timeout(
        DBUS_CONNECT_TIMEOUT,
        connect_dbus_inner(conn, candidate, player),
    )
    .await
    {
        Ok(inner) => inner,
        Err(_) => Err(TransportError::Timeout("BLE connect")),
    };
    if res.is_err() {
        let _ = disconnect_device(conn, &candidate.path).await;
    }
    res
}

async fn connect_dbus_inner(
    conn: &Connection,
    candidate: &BleCandidate,
    player: u8,
) -> Result<(DbusSession, ControllerCalibration), TransportError> {
    ensure_connected(conn, candidate).await?;
    let chars = wait_for_characteristics(conn, &candidate.path).await?;
    let input_char = select_input_characteristic(&chars)
        .ok_or_else(|| TransportError::NotFound("BLE input notify characteristic".into()))?;
    let cmd_notify = find_char_path(&chars, BLE_CMD_NOTIFY_UUID);
    let cmd_write = find_char_path(&chars, BLE_CMD_WRITE_UUID);
    let (streams, cal) = setup_streams_and_init(
        conn,
        &candidate.path,
        &input_char,
        cmd_write.as_deref(),
        cmd_notify.as_deref(),
        player,
    )
    .await?;
    Ok((
        DbusSession {
            conn: conn.clone(),
            device_path: candidate.path.clone(),
            input_char,
            cmd_notify,
            rumble_char: select_rumble_characteristic(&chars),
            notify: Some(streams.notify),
            dev_props: streams.dev_props,
            removed: streams.removed,
            buf: [0u8; 128],
        },
        cal,
    ))
}

pub struct BleStreams {
    pub notify: NotifyStream,
    pub dev_props: Option<Box<SignalStream<'static>>>,
    pub removed: Option<Box<SignalStream<'static>>>,
}

pub async fn ensure_connected(
    conn: &Connection,
    cand: &BleCandidate,
) -> Result<(), TransportError> {
    if needs_friendly_alias(&cand.address, cand.alias.as_deref()) {
        let _ = set_device_alias(conn, &cand.path, BLE_FRIENDLY_ALIAS).await;
    }
    if !device_is_connected(conn, &cand.path).await {
        pause_discovery_if_active(conn).await;
        connect_device(conn, &cand.path).await?;
    }
    tracing::info!("BLE link connected for {}", cand.address);
    Ok(())
}

pub async fn setup_streams_and_init(
    conn: &Connection,
    device_path: &str,
    input_char: &str,
    cmd_write: Option<&str>,
    cmd_notify: Option<&str>,
    player: u8,
) -> Result<(BleStreams, ControllerCalibration), TransportError> {
    let mut cmd_stream = match cmd_notify {
        Some(p) => open_cmd_notify_stream(conn, p).await.ok(),
        None => None,
    };
    tracing::info!(
        "BLE chars input={input_char} cmd_w={cmd_write:?} cmd_n={cmd_notify:?} sub={}",
        cmd_stream.is_some()
    );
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
    let en = enable_features(Transport::Ble, FEATURE_MASK_FULL);
    send_ble_command_ack(conn, write_path, cmd_stream.as_deref_mut(), &en).await;
    let led = set_player_leds(Transport::Ble, player);
    send_ble_command_ack(conn, write_path, cmd_stream, &led).await;
    cal
}

pub async fn wait_for_characteristics(
    conn: &Connection,
    device_path: &str,
) -> Result<Vec<GattCharInfo>, TransportError> {
    let mut last_with_input = None;
    let mut last_chars = Vec::new();
    for attempt in 0..40 {
        let objects = get_managed_objects(conn).await?;
        let chars = list_characteristics(&objects, device_path);
        if select_input_characteristic(&chars).is_some() {
            if find_char_path(&chars, BLE_CMD_WRITE_UUID).is_some()
                || device_services_resolved(conn, device_path).await
            {
                log_gatt_chars("resolved", &chars, true);
                return Ok(chars);
            }
            last_with_input = Some(chars.clone());
        }
        if attempt >= 3 && !device_is_connected(conn, device_path).await {
            log_gatt_chars("disconnected", &chars, false);
            return Err(TransportError::Disconnected);
        }
        last_chars = chars;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    finish_gatt_wait(conn, device_path, last_with_input, last_chars).await
}

async fn finish_gatt_wait(
    conn: &Connection,
    device_path: &str,
    last_with_input: Option<Vec<GattCharInfo>>,
    last_chars: Vec<GattCharInfo>,
) -> Result<Vec<GattCharInfo>, TransportError> {
    if let Some(chars) = last_with_input {
        return Ok(chars);
    }
    let resolved = device_services_resolved(conn, device_path).await;
    log_gatt_chars("timeout", &last_chars, resolved);
    Err(TransportError::NotFound("GATT services".into()))
}
