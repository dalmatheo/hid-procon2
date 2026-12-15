use std::time::{SystemTime, UNIX_EPOCH};

use crate::*;

fn pack_stick(x: u16, y: u16) -> [u8; 3] {
    [
        (x & 0xff) as u8,
        (((x >> 8) & 0x0f) | ((y & 0x0f) << 4)) as u8,
        ((y >> 4) & 0xff) as u8,
    ]
}

#[test]
fn button_bits_and_dpad_hat() {
    let b = Buttons::from_bytes(0xff, 0xff, 0x1f);
    assert_eq!(b.names().len(), 21);
    assert!(
        b.contains(Buttons::GL | Buttons::GR | Buttons::CHAT | Buttons::CAPTURE | Buttons::HOME)
    );
    let paddle = Buttons::from_bytes(0x00, 0x00, 0x1c);
    assert_eq!(paddle.names(), vec!["CHAT", "GL", "GR"]);
    assert_eq!(Buttons::from_bytes(0x00, 0x0a, 0x00).dpad_hat(), (1, -1));
    assert_eq!(Buttons::from_bytes(0x00, 0x05, 0x00).dpad_hat(), (-1, 1));
    assert_eq!(Buttons::empty().dpad_hat(), (0, 0));
}

#[test]
fn stick_pack_unpack_and_radial_deadzone() {
    assert_eq!(
        unpack_stick(pack_stick(2048, 3721)),
        RawStick { x: 2048, y: 3721 }
    );
    let axis = StickAxisCal {
        center: 2048,
        min: 400,
        max: 3700,
    };
    let cal = StickCalibration {
        x: axis,
        y: axis,
        deadzone: 0.05,
    };
    let center = cal.normalize(RawStick { x: 2060, y: 2035 });
    assert_eq!((center.x, center.y), (0.0, 0.0));
    let right = cal.normalize(RawStick { x: 3700, y: 2048 });
    assert!((right.x - 1.0).abs() < 1e-4 && right.y.abs() < 1e-4);
    assert_eq!(right.to_i16_xy(), (i16::MAX, 0));
    let up = cal.normalize(RawStick { x: 2048, y: 3700 });
    assert_eq!(up.to_i16_xy().1, i16::MIN);
}

#[test]
fn spi_stick_and_gyro_calibration_parsing() {
    let mut data = [0u8; 9];
    data[0..3].copy_from_slice(&pack_stick(1650, 1600));
    data[3..6].copy_from_slice(&pack_stick(2048, 2040));
    data[6..9].copy_from_slice(&pack_stick(1620, 1590));
    let left = parse_spi_stick_cal(&data, true).unwrap();
    assert_eq!((left.x.min, left.x.center, left.x.max), (428, 2048, 3698));
    let mut bias = [0u8; 12];
    bias[0..4].copy_from_slice(&12.6_f32.to_le_bytes());
    bias[4..8].copy_from_slice(&(-7.2_f32).to_le_bytes());
    bias[8..12].copy_from_slice(&3.1_f32.to_le_bytes());
    assert_eq!(parse_spi_gyro_bias(&bias), Some([13, -7, 3]));
    assert_eq!(parse_spi_gyro_bias(&[0xff; 12]), None);
    assert_eq!(parse_spi_stick_cal(&[0xff; 9], true), None);
}

#[test]
fn usb_report_0x09_and_0x05_parsing() {
    let mut rep = [0u8; 64];
    rep[0] = REPORT_ID_STANDARD;
    rep[1] = 0x42;
    rep[3] = 0x02;
    rep[5] = 0x1c;
    rep[6..9].copy_from_slice(&pack_stick(2100, 1900));
    rep[32..34].copy_from_slice(&3975u16.to_le_bytes());
    rep[43..47].copy_from_slice(&123_456u32.to_le_bytes());
    rep[0x31..0x33].copy_from_slice(&4096i16.to_le_bytes());
    rep[0x37..0x39].copy_from_slice(&120i16.to_le_bytes());
    let parsed = parse_usb_report(&rep).unwrap();
    assert!(parsed
        .buttons
        .contains(Buttons::A | Buttons::GL | Buttons::GR | Buttons::CHAT));
    assert_eq!(parsed.battery_percent(), Some(75));
    assert_eq!(parsed.imu_timestamp_us, Some(123_456));
    assert_eq!(parsed.imu.unwrap().accel[0], 4096);
    assert_eq!(parsed.imu.unwrap().gyro[0], 120);

    let mut ext = [0u8; 64];
    ext[0] = REPORT_ID_EXTENDED;
    ext[0x31..0x33].copy_from_slice(&(-4096i16).to_le_bytes());
    ext[0x3b..0x3d].copy_from_slice(&250i16.to_le_bytes());
    let p_ext = parse_usb_report(&ext).unwrap();
    assert_eq!(
        (p_ext.imu.unwrap().accel[0], p_ext.imu.unwrap().gyro[2]),
        (-4096, 250)
    );
}

