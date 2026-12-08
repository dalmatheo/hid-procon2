use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use procon2_protocol::stick::DEFAULT_DEADZONE;
use procon2_protocol::{
    load_calibration_store, save_calibration_store, CenterAccumulator, ControllerCalibration,
    GyroBiasAccumulator, ImuCalibration, RangeAccumulator, RawStick, StickCalibration,
};

use crate::monitor::{open_first_controller, AnyController};

pub async fn run_calibrate(
    enable_ble: bool,
    cal_path: PathBuf,
    deadzone: f32,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut ctrl, key, factory) = open_first_controller(enable_ble).await?;
    println!("Calibrating {key}");
    println!(
        "Factory L: x={}..{}..{} y={}..{}..{}",
        factory.left_stick.x.min,
        factory.left_stick.x.center,
        factory.left_stick.x.max,
        factory.left_stick.y.min,
        factory.left_stick.y.center,
        factory.left_stick.y.max
    );
    println!(
        "Factory R: x={}..{}..{} y={}..{}..{}",
        factory.right_stick.x.min,
        factory.right_stick.x.center,
        factory.right_stick.x.max,
        factory.right_stick.y.min,
        factory.right_stick.y.center,
        factory.right_stick.y.max
    );

    let dz = deadzone.clamp(0.0, 0.3);
    let (left_c, right_c, gyro_bias) = capture_rest(&mut ctrl).await?;
    let (left_stick, right_stick) = capture_range(&mut ctrl, left_c, right_c, dz).await?;
    let existing = load_calibration_store(&cal_path)
        .ok()
        .and_then(|s| s.get(&key).cloned());
    let cal = ControllerCalibration {
        left_stick,
        right_stick,
        imu: ImuCalibration {
            accel_offset: factory.imu.accel_offset,
            gyro_bias: gyro_bias.unwrap_or(factory.imu.gyro_bias),
        },
        remap: existing.map(|c| c.remap).unwrap_or_default(),
    };
    persist_cal(&cal_path, key, cal)?;
    ctrl.close().await;
    Ok(())
}

async fn capture_rest(
    ctrl: &mut AnyController,
) -> Result<(RawStick, RawStick, Option<[i16; 3]>), Box<dyn std::error::Error>> {
    println!("Leave the controller still with sticks centered for 2 seconds...");
    let mut center = CenterAccumulator::default();
    let mut gyro = GyroBiasAccumulator::default();
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        let rep = ctrl.next_report().await?;
        center.push(rep.left_stick, rep.right_stick);
        if let Some(imu) = rep.imu {
            gyro.push(imu);
        }
    }
    let (lc, rc) = center
        .finish()
        .ok_or("no stick samples captured at center")?;
    println!(
        "Center recorded: L({}, {}) R({}, {})",
        lc.x, lc.y, rc.x, rc.y
    );
    Ok((lc, rc, gyro.finish()))
}

async fn capture_range(
    ctrl: &mut AnyController,
    left_center: RawStick,
    right_center: RawStick,
    deadzone: f32,
) -> Result<(StickCalibration, StickCalibration), Box<dyn std::error::Error>> {
    println!("Rotate both sticks slowly to their full edges for 5 seconds...");
    let mut range = RangeAccumulator::default();
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        let rep = ctrl.next_report().await?;
        range.push(rep.left_stick, rep.right_stick);
    }
    let dz = if deadzone <= 0.0 {
        DEFAULT_DEADZONE
    } else {
        deadzone
    };
    let pair = range
        .finish(left_center, right_center, dz)
        .ok_or("no stick range samples captured")?;
    Ok(pair)
}

fn print_stick_summary(label: &str, stick: StickCalibration) {
    println!(
        "{label}: x={}..{}..{} y={}..{}..{} (dz={:.2})",
        stick.x.min,
        stick.x.center,
        stick.x.max,
        stick.y.min,
        stick.y.center,
        stick.y.max,
        stick.deadzone
    );
}

fn persist_cal(
    path: &Path,
    key: String,
    cal: ControllerCalibration,
) -> Result<(), Box<dyn std::error::Error>> {
    print_stick_summary("Calibrated L", cal.left_stick);
    print_stick_summary("Calibrated R", cal.right_stick);
    let mut store = load_calibration_store(path).unwrap_or_default();
    store.set(key, cal);
    save_calibration_store(path, &store)?;
    println!("Saved calibration to {}", path.display());
    let reloaded = notify_running_daemons();
    if reloaded > 0 {
        println!("Sent SIGHUP to {reloaded} running hid-procon2 instance(s)");
    } else {
        println!(
            "No running hid-procon2 daemon signaled (if using systemd root service, pass --calibration /root/.config/hid-procon2/calibration.toml or run sudo systemctl restart hid-procon2)"
        );
    }
    Ok(())
}

fn notify_running_daemons() -> usize {
    let me = std::process::id();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return 0;
    };
    let mut count = 0usize;
    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if pid == me {
            continue;
        }
        let comm = std::fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
        if comm.trim() == "hid-procon2" {
            // SAFETY: Standard POSIX signal delivery to another hid-procon2 process.
            let rc = unsafe { libc::kill(pid as libc::pid_t, libc::SIGHUP) };
            if rc == 0 {
                count += 1;
            }
        }
    }
    count
}
