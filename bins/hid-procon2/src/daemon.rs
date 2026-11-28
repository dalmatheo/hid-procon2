use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use procon2_protocol::CalibrationStore;
use procon2_transport::sysfs::scan_usb_devices;
use procon2_transport::{BleCandidate, BleScanner, DiscoveredDevice, HotplugEvent, UsbHotplug};
use procon2_virtual::{ButtonLayout, VirtualBackendKind};
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::session::SessionConfig;
use crate::spawn::{load_store, spawn_ble_task, spawn_usb_task, SessionDone};

const MAX_PLAYERS: usize = 4;
const BLE_BASE_BACKOFF: Duration = Duration::from_secs(2);
const BLE_MAX_BACKOFF: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct DaemonConfig {
    pub backend: VirtualBackendKind,
    pub layout: ButtonLayout,
    pub enable_ble: bool,
    pub enable_imu: bool,
    pub auto_gyro: bool,
    pub cal_path: PathBuf,
}

struct Manager {
    cfg: DaemonConfig,
    slots: [bool; MAX_PLAYERS],
    active: HashMap<String, (usize, JoinHandle<()>)>,
    backoff: HashMap<String, (u32, Instant)>,
    cal_tx: watch::Sender<CalibrationStore>,
    stop_tx: watch::Sender<bool>,
    done_tx: mpsc::Sender<SessionDone>,
    done_rx: mpsc::Receiver<SessionDone>,
}

impl Manager {
    fn new(cfg: DaemonConfig) -> Self {
        let (cal_tx, _) = watch::channel(load_store(&cfg.cal_path));
        let (stop_tx, _) = watch::channel(false);
        let (done_tx, done_rx) = mpsc::channel(16);
        Self {
            cfg,
            slots: [false; MAX_PLAYERS],
            active: HashMap::new(),
            backoff: HashMap::new(),
            cal_tx,
            stop_tx,
            done_tx,
            done_rx,
        }
    }

    fn reload_calibration(&self) {
        let _ = self.cal_tx.send(load_store(&self.cfg.cal_path));
        tracing::info!("reloaded calibration from {}", self.cfg.cal_path.display());
    }

    fn alloc_slot(&mut self) -> Option<usize> {
        let idx = self.slots.iter().position(|used| !*used)?;
        self.slots[idx] = true;
        Some(idx)
    }

    fn release_finished(&mut self, done: SessionDone) -> Option<String> {
        let (slot, _) = self.active.remove(&done.id)?;
        self.slots[slot] = false;
        if done.connected {
            self.backoff.remove(&done.id);
            tracing::info!("player {} disconnected ({})", slot + 1, done.id);
            return None;
        }
        let prev = self.backoff.get(&done.id).map_or(0, |v| v.0);
        let exp = prev.saturating_add(1).min(4);
        let wait = (BLE_BASE_BACKOFF * (1u32 << exp)).min(BLE_MAX_BACKOFF);
        self.backoff.insert(done.id, (exp, Instant::now() + wait));
        (exp >= 2).then_some(done.ble_path).flatten()
    }

    fn spawn_usb(&mut self, dev: DiscoveredDevice) {
        if self.active.contains_key(&dev.id) {
            return;
        }
        let Some(slot) = self.alloc_slot() else {
            tracing::warn!("all {MAX_PLAYERS} slots in use, ignoring {}", dev.id);
            return;
        };
        let scfg = self.session_cfg(slot + 1, dev.cal_key());
        let id = dev.id.clone();
        let handle = spawn_usb_task(dev, scfg, self.done_tx.clone());
        self.active.insert(id, (slot, handle));
    }

    fn spawn_ble(&mut self, scanner: &BleScanner, cand: BleCandidate) {
        if self.active.contains_key(&cand.address) || self.in_backoff(&cand.address) {
            return;
        }
        let Some(slot) = self.alloc_slot() else {
            return;
        };
        let cal_key = format!("057e:2069:{}", cand.address);
        let scfg = self.session_cfg(slot + 1, cal_key);
        let id = cand.address.clone();
        let handle = spawn_ble_task(scanner, cand, scfg, self.done_tx.clone());
        self.active.insert(id, (slot, handle));
    }

    fn in_backoff(&self, id: &str) -> bool {
        self.backoff
            .get(id)
            .is_some_and(|&(_, retry_at)| Instant::now() < retry_at)
    }

    fn session_cfg(&self, player: usize, cal_key: String) -> SessionConfig {
        SessionConfig {
            player: player as u8,
            backend: self.cfg.backend,
            layout: self.cfg.layout,
            enable_imu: self.cfg.enable_imu,
            auto_gyro: self.cfg.auto_gyro,
            cal_key,
            cal_rx: self.cal_tx.subscribe(),
            stop_rx: self.stop_tx.subscribe(),
        }
    }

    async fn shutdown(&mut self) {
        let _ = self.stop_tx.send(true);
        let handles: Vec<JoinHandle<()>> = self.active.drain().map(|(_, (_, h))| h).collect();
        let _ = tokio::time::timeout(Duration::from_millis(500), async {
            for h in handles {
                let _ = h.await;
            }
        })
        .await;
    }
}

pub async fn run(cfg: DaemonConfig) -> Result<(), Box<dyn std::error::Error>> {
    let mut mgr = Manager::new(cfg.clone());
    let mut hotplug = UsbHotplug::bind().ok();
    let mut ble = if cfg.enable_ble {
        BleScanner::connect().await.ok()
    } else {
        None
    };
    let mut sigterm = signal(SignalKind::terminate())?;
    let mut sighup = signal(SignalKind::hangup())?;
    scan_usb_into(&mut mgr);
    let mut ble_tick = tokio::time::interval(Duration::from_secs(5));
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = sigterm.recv() => break,
            _ = sighup.recv() => mgr.reload_calibration(),
            Some(done) = mgr.done_rx.recv() => handle_finished(&mut mgr, &ble, done).await,
            ev = wait_hotplug(&mut hotplug) => if ev.is_some() { scan_usb_into(&mut mgr); },
            _ = wait_ble_change(&mut ble) => scan_ble_into(&mut mgr, &ble).await,
            _ = ble_tick.tick(), if ble.is_some() => scan_ble_into(&mut mgr, &ble).await,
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

async fn handle_finished(mgr: &mut Manager, ble: &Option<BleScanner>, done: SessionDone) {
    if let Some(stale) = mgr.release_finished(done) {
        if let Some(sc) = ble {
            sc.remove_stale_device(&stale).await;
            tracing::info!("cleared stale unbonded BLE cache entry {stale}");
        }
    }
}

async fn scan_ble_into(mgr: &mut Manager, scanner: &Option<BleScanner>) {
    if let Some(sc) = scanner {
        if let Ok(cands) = sc.scan().await {
            for cand in cands {
                mgr.spawn_ble(sc, cand);
            }
        }
    }
}

async fn wait_hotplug(hotplug: &mut Option<UsbHotplug>) -> Option<HotplugEvent> {
    match hotplug {
        Some(hp) => hp.next_event().await.ok(),
        None => std::future::pending().await,
    }
}

async fn wait_ble_change(scanner: &mut Option<BleScanner>) {
    match scanner {
        Some(sc) => sc.wait_for_change().await,
        None => std::future::pending().await,
    }
}
