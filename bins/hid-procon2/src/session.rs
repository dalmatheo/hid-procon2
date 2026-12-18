use std::time::{Duration, Instant};

use procon2_protocol::{
    BatterySmoother, CalibrationStore, ControllerCalibration, GyroDriftTracker, InputReport,
    RemapState, RumblePair,
};
use procon2_transport::{BleCandidate, BleController, DiscoveredDevice, UsbController};
use procon2_virtual::{
    ButtonLayout, ForceFeedbackEvent, VirtualBackendKind, VirtualDeviceSpec, VirtualOutput,
};
use tokio::sync::watch;

const RUMBLE_INTERVAL: Duration = Duration::from_millis(4);
const BUS_USB: u16 = 0x03;
const BUS_BLUETOOTH: u16 = 0x05;

pub struct SessionConfig {
    pub player: u8,
    pub backend: VirtualBackendKind,
    pub layout: ButtonLayout,
    pub enable_imu: bool,
    pub auto_gyro: bool,
    pub cal_key: String,
    pub cal_rx: watch::Receiver<CalibrationStore>,
    pub stop_rx: watch::Receiver<bool>,
}

struct SessionState {
    cal_key: String,
    factory_cal: ControllerCalibration,
    active_cal: ControllerCalibration,
    auto_gyro: bool,
    started_at: Instant,
    drift: GyroDriftTracker,
    battery: BatterySmoother,
    remap: RemapState,
    active_rumble: Option<RumblePair>,
}

impl SessionState {
    fn new(cfg: &SessionConfig, factory_cal: ControllerCalibration) -> Self {
        let active_cal = cfg
            .cal_rx
            .borrow()
            .get(&cfg.cal_key)
            .cloned()
            .unwrap_or_else(|| factory_cal.clone());
        Self {
            cal_key: cfg.cal_key.clone(),
            factory_cal,
            active_cal,
            auto_gyro: cfg.auto_gyro,
            started_at: Instant::now(),
            drift: GyroDriftTracker::default(),
            battery: BatterySmoother::default(),
            remap: RemapState::default(),
            active_rumble: None,
        }
    }

    fn reload_from(&mut self, store: &CalibrationStore) {
        self.active_cal = store
            .get(&self.cal_key)
            .cloned()
            .unwrap_or_else(|| self.factory_cal.clone());
        self.drift = GyroDriftTracker::default();
    }

    fn forward(
        &mut self,
        virt: &mut VirtualOutput,
        rep: InputReport,
    ) -> Result<(), procon2_virtual::VirtualError> {
        let (buttons, gyro_on) = self.remap.apply(rep.buttons, &self.active_cal.remap);
        let left = self
            .active_cal
            .left_stick
            .normalize(rep.left_stick)
            .to_i16_xy();
        let right = self
            .active_cal
            .right_stick
            .normalize(rep.right_stick)
            .to_i16_xy();
        let imu = rep.imu.filter(|_| gyro_on).map(|raw| {
            let mut adj = self.active_cal.imu.remove_bias(raw);
            if self.auto_gyro {
                adj = self.drift.update_and_adjust(adj);
            }
            adj.to_scaled()
        });
        let battery = rep.battery_mv.map(|mv| self.battery.push(mv));
        let ts = self.timestamp_us(rep.imu_timestamp_us);
        virt.update_state(buttons, left, right, imu, battery, ts)
    }

    fn timestamp_us(&self, hw: Option<u32>) -> i32 {
        hw.map_or_else(
            || self.started_at.elapsed().as_micros() as i32,
            |t| t as i32,
        )
    }
}

pub async fn run_usb_session(
    mut ctrl: UsbController,
    dev: &DiscoveredDevice,
    factory_cal: ControllerCalibration,
    mut cfg: SessionConfig,
) {
    let mut spec =
        VirtualDeviceSpec::for_player(cfg.player, BUS_USB, dev.cal_key(), dev.phys_path());
    spec.layout = cfg.layout;
    spec.enable_imu = cfg.enable_imu;
    let Ok(mut virt) = VirtualOutput::create(cfg.backend, &spec) else {
        tracing::error!("failed to create virtual device for player {}", cfg.player);
        return;
    };
    let mut state = SessionState::new(&cfg, factory_cal);
    tracing::info!("player {} ready on USB ({})", cfg.player, dev.id);
    drive_usb(&mut ctrl, &mut virt, &mut state, &mut cfg).await;
    let _ = ctrl.stop_rumble();
}

