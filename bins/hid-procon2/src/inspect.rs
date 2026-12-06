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
    let scanner = BleScanner::connect().await?;
    let cands = scanner.scan().await?;
    println!("BLE candidates: {}", cands.len());
    for c in &cands {
        println!(
            "  {} name={:?} alias={:?} connected={} path={}",
            c.address, c.name, c.alias, c.connected, c.path
        );
    }
    let Some(cand) = cands.first() else {
        return Ok(());
    };
    let chars = scanner.inspect_device(cand).await?;
    println!("GATT characteristics ({}):", chars.len());
    for ch in &chars {
        println!("  {} flags={:?} {}", ch.uuid, ch.flags, ch.path);
    }
    let (mut ctrl, cal) = BleController::connect(scanner.connection().clone(), cand, 1).await?;
    println!("BLE cal gyro_bias={:?}", cal.imu.gyro_bias);
    for idx in 0..frames {
        let raw = ctrl.next_raw_frame().await?;
        println!("frame[{idx}] ({}B): {}", raw.len(), fmt_hex(&raw));
    }
    ctrl.disconnect().await;
    Ok(())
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