#[test]
fn ble_shifted_report_parsing() {
    let mut rep = [0u8; 63];
    rep[0] = 0x11;
    rep[2] = 0x01;
    rep[4] = 0x08;
    rep[5..8].copy_from_slice(&pack_stick(1000, 3000));
    rep[31..33].copy_from_slice(&3300u16.to_le_bytes());
    rep[42..46].copy_from_slice(&987_654u32.to_le_bytes());
    rep[48..50].copy_from_slice(&(-4096i16).to_le_bytes());
    rep[54..56].copy_from_slice(&321i16.to_le_bytes());
    let parsed = parse_ble_report(&rep).unwrap();
    assert!(parsed.buttons.contains(Buttons::B | Buttons::GL));
    assert_eq!(parsed.left_stick, RawStick { x: 1000, y: 3000 });
    assert_eq!(parsed.battery_percent(), Some(0));
    assert_eq!(parsed.imu_timestamp_us, Some(987_654));
    assert_eq!(parsed.imu.unwrap().accel[0], -4096);
    assert_eq!(parsed.imu.unwrap().gyro[0], 321);
}

#[test]
fn vendor_command_framing_and_ble_safety() {
    let cmd = build_command(0x0c, Transport::Usb, 0x02, &[0x27, 0, 0, 0]);
    assert_eq!(&cmd[..8], &[0x0c, 0x91, 0x00, 0x02, 0x00, 0x04, 0x00, 0x00]);
    let led = set_player_leds(Transport::Ble, 3);
    assert_eq!((&led[..4], led[8]), (&[0x09, 0x91, 0x01, 0x07][..], 0x04));
    let ble_init = ble_init_packets(1);
    assert!(ble_init
        .iter()
        .all(|p| p[0] != 0x15 && p[2] == Transport::Ble as u8));
    assert!(usb_init_packets()
        .iter()
        .any(|p| p[0] == 0x03 && p[3] == 0x0d));
    let spi = spi_read_command(Transport::Usb, SPI_ADDR_LEFT_STICK, 9);
    assert_eq!(&spi[8..16], &[9, 0x7e, 0, 0, 0xa8, 0x30, 0x01, 0x00]);
    let mut resp = vec![0x02, 0x01, 0x00, 0x04, 0x00, 0x11, 0x00, 0x00];
    resp.extend_from_slice(&[0u8; 8]);
    resp.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(
        parse_spi_response(&resp, 9),
        Some(&[1u8, 2, 3, 4, 5, 6, 7, 8, 9][..])
    );
}

#[test]
fn hd_rumble_40bit_encoding_and_stop() {
    assert_eq!(encode_frame_40bit(RumbleFrame::neutral()), [0u8; 5]);
    let frame = RumbleFrame {
        low: RumbleBand {
            frequency_hz: 160.0,
            amplitude: 0.5,
        },
        high: RumbleBand {
            frequency_hz: 320.0,
            amplitude: 1.0,
        },
    };
    let e = encode_frame_40bit(frame);
    let packed = u64::from_le_bytes([e[0], e[1], e[2], e[3], e[4], 0, 0, 0]);
    assert_ne!(packed & (1 << 9), 0);
    assert_eq!((packed >> 30) & 0x3ff, 0x3ff);
    let pair = RumblePair::from_ff(32768, 16384);
    let usb = build_usb_rumble_report(pair, 0x17);
    assert_eq!((usb[0], usb[1], usb[17]), (0x02, 0x57, 0x57));
    assert_eq!(&usb[2..7], &usb[7..12]);
    let ble = build_ble_rumble_report(pair, 0x03);
    assert_eq!((ble[1], ble[17]), (0x53, 0x53));
    let stop = build_usb_stop_report();
    assert!(stop[2..17].iter().all(|b| *b == 0));
}

#[test]
fn calibration_accumulators_and_toml_roundtrip() {
    let mut center = CenterAccumulator::default();
    center.push(RawStick { x: 2000, y: 2100 }, RawStick { x: 1900, y: 2200 });
    center.push(RawStick { x: 2020, y: 2080 }, RawStick { x: 1920, y: 2180 });
    let (lc, rc) = center.finish().unwrap();
    let mut range = RangeAccumulator::default();
    range.push(RawStick { x: 300, y: 400 }, RawStick { x: 350, y: 450 });
    range.push(RawStick { x: 3800, y: 3900 }, RawStick { x: 3750, y: 3850 });
    let (left_stick, right_stick) = range.finish(lc, rc, 0.04).unwrap();
    assert!(left_stick.is_valid() && right_stick.is_valid());
    let mut gyro = GyroBiasAccumulator::default();
    gyro.push(ImuSample {
        accel: [0; 3],
        gyro: [10, -20, 30],
    });
    gyro.push(ImuSample {
        accel: [0; 3],
        gyro: [14, -24, 34],
    });
    let imu = ImuCalibration {
        accel_offset: [0; 3],
        gyro_bias: gyro.finish().unwrap(),
    };
    let cal = ControllerCalibration {
        left_stick,
        right_stick,
        imu,
        remap: RemapProfile::default(),
    };
    let mut store = CalibrationStore::default();
    store.set("057e:2069:test".to_string(), cal.clone());
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("procon2_cal_{nanos}.toml"));
    save_calibration_store(&path, &store).unwrap();
    let loaded = load_calibration_store(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(loaded.get("057e:2069:test"), Some(&cal));
}
