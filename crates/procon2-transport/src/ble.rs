use std::time::Duration;

use futures_util::StreamExt;
use procon2_protocol::{
    build_ble_rumble_report, build_ble_stop_report, parse_ble_report, ControllerCalibration,
    InputReport, RumblePair,
};
use zbus::proxy::SignalStream;
use zbus::Connection;

use crate::ble_dbus::{
    find_adapter_info, find_candidates, get_managed_objects, needs_friendly_alias,
    start_le_discovery, subscribe_interfaces_added, BleCandidate, GattCharInfo, BLE_FRIENDLY_ALIAS,
};
use crate::ble_gatt::{
    connect_device, device_is_connected, pause_discovery_if_active, remove_device,
    set_device_alias, write_char_command,
};
use crate::ble_l2cap::L2capAttClient;
use crate::ble_setup::{
    connect_dbus_session, disconnect_dbus_session, next_dbus_frame, wait_for_characteristics,
    DbusSession,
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

enum BleBackend {
    L2cap(L2capAttClient),
    Dbus(DbusSession),
}

pub struct BleController {
    backend: BleBackend,
    rumble_counter: u8,
}

impl BleController {
    pub async fn connect(
        conn: Connection,
        candidate: &BleCandidate,
        player: u8,
    ) -> Result<(Self, ControllerCalibration), TransportError> {
        if needs_friendly_alias(&candidate.address, candidate.alias.as_deref()) {
            let _ = set_device_alias(&conn, &candidate.path, BLE_FRIENDLY_ALIAS).await;
        }
        pause_discovery_if_active(&conn).await;
        if candidate.connected {
            let (s, cal) = connect_dbus_session(&conn, candidate, player).await?;
            return Ok((
                Self {
                    backend: BleBackend::Dbus(s),
                    rumble_counter: 0,
                },
                cal,
            ));
        }
        connect_l2cap(candidate, player).await
    }

    pub async fn next_raw_frame(&mut self) -> Result<Vec<u8>, TransportError> {
        match &mut self.backend {
            BleBackend::L2cap(client) => client.next_raw_frame().await,
            BleBackend::Dbus(s) => next_dbus_frame(s).await,
        }
    }

    pub async fn next_report(&mut self) -> Result<InputReport, TransportError> {
        match &mut self.backend {
            BleBackend::L2cap(client) => client.next_report().await,
            BleBackend::Dbus(s) => loop {
                let bytes = next_dbus_frame(s).await?;
                if let Some(report) = parse_ble_report(&bytes) {
                    return Ok(report);
                }
            },
        }
    }

    pub async fn send_rumble(&mut self, pair: RumblePair) -> Result<(), TransportError> {
        let pkt = build_ble_rumble_report(pair, self.rumble_counter);
        self.rumble_counter = self.rumble_counter.wrapping_add(1) & 0x0f;
        self.write_rumble(&pkt).await
    }

    pub async fn stop_rumble(&mut self) -> Result<(), TransportError> {
        let pkt = build_ble_stop_report();
        self.write_rumble(&pkt).await
    }

    async fn write_rumble(&self, pkt: &[u8]) -> Result<(), TransportError> {
        match &self.backend {
            BleBackend::L2cap(client) => client.send_rumble_raw(pkt),
            BleBackend::Dbus(s) => match s.rumble_char.as_deref() {
                Some(path) => write_char_command(&s.conn, path, pkt).await,
                None => Ok(()),
            },
        }
    }

    pub async fn disconnect(mut self) {
        let _ = self.stop_rumble().await;
        match self.backend {
            BleBackend::L2cap(client) => client.disconnect().await,
            BleBackend::Dbus(s) => disconnect_dbus_session(s).await,
        }
    }
}

async fn connect_l2cap(
    candidate: &BleCandidate,
    player: u8,
) -> Result<(BleController, ControllerCalibration), TransportError> {
    let adapter = crate::ble_hci::adapter_name_from_path(&candidate.path);
    let res = tokio::time::timeout(
        BLE_CONNECT_TOTAL_TIMEOUT,
        L2capAttClient::connect(
            &candidate.address,
            adapter,
            candidate.address_type_random,
            player,
        ),
    )
    .await;
    match res {
        Ok(Ok((client, cal))) => {
            tracing::info!("BLE connected via L2CAP ATT for {}", candidate.address);
            Ok((
                BleController {
                    backend: BleBackend::L2cap(client),
                    rumble_counter: 0,
                },
                cal,
            ))
        }
        Ok(Err(err)) => {
            tracing::warn!("L2CAP ATT connect failed for {}: {err}", candidate.address);
            Err(err)
        }
        Err(_) => Err(TransportError::Timeout("L2CAP ATT connect")),
    }
}
