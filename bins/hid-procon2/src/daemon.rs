use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use procon2_protocol::{load_calibration_store, CalibrationStore};
use procon2_transport::sysfs::scan_usb_devices;
use procon2_transport::{BleCandidate, BleScanner, DiscoveredDevice, UsbController, UsbHotplug};
use procon2_virtual::{ButtonLayout, VirtualBackendKind};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::session::{run_ble_session, run_usb_session, SessionConfig};

const MAX_PLAYERS: usize = 4;

#[derive(Debug, Clone)]
pub struct DaemonConfig {
    pub backend: VirtualBackendKind,
    pub layout: ButtonLayout,
    pub enable_ble: bool,
    pub enable_imu: bool,
    pub cal_path: PathBuf,
}

struct Manager {
    cfg: DaemonConfig,
    store: CalibrationStore,
    slots: [bool; MAX_PLAYERS],
    active: HashMap<String, (usize, JoinHandle<()>)>,
    done_tx: mpsc::Sender<String>,
    done_rx: mpsc::Receiver<String>,
}

impl Manager {
    fn new(cfg: DaemonConfig) -> Self {
        let store = load_calibration_store(&cfg.cal_path).unwrap_or_else(|err| {
            tracing::warn!(
                "failed to load calibration {}: {err}",
                cfg.cal_path.display()
            );
            CalibrationStore::default()
        });
        let (done_tx, done_rx) = mpsc::channel(16);
        Self {
            cfg,
            store,
            slots: [false; MAX_PLAYERS],
            active: HashMap::new(),
            done_tx,
            done_rx,
        }
    }

    fn alloc_slot(&mut self) -> Option<usize> {
        let idx = self.slots.iter().position(|used| !*used)?;
        self.slots[idx] = true;
        Some(idx)
    }

    fn release_finished(&mut self, id: &str) {
        if let Some((slot, _)) = self.active.remove(id) {
            self.slots[slot] = false;
            tracing::info!("player {} disconnected ({id})", slot + 1);
        }
    }

    fn spawn_usb(&mut self, dev: DiscoveredDevice) {
        if self.active.contains_key(&dev.id) {
            return;
        }
        let Some(slot) = self.alloc_slot() else {
            tracing::warn!("all {MAX_PLAYERS} slots in use, ignoring {}", dev.id);
            return;
        };
        let session_cfg = self.session_cfg(slot + 1, dev.cal_key());
        let id = dev.id.clone();
        let done_tx = self.done_tx.clone();
        let handle = tokio::spawn(async move {
            match UsbController::open(&dev, session_cfg.player).await {
                Ok((ctrl, factory)) => {
                    run_usb_session(ctrl, &dev, factory, session_cfg).await;
                }
                Err(err) => tracing::error!("usb open failed for {}: {err}", dev.id),
            }
            let _ = done_tx.send(dev.id).await;
        });
        self.active.insert(id, (slot, handle));
    }

    fn spawn_ble(&mut self, scanner: &BleScanner, cand: BleCandidate) {
        if self.active.contains_key(&cand.address) {
            return;
        }
        let Some(slot) = self.alloc_slot() else {
            return;
        };
        let cal_key = format!("057e:2069:{}", cand.address);
        let session_cfg = self.session_cfg(slot + 1, cal_key);
        let id = cand.address.clone();
        let conn = scanner.connection().clone();
        let done_tx = self.done_tx.clone();
        let handle = tokio::spawn(async move {
            match procon2_transport::BleController::connect(conn, &cand, session_cfg.player).await {
                Ok((ctrl, factory)) => run_ble_session(ctrl, &cand, factory, session_cfg).await,
                Err(err) => tracing::debug!("ble connect failed for {}: {err}", cand.address),
            }
            let _ = done_tx.send(cand.address).await;
        });
        self.active.insert(id, (slot, handle));
    }

    fn session_cfg(&self, player: usize, cal_key: String) -> SessionConfig {
        SessionConfig {
            player: player as u8,
            backend: self.cfg.backend,
            layout: self.cfg.layout,
            enable_imu: self.cfg.enable_imu,
            user_cal: self.store.get(&cal_key).cloned(),
        }
    }

    async fn shutdown(&mut self) {
        for (_, (_, handle)) in self.active.drain() {
            handle.abort();
        }
    }
}

pub async fn run(cfg: DaemonConfig) -> Result<(), Box<dyn std::error::Error>> {
    let mut mgr = Manager::new(cfg.clone());
    let mut hotplug = UsbHotplug::bind().ok();
    let ble = if cfg.enable_ble {
        BleScanner::connect().await.ok()
    } else {
        None
    };
    scan_usb_into(&mut mgr);
    let mut ble_tick = tokio::time::interval(Duration::from_secs(3));
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            Some(id) = mgr.done_rx.recv() => mgr.release_finished(&id),
            ev = wait_hotplug(&mut hotplug) => {
                if ev.is_some() {
                    scan_usb_into(&mut mgr);
                }
            }
            _ = ble_tick.tick(), if ble.is_some() => {
                if let Some(scanner) = &ble {
                    scan_ble_into(&mut mgr, scanner).await;
                }
            }
        }
    }
    mgr.shutdown().await;
    Ok(())
}

fn scan_usb_into(mgr: &mut Manager) {
    for dev in scan_usb_devices() {
        mgr.spawn_usb(dev);
    }
}

async fn scan_ble_into(mgr: &mut Manager, scanner: &BleScanner) {
    if let Ok(cands) = scanner.scan().await {
        for cand in cands {
            mgr.spawn_ble(scanner, cand);
        }
    }
}

async fn wait_hotplug(hotplug: &mut Option<UsbHotplug>) -> Option<procon2_transport::HotplugEvent> {
    match hotplug {
        Some(hp) => hp.next_event().await.ok(),
        None => std::future::pending().await,
    }
}