pub async fn run_ble_session(
    mut ctrl: BleController,
    cand: &BleCandidate,
    factory_cal: ControllerCalibration,
    mut cfg: SessionConfig,
) {
    let uniq = format!("057e:2069:{}", cand.address);
    let phys = format!("ble-{}", cand.address);
    let mut spec = VirtualDeviceSpec::for_player(cfg.player, BUS_BLUETOOTH, uniq, phys);
    spec.layout = cfg.layout;
    spec.enable_imu = cfg.enable_imu;
    let Ok(mut virt) = VirtualOutput::create(cfg.backend, &spec) else {
        tracing::error!("failed to create virtual device for player {}", cfg.player);
        ctrl.disconnect().await;
        return;
    };
    let mut state = SessionState::new(&cfg, factory_cal);
    tracing::info!("player {} ready on BLE ({})", cfg.player, cand.address);
    drive_ble(&mut ctrl, &mut virt, &mut state, &mut cfg).await;
    let _ = ctrl.stop_rumble().await;
    ctrl.disconnect().await;
}

async fn drive_usb(
    ctrl: &mut UsbController,
    virt: &mut VirtualOutput,
    st: &mut SessionState,
    cfg: &mut SessionConfig,
) {
    let mut tick = tokio::time::interval(RUMBLE_INTERVAL);
    loop {
        let deadline = virt.ff_deadline();
        tokio::select! {
            _ = wait_stop(&mut cfg.stop_rx) => break,
            Ok(()) = cfg.cal_rx.changed() => st.reload_from(&cfg.cal_rx.borrow()),
            report = ctrl.next_report() => {
                let Ok(rep) = report else { break };
                if st.forward(virt, rep).is_err() { break; }
            }
            ff = virt.next_ff_event() => {
                if let Ok(Some(ev)) = ff { st.active_rumble = apply_ff_usb(ctrl, ev); }
            }
            _ = sleep_until_opt(deadline) => {
                if let Some(ev) = virt.poll_ff_timers() { st.active_rumble = apply_ff_usb(ctrl, ev); }
            }
            _ = tick.tick(), if st.active_rumble.is_some() => {
                if let Some(pair) = st.active_rumble { let _ = ctrl.send_rumble(pair); }
            }
        }
    }
}

async fn drive_ble(
    ctrl: &mut BleController,
    virt: &mut VirtualOutput,
    st: &mut SessionState,
    cfg: &mut SessionConfig,
) {
    let mut tick = tokio::time::interval(RUMBLE_INTERVAL);
    loop {
        let deadline = virt.ff_deadline();
        tokio::select! {
            _ = wait_stop(&mut cfg.stop_rx) => break,
            Ok(()) = cfg.cal_rx.changed() => st.reload_from(&cfg.cal_rx.borrow()),
            report = ctrl.next_report() => {
                let Ok(rep) = report else { break };
                if st.forward(virt, rep).is_err() { break; }
            }
            ff = virt.next_ff_event() => {
                if let Ok(Some(ev)) = ff { st.active_rumble = apply_ff_ble(ctrl, ev).await; }
            }
            _ = sleep_until_opt(deadline) => {
                if let Some(ev) = virt.poll_ff_timers() { st.active_rumble = apply_ff_ble(ctrl, ev).await; }
            }
            _ = tick.tick(), if st.active_rumble.is_some() => {
                if let Some(pair) = st.active_rumble { let _ = ctrl.send_rumble(pair).await; }
            }
        }
    }
}

fn apply_ff_usb(ctrl: &mut UsbController, ev: ForceFeedbackEvent) -> Option<RumblePair> {
    match ev {
        ForceFeedbackEvent::SetRumble(pair) if !pair.is_zero() => {
            let _ = ctrl.send_rumble(pair);
            Some(pair)
        }
        _ => {
            let _ = ctrl.stop_rumble();
            None
        }
    }
}

async fn apply_ff_ble(ctrl: &mut BleController, ev: ForceFeedbackEvent) -> Option<RumblePair> {
    match ev {
        ForceFeedbackEvent::SetRumble(pair) if !pair.is_zero() => {
            let _ = ctrl.send_rumble(pair).await;
            Some(pair)
        }
        _ => {
            let _ = ctrl.stop_rumble().await;
            None
        }
    }
}

async fn wait_stop(rx: &mut watch::Receiver<bool>) {
    while !*rx.borrow() {
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn sleep_until_opt(deadline: Option<Instant>) {
    match deadline {
        Some(t) => tokio::time::sleep_until(tokio::time::Instant::from_std(t)).await,
        None => std::future::pending().await,
    }
}
