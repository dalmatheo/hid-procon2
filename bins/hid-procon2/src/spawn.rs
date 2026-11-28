use std::path::Path;

use procon2_protocol::{load_calibration_store, CalibrationStore};
use procon2_transport::{BleCandidate, BleController, BleScanner, DiscoveredDevice, UsbController};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::session::{run_ble_session, run_usb_session, SessionConfig};

pub struct SessionDone {
    pub id: String,
    pub connected: bool,
    pub ble_path: Option<String>,
}

pub fn load_store(path: &Path) -> CalibrationStore {
    load_calibration_store(path).unwrap_or_else(|err| {
        tracing::warn!("failed to load calibration {}: {err}", path.display());
        CalibrationStore::default()
    })
}

pub fn spawn_usb_task(
    dev: DiscoveredDevice,
    scfg: SessionConfig,
    done_tx: mpsc::Sender<SessionDone>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let connected = match UsbController::open(&dev, scfg.player).await {
            Ok((ctrl, factory)) => {
                run_usb_session(ctrl, &dev, factory, scfg).await;
                true
            }
            Err(err) => {
                tracing::error!("usb open failed for {}: {err}", dev.id);
                false
            }
        };
        let _ = done_tx
            .send(SessionDone {
                id: dev.id,
                connected,
                ble_path: None,
            })
            .await;
    })
}

pub fn spawn_ble_task(
    scanner: &BleScanner,
    cand: BleCandidate,
    scfg: SessionConfig,
    done_tx: mpsc::Sender<SessionDone>,
) -> JoinHandle<()> {
    let conn = scanner.connection().clone();
    tokio::spawn(async move {
        tracing::info!(
            "connecting to BLE controller {} as player {}",
            cand.address,
            scfg.player
        );
        let connected = match BleController::connect(conn, &cand, scfg.player).await {
            Ok((ctrl, factory)) => {
                run_ble_session(ctrl, &cand, factory, scfg).await;
                true
            }
            Err(err) => {
                tracing::warn!("ble connect failed for {}: {err}", cand.address);
                false
            }
        };
        let _ = done_tx
            .send(SessionDone {
                id: cand.address,
                connected,
                ble_path: Some(cand.path),
            })
            .await;
    })
}
