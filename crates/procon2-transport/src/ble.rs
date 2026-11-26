use std::time::Duration;

use futures_util::StreamExt;
use procon2_protocol::{
    build_ble_rumble_report, build_ble_stop_report, parse_ble_report, ControllerCalibration,
    InputReport, RumblePair, BLE_CMD_NOTIFY_UUID, BLE_CMD_WRITE_UUID,
};
use zbus::proxy::SignalStream;
use zbus::Connection;

use crate::ble_dbus::{
    find_adapter_info, find_candidates, get_managed_objects, needs_friendly_alias,
    select_input_characteristic, select_rumble_characteristic, start_le_discovery,
    subscribe_interfaces_added, BleCandidate, GattCharInfo, BLE_FRIENDLY_ALIAS,
};
use crate::ble_gatt::{
    connect_device, device_is_connected, disconnect_device, remove_device, set_device_alias,
    stop_notify, write_char_command,
};
use crate::ble_notify::{read_notify_raw, wait_disconnected, NotifyStream};
use crate::ble_spi::{
    ensure_connected, find_char_path, setup_streams_and_init, wait_for_characteristics,
};
use crate::TransportError;

const BLE_CONNECT_TOTAL_TIMEOUT: Duration = Duration::from_secs(18);

pub struct BleScanner {
    conn: Connection,
    added: Option<SignalStream<'static>>,
}

impl BleScanner {
    pub async fn connect() -> Result<Self, TransportError> {
        let conn = Connection::system().await?;
        let objects = get_managed_objects(&conn).await?;
        if let Some(adapter) = find_adapter_info(&objects) {
            if adapter.powered {
                let _ = start_le_discovery(&conn, &adapter.path).await;
            }
        }
        let added = subscribe_interfaces_added(&conn).await.ok();
        Ok(Self { conn, added })
    }

    pub async fn scan(&self) -> Result<Vec<BleCandidate>, TransportError> {
        let objects = get_managed_objects(&self.conn).await?;
        if let Some(info) = find_adapter_info(&objects) {
            if info.powered && !info.discovering {
                let _ = start_le_discovery(&self.conn, &info.path).await;
            }
        }
        let cands = find_candidates(&objects);
        for cand in &cands {
            if needs_friendly_alias(&cand.address, cand.alias.as_deref()) {
                let _ = set_device_alias(&self.conn, &cand.path, BLE_FRIENDLY_ALIAS).await;
            }
        }
        Ok(cands)
    }

    pub async fn remove_stale_device(&self, device_path: &str) {
        let Ok(objects) = get_managed_objects(&self.conn).await else {
            return;
        };
        let Some(adapter) = find_adapter_info(&objects) else {
            return;
        };
        let is_paired = find_candidates(&objects)
            .iter()
            .find(|c| c.path == device_path)
            .is_some_and(|c| c.paired);
        if !is_paired {
            let _ = remove_device(&self.conn, &adapter.path, device_path).await;
        }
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
        if !device_is_connected(&self.conn, &cand.path).await {
            connect_device(&self.conn, &cand.path).await?;
        }
        wait_for_characteristics(&self.conn, &cand.path).await
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }
}

pub struct BleController {
    conn: Connection,
    device_path: String,
    input_char: String,
    cmd_notify: Option<String>,
    rumble_char: Option<String>,
    notify: Option<NotifyStream>,
    dev_props: Option<Box<SignalStream<'static>>>,
    removed: Option<Box<SignalStream<'static>>>,
    rumble_counter: u8,
    buf: [u8; 128],
}

impl BleController {
    pub async fn connect(
        conn: Connection,
        candidate: &BleCandidate,
        player: u8,
    ) -> Result<(Self, ControllerCalibration), TransportError> {
        let res = match tokio::time::timeout(
            BLE_CONNECT_TOTAL_TIMEOUT,
            connect_inner(&conn, candidate, player),
        )
        .await
        {
            Ok(inner) => inner,
            Err(_) => Err(TransportError::Timeout("BLE connect")),
        };
        if res.is_err() {
            let _ = disconnect_device(&conn, &candidate.path).await;
        }
        res
    }

    pub async fn next_raw_frame(&mut self) -> Result<Vec<u8>, TransportError> {
        let Some(notify) = self.notify.as_mut() else {
            return Err(TransportError::Disconnected);
        };
        let buf = &mut self.buf;
        let props = &mut self.dev_props;
        let removed = &mut self.removed;
        let path = self.device_path.as_str();
        tokio::select! {
            frame = read_notify_raw(notify, buf) => frame,
            _ = wait_disconnected(props, removed, path) => Err(TransportError::Disconnected),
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

    pub async fn disconnect(mut self) {
        let _ = self.stop_rumble().await;
        self.notify = None;
        self.dev_props = None;
        self.removed = None;
        stop_notify(&self.conn, &self.input_char).await;
        if let Some(path) = self.cmd_notify.as_deref() {
            stop_notify(&self.conn, path).await;
        }
        let _ = disconnect_device(&self.conn, &self.device_path).await;
    }
}

async fn connect_inner(
    conn: &Connection,
    candidate: &BleCandidate,
    player: u8,
) -> Result<(BleController, ControllerCalibration), TransportError> {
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
    let ctrl = BleController {
        conn: conn.clone(),
        device_path: candidate.path.clone(),
        input_char,
        cmd_notify,
        rumble_char: select_rumble_characteristic(&chars),
        notify: Some(streams.notify),
        dev_props: streams.dev_props,
        removed: streams.removed,
        rumble_counter: 0,
        buf: [0u8; 128],
    };
    Ok((ctrl, cal))
}
