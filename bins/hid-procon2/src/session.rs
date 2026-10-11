use std::time::{Duration, Instant};

use procon2_protocol::{ControllerCalibration, InputReport, RumblePair};
use procon2_transport::{BleCandidate, BleController, DiscoveredDevice, UsbController};
use procon2_virtual::{
    ButtonLayout, ForceFeedbackEvent, VirtualBackendKind, VirtualDeviceSpec, VirtualOutput,
};

const RUMBLE_INTERVAL: Duration = Duration::from_millis(4);
const BUS_USB: u16 = 0x03;
const BUS_BLUETOOTH: u16 = 0x05;

pub struct SessionConfig {
    pub player: u8,
    pub backend: VirtualBackendKind,
    pub layout: ButtonLayout,
    pub enable_imu: bool,
    pub user_cal: Option<ControllerCalibration>,
}

pub async fn run_usb_session(
    mut ctrl: UsbController,
    dev: &DiscoveredDevice,
    factory_cal: ControllerCalibration,
    cfg: SessionConfig,
) {
    let cal = cfg.user_cal.unwrap_or(factory_cal);
    let mut spec =
        VirtualDeviceSpec::for_player(cfg.player, BUS_USB, dev.cal_key(), dev.phys_path());
    spec.layout = cfg.layout;
    spec.enable_imu = cfg.enable_imu;
    let Ok(mut virt) = VirtualOutput::create(cfg.backend, &spec) else {
        tracing::error!("failed to create virtual device for player {}", cfg.player);
        return;
    };
    tracing::info!("player {} ready on USB ({})", cfg.player, dev.id);
    drive_usb(&mut ctrl, &mut virt, &cal).await;
    let _ = ctrl.stop_rumble();
}

pub async fn run_ble_session(
    mut ctrl: BleController,
    cand: &BleCandidate,
    factory_cal: ControllerCalibration,
    cfg: SessionConfig,
) {
    let cal = cfg.user_cal.unwrap_or(factory_cal);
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
    tracing::info!("player {} ready on BLE ({})", cfg.player, cand.address);
    drive_ble(&mut ctrl, &mut virt, &cal).await;
    let _ = ctrl.stop_rumble().await;
    ctrl.disconnect().await;
}

async fn drive_usb(
    ctrl: &mut UsbController,
    virt: &mut VirtualOutput,
    cal: &ControllerCalibration,
) {
    let start = Instant::now();
    let mut active_rumble: Option<RumblePair> = None;
    let mut tick = tokio::time::interval(RUMBLE_INTERVAL);
    loop {
        tokio::select! {
            report = ctrl.next_report() => {
                let Ok(rep) = report else { break };
                if forward_report(virt, cal, rep, start).is_err() {
                    break;
                }
            }
            ff = virt.next_ff_event() => {
                if let Ok(Some(ev)) = ff {
                    active_rumble = apply_ff_usb(ctrl, ev);
                }
            }
            _ = tick.tick(), if active_rumble.is_some() => {
                if let Some(pair) = active_rumble {
                    let _ = ctrl.send_rumble(pair);
                }
            }
        }
    }
}

async fn drive_ble(
    ctrl: &mut BleController,
    virt: &mut VirtualOutput,
    cal: &ControllerCalibration,
) {
    let start = Instant::now();
    let mut active_rumble: Option<RumblePair> = None;
    let mut tick = tokio::time::interval(RUMBLE_INTERVAL);
    loop {
        tokio::select! {
            report = ctrl.next_report() => {
                let Ok(rep) = report else { break };
                if forward_report(virt, cal, rep, start).is_err() {
                    break;
                }
            }
            ff = virt.next_ff_event() => {
                if let Ok(Some(ev)) = ff {
                    active_rumble = apply_ff_ble(ctrl, ev).await;
                }
            }
            _ = tick.tick(), if active_rumble.is_some() => {
                if let Some(pair) = active_rumble {
                    let _ = ctrl.send_rumble(pair).await;
                }
            }
        }
    }
}

fn forward_report(
    virt: &mut VirtualOutput,
    cal: &ControllerCalibration,
    rep: InputReport,
    start: Instant,
) -> Result<(), procon2_virtual::VirtualError> {
    let left = cal.left_stick.normalize(rep.left_stick).to_i16_xy();
    let right = cal.right_stick.normalize(rep.right_stick).to_i16_xy();
    let imu = rep.imu.map(|raw| cal.imu.apply(raw));
    let battery = rep.battery_percent();
    let ts = start.elapsed().as_micros() as i32;
    virt.update_state(rep.buttons, left, right, imu, battery, ts)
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
