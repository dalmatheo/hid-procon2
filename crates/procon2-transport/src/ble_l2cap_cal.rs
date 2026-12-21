use std::time::Duration;

use procon2_protocol::{
    ble_init_packets, enable_features, parse_spi_gyro_bias, parse_spi_response,
    parse_spi_stick_cal, parse_spi_user_stick_cal, set_player_leds, spi_read_command,
    ControllerCalibration, StickCalibration, Transport, FEATURE_MASK_FULL, SPI_ADDR_GYRO_BIAS,
    SPI_ADDR_LEFT_STICK, SPI_ADDR_RIGHT_STICK, SPI_ADDR_USER_LEFT_STICK, SPI_ADDR_USER_RIGHT_STICK,
};

use crate::ble_att::{
    encode_find_info, encode_mtu_req, encode_read_by_type, encode_write_cmd, encode_write_req,
    parse_find_info_cccd, parse_notification, parse_read_by_type_chars, select_att_handles,
    AttChar, ATT_OP_ERROR, ATT_OP_FIND_INFO_RSP, ATT_OP_MTU_RSP, ATT_OP_READ_BY_TYPE_RSP,
    ATT_OP_WRITE_RSP,
};
use crate::ble_l2cap::L2capAttClient;
use crate::TransportError;

const ATT_OP_TIMEOUT: Duration = Duration::from_secs(2);
const ATT_ACK_TIMEOUT: Duration = Duration::from_millis(120);
const ATT_SPI_TIMEOUT: Duration = Duration::from_millis(200);
const GATT_SETTLE_DELAY: Duration = Duration::from_millis(50);

pub async fn write_cccd(client: &mut L2capAttClient, handle: u16, enable: bool) {
    let val = if enable { [0x01, 0x00] } else { [0x00, 0x00] };
    if client.write_pdu(&encode_write_req(handle, &val)).is_ok() {
        let _ = wait_response(client, ATT_OP_WRITE_RSP).await;
    }
}

async fn wait_response(
    client: &mut L2capAttClient,
    expected: u8,
) -> Result<Vec<u8>, TransportError> {
    tokio::time::timeout(ATT_OP_TIMEOUT, async {
        loop {
            let pdu = client.read_pdu().await?;
            if pdu.first() == Some(&expected) {
                return Ok(pdu);
            }
            if pdu.first() == Some(&ATT_OP_ERROR) {
                return Err(TransportError::Protocol(format!("ATT error: {pdu:02x?}")));
            }
        }
    })
    .await
    .map_err(|_| TransportError::Timeout("ATT response"))?
}

pub async fn setup_att(client: &mut L2capAttClient, player: u8) -> ControllerCalibration {
    exchange_mtu(client).await;
    let chars = discover_chars(client).await;
    if !chars.is_empty() {
        client.handles = select_att_handles(&chars);
    }
    client.cmd_cccd = find_cccd(client, client.handles.cmd_notify).await;
    client.input_cccd = find_cccd(client, client.handles.input).await;
    tracing::info!(
        "L2CAP handles input=0x{:04x}(cccd=0x{:04x}) cmd_w=0x{:04x} cmd_n=0x{:04x}(cccd=0x{:04x}) rumble=0x{:04x}",
        client.handles.input, client.input_cccd, client.handles.cmd_write,
        client.handles.cmd_notify, client.cmd_cccd, client.handles.rumble
    );
    write_cccd(client, client.cmd_cccd, true).await;
    write_cccd(client, client.input_cccd, true).await;
    tokio::time::sleep(GATT_SETTLE_DELAY).await;
    init_and_calibrate(client, player).await
}

async fn exchange_mtu(client: &mut L2capAttClient) {
    let _ = client.write_pdu(&encode_mtu_req(247));
    if let Ok(pdu) = wait_response(client, ATT_OP_MTU_RSP).await {
        if pdu.len() >= 3 {
            let mtu = u16::from_le_bytes([pdu[1], pdu[2]]);
            tracing::info!("L2CAP ATT MTU negotiated: {mtu}");
        }
    }
}

async fn discover_chars(client: &mut L2capAttClient) -> Vec<AttChar> {
    let mut all = Vec::new();
    let mut start = 0x0001u16;
    while start <= 0x00ff {
        let req = encode_read_by_type(start, 0x00ff, 0x2803);
        if client.write_pdu(&req).is_err() {
            break;
        }
        let Ok(pdu) = wait_response(client, ATT_OP_READ_BY_TYPE_RSP).await else {
            break;
        };
        let batch = parse_read_by_type_chars(&pdu);
        let Some(last) = batch.last() else { break };
        let next = last.decl_handle.saturating_add(1);
        log_chars(&batch);
        all.extend(batch);
        if next <= start {
            break;
        }
        start = next;
    }
    all
}

