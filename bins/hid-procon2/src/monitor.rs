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
    if let Some(found) = try_open_once(enable_ble, None).await? {
        return Ok(found);
    }
    if !enable_ble {
        return Err("no Nintendo Switch 2 Pro Controller found over USB".into());
    }
    println!("Waiting for Nintendo Switch 2 Pro Controller (press SYNC for BLE or plug in USB)...");
    let mut scanner = BleScanner::connect().await?;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Some(found) = try_open_once(true, Some(&scanner)).await? {
            return Ok(found);
        }
        let _ = tokio::time::timeout(Duration::from_secs(2), scanner.wait_for_change()).await;
    }
    Err("no Nintendo Switch 2 Pro Controller found over USB or BLE".into())
}

async fn try_open_once(
    enable_ble: bool,
    scanner_opt: Option<&BleScanner>,
) -> Result<Option<(AnyController, String, ControllerCalibration)>, Box<dyn std::error::Error>> {
    if let Some(dev) = scan_usb_devices().into_iter().next() {
        let (ctrl, cal) = UsbController::open(&dev, 1).await?;
        return Ok(Some((AnyController::Usb(ctrl), dev.cal_key(), cal)));
    }
    if !enable_ble {
        return Ok(None);
    }
    let owned;
    let scanner = match scanner_opt {
        Some(sc) => sc,
        None => {
            owned = BleScanner::connect().await?;
            &owned
        }
    };
    if let Some(cand) = scanner.scan().await?.into_iter().next() {
        let conn = scanner.connection().clone();
        let (ctrl, cal) = BleController::connect(conn, &cand, 1).await?;
        let key = format!("057e:2069:{}", cand.address);
        return Ok(Some((AnyController::Ble(Box::new(ctrl)), key, cal)));
    }
    Ok(None)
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
