use procon2_transport::sysfs::scan_usb_devices;
use procon2_transport::{BleController, BleScanner, UsbController};

pub async fn run_inspect(
    frames: usize,
    enable_ble: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let usb_devs = scan_usb_devices();
    println!("USB controllers: {}", usb_devs.len());
    for dev in &usb_devs {
        println!(
            "  {} {:04x}:{:04x} hidraw={:?} evdev={:?} serial={:?}",
            dev.id, dev.vendor, dev.product, dev.hidraw_path, dev.evdev_path, dev.serial
        );
    }
    if let Some(dev) = usb_devs.first() {
        inspect_usb(dev, frames).await?;
        return Ok(());
    }
    if enable_ble {
        inspect_ble(frames).await?;
    }
    Ok(())
}

async fn inspect_usb(
    dev: &procon2_transport::DiscoveredDevice,
    frames: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut ctrl, snap) = UsbController::open_with_snapshot(dev).await?;
    println!("SPI user_left:     {}", fmt_opt_hex(&snap.user_left));
    println!("SPI user_right:    {}", fmt_opt_hex(&snap.user_right));
    println!("SPI factory_left:  {}", fmt_opt_hex(&snap.factory_left));
    println!("SPI factory_right: {}", fmt_opt_hex(&snap.factory_right));
    println!("SPI gyro_bias:     {}", fmt_opt_hex(&snap.gyro_bias));
    let cal = snap.to_calibration();
    println!(
        "Parsed L x=({}..{}..{}) y=({}..{}..{}) gyro_bias={:?}",
        cal.left_stick.x.min,
        cal.left_stick.x.center,
        cal.left_stick.x.max,
        cal.left_stick.y.min,
        cal.left_stick.y.center,
        cal.left_stick.y.max,
        cal.imu.gyro_bias
    );
    for idx in 0..frames {
        let raw = ctrl.next_raw_frame().await?;
        println!("frame[{idx}] ({}B): {}", raw.len(), fmt_hex(&raw));
    }
    Ok(())
}

async fn inspect_ble(frames: usize) -> Result<(), Box<dyn std::error::Error>> {
    let mut scanner = BleScanner::connect().await?;
    let cands = wait_ble_candidates(&mut scanner).await?;
    println!("BLE candidates: {}", cands.len());
    for c in &cands {
        println!(
            "  {} name={:?} alias={:?} connected={} path={}",
            c.address, c.name, c.alias, c.connected, c.path
        );
    }
    if cands.is_empty() {
        return Ok(());
    }
    let (mut ctrl, cal) = connect_ble_with_retry(&mut scanner, cands).await?;
    print_cal("BLE", &cal);
    for idx in 0..frames {
        let raw = ctrl.next_raw_frame().await?;
        println!("frame[{idx}] ({}B): {}", raw.len(), fmt_hex(&raw));
    }
    ctrl.disconnect().await;
    Ok(())
}

async fn connect_ble_with_retry(
    scanner: &mut BleScanner,
    initial: Vec<procon2_transport::BleCandidate>,
) -> Result<(BleController, procon2_protocol::ControllerCalibration), Box<dyn std::error::Error>> {
    let first = &initial[0];
    match BleController::connect(scanner.connection().clone(), first, 1).await {
        Ok(pair) => Ok(pair),
        Err(err) => {
            tracing::warn!(
                "BLE inspect connect failed for {}: {err}; clearing cache and retrying",
                first.address
            );
            scanner.remove_stale_device(&first.path).await;
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            let retry_cands = wait_ble_candidates(scanner).await?;
            let cand = retry_cands
                .first()
                .ok_or("no BLE controller found after clearing stale cache")?;
            Ok(BleController::connect(scanner.connection().clone(), cand, 1).await?)
        }
    }
}

fn print_cal(label: &str, cal: &procon2_protocol::ControllerCalibration) {
    println!(
        "{label} cal L=({}..{}..{},{}..{}..{}) R=({}..{}..{},{}..{}..{}) gyro={:?}",
        cal.left_stick.x.min,
        cal.left_stick.x.center,
        cal.left_stick.x.max,
        cal.left_stick.y.min,
        cal.left_stick.y.center,
        cal.left_stick.y.max,
        cal.right_stick.x.min,
        cal.right_stick.x.center,
        cal.right_stick.x.max,
        cal.right_stick.y.min,
        cal.right_stick.y.center,
        cal.right_stick.y.max,
        cal.imu.gyro_bias
    );
}

async fn wait_ble_candidates(
    scanner: &mut BleScanner,
) -> Result<Vec<procon2_transport::BleCandidate>, Box<dyn std::error::Error>> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let cands = scanner.scan().await?;
        if !cands.is_empty() || std::time::Instant::now() >= deadline {
            return Ok(cands);
        }
        let _ = tokio::time::timeout(std::time::Duration::from_secs(1), scanner.wait_for_change())
            .await;
    }
}

fn fmt_opt_hex(data: &Option<Vec<u8>>) -> String {
    match data {
        Some(bytes) => fmt_hex(bytes),
        None => "unavailable".into(),
    }
}

fn fmt_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}
