use std::io::{self, Write};
use std::time::{Duration, Instant};

use procon2_protocol::{ControllerCalibration, InputReport, RumbleBand, RumbleFrame, RumblePair};
use procon2_transport::sysfs::scan_usb_devices;
use procon2_transport::{BleController, BleScanner, TransportError, UsbController};

pub enum AnyController {
    Usb(UsbController),
    Ble(Box<BleController>),
}

impl AnyController {
    pub async fn next_report(&mut self) -> Result<InputReport, TransportError> {
        match self {
            Self::Usb(c) => c.next_report().await,
            Self::Ble(c) => c.next_report().await,
        }
    }

    pub async fn send_rumble(&mut self, pair: RumblePair) -> Result<(), TransportError> {
        match self {
            Self::Usb(c) => c.send_rumble(pair),
            Self::Ble(c) => c.send_rumble(pair).await,
        }
    }

    pub async fn stop_rumble(&mut self) -> Result<(), TransportError> {
        match self {
            Self::Usb(c) => c.stop_rumble(),
            Self::Ble(c) => c.stop_rumble().await,
        }
    }

    pub async fn close(self) {
        if let Self::Ble(c) = self {
            c.disconnect().await;
        }
    }
}

pub async fn open_first_controller(
    enable_ble: bool,
) -> Result<(AnyController, String, ControllerCalibration), Box<dyn std::error::Error>> {
    if let Some(found) = try_open_usb().await? {
        return Ok(found);
    }
    if !enable_ble {
        return Err("no Nintendo Switch 2 Pro Controller found over USB".into());
    }
    let mut scanner = BleScanner::connect().await?;
    let (deadline, mut prompted) = (Instant::now() + Duration::from_secs(30), false);
    while Instant::now() < deadline {
        if let Some(found) = try_open_usb().await? {
            return Ok(found);
        }
        let cands = scanner.scan().await?;
        if let Some(found) = try_open_ble(&scanner, &cands).await {
            return Ok(found);
        }
        prompted = wait_or_backoff(&mut scanner, cands.is_empty(), prompted).await;
    }
    Err("no Nintendo Switch 2 Pro Controller found over USB or BLE".into())
}

async fn wait_or_backoff(scanner: &mut BleScanner, empty: bool, mut prompted: bool) -> bool {
    if empty && !prompted {
        println!(
            "Waiting for Nintendo Switch 2 Pro Controller (press SYNC for BLE or plug in USB)..."
        );
        prompted = true;
    }
    if empty {
        let _ = tokio::time::timeout(Duration::from_secs(2), scanner.wait_for_change()).await;
    } else {
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    prompted
}

async fn try_open_usb(
) -> Result<Option<(AnyController, String, ControllerCalibration)>, Box<dyn std::error::Error>> {
    let Some(dev) = scan_usb_devices().into_iter().next() else {
        return Ok(None);
    };
    let (ctrl, cal) = UsbController::open(&dev, 1).await?;
    Ok(Some((AnyController::Usb(ctrl), dev.cal_key(), cal)))
}

async fn try_open_ble(
    scanner: &BleScanner,
    cands: &[procon2_transport::BleCandidate],
) -> Option<(AnyController, String, ControllerCalibration)> {
    for cand in cands {
        let conn = scanner.connection().clone();
        match BleController::connect(conn, cand, 1).await {
            Ok((ctrl, cal)) => {
                let key = format!("057e:2069:{}", cand.address);
                return Some((AnyController::Ble(Box::new(ctrl)), key, cal));
            }
            Err(err) => {
                tracing::warn!(
                    "BLE connect failed for {}: {err}; retrying...",
                    cand.address
                );
                scanner.remove_stale_device(&cand.path).await;
            }
        }
    }
    None
}

pub async fn run_monitor(enable_ble: bool) -> Result<(), Box<dyn std::error::Error>> {
    let (mut ctrl, key, cal) = open_first_controller(enable_ble).await?;
    println!("Monitoring {key} (Ctrl+C to exit)");
    let mut last_print = Instant::now() - Duration::from_secs(1);
    let (mut rate_start, mut rate_frames, mut rate_hz) = (Instant::now(), 0u32, 0u32);
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            report = ctrl.next_report() => {
                let rep = report?;
                rate_frames += 1;
                if rate_start.elapsed() >= Duration::from_secs(1) {
                    rate_hz = (f32::from(rate_frames as u16) / rate_start.elapsed().as_secs_f32()).round() as u32;
                    rate_frames = 0;
                    rate_start = Instant::now();
                }
                if last_print.elapsed() >= Duration::from_millis(50) {
                    print_report(&cal, rep, rate_hz);
                    last_print = Instant::now();
                }
            }
        }
    }
    println!();
    ctrl.close().await;
    Ok(())
}

pub async fn run_rumble_test(enable_ble: bool) -> Result<(), Box<dyn std::error::Error>> {
    let (mut ctrl, key, _) = open_first_controller(enable_ble).await?;
    println!("Testing HD Rumble 2 on {key}");
    let stages = [
        ("low band 160 Hz", 160.0, 0.0, 0.65),
        ("high band 320 Hz", 160.0, 320.0, 0.65),
    ];
    for (label, low_hz, high_hz, amp) in stages {
        println!("  {label}");
        let pair = if high_hz == 0.0 {
            RumblePair::from_ff((amp * 65535.0) as u16, 0)
        } else {
            let f = RumbleFrame {
                low: RumbleBand::neutral(),
                high: RumbleBand {
                    frequency_hz: high_hz,
                    amplitude: amp,
                },
            };
            let _ = low_hz;
            RumblePair { left: f, right: f }
        };
        send_pulse(&mut ctrl, pair, Duration::from_millis(350)).await;
        let _ = ctrl.stop_rumble().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    ctrl.close().await;
    Ok(())
}

async fn send_pulse(ctrl: &mut AnyController, pair: RumblePair, dur: Duration) {
    let end = Instant::now() + dur;
    while Instant::now() < end {
        let _ = ctrl.send_rumble(pair).await;
        tokio::time::sleep(Duration::from_millis(4)).await;
    }
}

fn print_report(cal: &ControllerCalibration, rep: InputReport, rate_hz: u32) {
    let l = cal.left_stick.normalize(rep.left_stick);
    let r = cal.right_stick.normalize(rep.right_stick);
    let btns = rep.buttons.names().join("+");
    let batt = rep
        .battery_percent()
        .map_or_else(|| "n/a".to_string(), |p| format!("{p}%"));
    let imu = rep.imu.map_or_else(
        || "none".to_string(),
        |s| format!("a={:?} g={:?}", s.accel, s.gyro),
    );
    print!(
        "\r\x1b[2K{rate_hz:>3}Hz L({:+.2},{:+.2}) R({:+.2},{:+.2}) bat={batt} {imu} [{btns}]",
        l.x, l.y, r.x, r.y
    );
    let _ = io::stdout().flush();
}