fn log_chars(batch: &[AttChar]) {
    for ch in batch {
        tracing::info!(
            "L2CAP char decl=0x{:04x} val=0x{:04x} props=0x{:02x} uuid={}",
            ch.decl_handle,
            ch.value_handle,
            ch.props,
            ch.uuid
        );
    }
}

async fn find_cccd(client: &mut L2capAttClient, value_handle: u16) -> u16 {
    let start = value_handle.saturating_add(1);
    let end = value_handle.saturating_add(4);
    if client.write_pdu(&encode_find_info(start, end)).is_err() {
        return start;
    }
    match wait_response(client, ATT_OP_FIND_INFO_RSP).await {
        Ok(pdu) => parse_find_info_cccd(&pdu).unwrap_or(start),
        Err(_) => start,
    }
}

pub async fn init_and_calibrate(client: &mut L2capAttClient, player: u8) -> ControllerCalibration {
    for pkt in ble_init_packets(player) {
        send_cmd_ack(client, &pkt).await;
    }
    let cal = read_calibration(client).await;
    let enable = enable_features(Transport::Ble, FEATURE_MASK_FULL);
    send_cmd_ack(client, &enable).await;
    send_cmd_ack(client, &set_player_leds(Transport::Ble, player)).await;
    cal
}

async fn send_cmd_ack(client: &mut L2capAttClient, pkt: &[u8]) {
    let cmd_id = pkt.first().copied().unwrap_or(0);
    if let Err(err) = client.write_pdu(&encode_write_cmd(client.handles.cmd_write, pkt)) {
        tracing::warn!("L2CAP cmd 0x{cmd_id:02x} write failed: {err}");
        return;
    }
    let notify = client.handles.cmd_notify;
    let res = tokio::time::timeout(ATT_ACK_TIMEOUT, async {
        loop {
            let pdu = client.read_pdu().await.ok()?;
            if let Some((h, payload)) = parse_notification(&pdu) {
                if h == notify {
                    return Some(payload.to_vec());
                }
            }
        }
    })
    .await;
    match res {
        Ok(Some(ack)) => tracing::debug!("L2CAP cmd 0x{cmd_id:02x} ack ({}B)", ack.len()),
        _ => tracing::debug!("L2CAP cmd 0x{cmd_id:02x} ack timeout"),
    }
}

async fn read_calibration(client: &mut L2capAttClient) -> ControllerCalibration {
    let mut cal = ControllerCalibration::default();
    let l_user = spi_read_att(client, SPI_ADDR_USER_LEFT_STICK, 11)
        .await
        .and_then(|d| parse_spi_user_stick_cal(&d, true));
    let r_user = spi_read_att(client, SPI_ADDR_USER_RIGHT_STICK, 11)
        .await
        .and_then(|d| parse_spi_user_stick_cal(&d, false));
    if let Some(l) = resolve_stick(client, l_user, SPI_ADDR_LEFT_STICK, true).await {
        cal.left_stick = l;
    }
    if let Some(r) = resolve_stick(client, r_user, SPI_ADDR_RIGHT_STICK, false).await {
        cal.right_stick = r;
    }
    if let Some(bias) = spi_read_att(client, SPI_ADDR_GYRO_BIAS, 12)
        .await
        .and_then(|d| parse_spi_gyro_bias(&d))
    {
        cal.imu.gyro_bias = bias;
    }
    log_cal(&cal);
    cal
}

fn log_cal(cal: &ControllerCalibration) {
    tracing::info!(
        "BLE cal L=({},{}) R=({},{}) gyro={:?}",
        fmt_axis(cal.left_stick.x),
        fmt_axis(cal.left_stick.y),
        fmt_axis(cal.right_stick.x),
        fmt_axis(cal.right_stick.y),
        cal.imu.gyro_bias
    );
}

fn fmt_axis(a: procon2_protocol::StickAxisCal) -> String {
    format!("{}..{}..{}", a.min, a.center, a.max)
}

async fn resolve_stick(
    client: &mut L2capAttClient,
    user: Option<StickCalibration>,
    addr: u32,
    is_left: bool,
) -> Option<StickCalibration> {
    if user.is_some() {
        return user;
    }
    let data = spi_read_att(client, addr, 9).await?;
    parse_spi_stick_cal(&data, is_left)
}

async fn spi_read_att(client: &mut L2capAttClient, addr: u32, size: u8) -> Option<Vec<u8>> {
    let cmd = spi_read_command(Transport::Ble, addr, size);
    client
        .write_pdu(&encode_write_cmd(client.handles.cmd_write, &cmd))
        .ok()?;
    let notify = client.handles.cmd_notify;
    let res = tokio::time::timeout(ATT_SPI_TIMEOUT, async {
        loop {
            let pdu = client.read_pdu().await.ok()?;
            let Some((h, payload)) = parse_notification(&pdu) else {
                continue;
            };
            if h != notify {
                continue;
            }
            if let Some(slice) = parse_spi_response(payload, usize::from(size)) {
                return Some(slice.to_vec());
            }
        }
    })
    .await;
    res.ok().flatten()
}
