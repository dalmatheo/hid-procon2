use std::time::Duration;

use futures_util::StreamExt;
use procon2_protocol::{
    ble_init_packets, build_ble_rumble_report, build_ble_stop_report, parse_ble_report,
    ControllerCalibration, InputReport, RumblePair, BLE_CMD_NOTIFY_UUID, BLE_CMD_WRITE_UUID,
    BLE_RUMBLE_CMD_UUID, BLE_RUMBLE_WRITE_UUID,
};
use zbus::proxy::SignalStream;
use zbus::Connection;

use crate::ble_dbus::{
    find_adapter_info, find_candidates, get_managed_objects, list_characteristics,
    select_input_characteristic, start_le_discovery, subscribe_device_props,
    subscribe_interfaces_added, BleCandidate, GattCharInfo,
};
use crate::ble_gatt::{connect_device, disconnect_device, write_char_command};
use crate::ble_notify::{open_notify_stream, read_notify_raw, wait_disconnected, NotifyStream};
use crate::ble_spi::read_ble_calibration;
use crate::TransportError;

pub struct BleScanner {
    conn: Connection,
    added: Option<SignalStream<'static>>,
}

impl BleScanner {
    pub async fn connect() -> Result<Self, TransportError> {
        let conn = Connection::system().await?;
        let objects = get_managed_objects(&conn).await?;
        if let Some(adapter) = find_adapter_info(&objects) {
            let _ = start_le_discovery(&conn, &adapter.path).await;
        }
        let added = subscribe_interfaces_added(&conn).await.ok();
        Ok(Self { conn, added })
    }

    pub async fn scan(&self) -> Result<Vec<BleCandidate>, TransportError> {
        let objects = get_managed_objects(&self.conn).await?;
        Ok(find_candidates(&objects))
    }

    pub async fn wait_for_change(&mut self) {
        match &mut self.added {
            Some(stream) => {
                let _ = stream.next().await;
            }
            None => std::future::pending().await,
        }
    }

    pub async fn inspect_device(
        &self,
        cand: &BleCandidate,
    ) -> Result<Vec<GattCharInfo>, TransportError> {
        connect_device(&self.conn, &cand.path).await?;
        wait_for_characteristics(&self.conn, &cand.path).await
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }
}

pub struct BleController {
    conn: Connection,
    device_path: String,
    rumble_char: Option<String>,
    notify: NotifyStream,
    dev_props: Option<Box<SignalStream<'static>>>,
    rumble_counter: u8,
    buf: [u8; 128],
}

impl BleController {
    pub async fn connect(
        conn: Connection,
        candidate: &BleCandidate,
        player: u8,
    ) -> Result<(Self, ControllerCalibration), TransportError> {
        connect_device(&conn, &candidate.path).await?;
        let chars = wait_for_characteristics(&conn, &candidate.path).await?;
        let input_char = select_input_characteristic(&chars)
            .ok_or_else(|| TransportError::NotFound("BLE input notify characteristic".into()))?;
        let cmd_write = find_char_path(&chars, BLE_CMD_WRITE_UUID);
        let cmd_notify = find_char_path(&chars, BLE_CMD_NOTIFY_UUID);
        let rumble_char = find_char_path(&chars, BLE_RUMBLE_WRITE_UUID)
            .or_else(|| find_char_path(&chars, BLE_RUMBLE_CMD_UUID));
        let cal =
            init_and_calibrate(&conn, cmd_write.as_deref(), cmd_notify.as_deref(), player).await;
        let notify = open_notify_stream(&conn, &input_char).await?;
        let dev_props = subscribe_device_props(&conn, &candidate.path)
            .await
            .ok()
            .map(Box::new);
        Ok((
            Self {
                conn,
                device_path: candidate.path.clone(),
                rumble_char,
                notify,
                dev_props,
                rumble_counter: 0,
                buf: [0u8; 128],
            },
            cal,
        ))
    }

    pub async fn next_raw_frame(&mut self) -> Result<Vec<u8>, TransportError> {
        let notify = &mut self.notify;
        let buf = &mut self.buf;
        let props = &mut self.dev_props;
        tokio::select! {
            frame = read_notify_raw(notify, buf) => frame,
            _ = wait_disconnected(props) => Err(TransportError::Disconnected),
        }
    }

    pub async fn next_report(&mut self) -> Result<InputReport, TransportError> {
        loop {
            let bytes = self.next_raw_frame().await?;
            if let Some(report) = parse_ble_report(&bytes) {
                return Ok(report);
            }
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
        write_char_command(&self.conn, path, &build_ble_stop_report()).await
    }

    pub async fn disconnect(self) {
        let _ = disconnect_device(&self.conn, &self.device_path).await;
    }
}

fn find_char_path(chars: &[GattCharInfo], uuid: &str) -> Option<String> {
    let target = uuid.to_ascii_lowercase();
    chars
        .iter()
        .find(|c| c.uuid == target)
        .map(|c| c.path.clone())
}

async fn init_and_calibrate(
    conn: &Connection,
    cmd_write: Option<&str>,
    cmd_notify: Option<&str>,
    player: u8,
) -> ControllerCalibration {
    let Some(write_path) = cmd_write else {
        return ControllerCalibration::default();
    };
    for pkt in ble_init_packets(player) {
        let _ = write_char_command(conn, write_path, &pkt).await;
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    match cmd_notify {
        Some(notify_path) => read_ble_calibration(conn, write_path, notify_path).await,
        None => ControllerCalibration::default(),
    }
}

async fn wait_for_characteristics(
    conn: &Connection,
    device_path: &str,
) -> Result<Vec<GattCharInfo>, TransportError> {
    for _ in 0..10 {
        let objects = get_managed_objects(conn).await?;
        let chars = list_characteristics(&objects, device_path);
        if select_input_characteristic(&chars).is_some() {
            return Ok(chars);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Err(TransportError::NotFound("GATT services".into()))
}
