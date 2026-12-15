use crate::{
    ble_init_packets, parse_ble_report, parse_spi_stick_cal, parse_spi_user_stick_cal,
    BatterySmoother, ButtonName, Buttons, ControllerCalibration, FrameTimestamp, GyroDriftTracker,
    ImuCalibration, ImuSample, RawStick, RemapAction, RemapProfile, RemapState, FRAME_PERIOD_US,
    NS2_USER_CAL_MAGIC, REPORT_ID_BLE_PROCON2, REPORT_ID_STANDARD,
};

#[cfg(test)]
#[test]
fn frame_timestamp_wrap_and_gap_clamp() {
    let mut ts = FrameTimestamp::default();
    let t0 = ts.next(254);
    let t1 = ts.next(255);
    let t2 = ts.next(0);
    let t3 = ts.next(2);
    let t4 = ts.next(50);
    assert_eq!(t1 - t0, FRAME_PERIOD_US);
    assert_eq!(t2 - t1, FRAME_PERIOD_US);
    assert_eq!(t3 - t2, 2 * FRAME_PERIOD_US);
    assert_eq!(t4 - t3, FRAME_PERIOD_US);
}

#[test]
fn gyro_drift_tracker_converges_when_still() {
    let mut tracker = GyroDriftTracker::default();
    let still = ImuSample {
        accel: [0, 0, 4096],
        gyro: [20, -15, 8],
    };
    let mut last = still;
    for _ in 0..400 {
        last = tracker.update_and_adjust(still);
    }
    assert_eq!(tracker.bias(), [20, -15, 8]);
    assert_eq!(last.gyro, [0, 0, 0]);

    let moving = ImuSample {
        accel: [0, 0, 4096],
        gyro: [900, -500, 400],
    };
    let out = tracker.update_and_adjust(moving);
    assert_eq!(tracker.bias(), [20, -15, 8]);
    assert_eq!(out.gyro, [880, -485, 392]);
}

#[test]
fn battery_smoother_dampens_sag() {
    let mut smoother = BatterySmoother::default();
    assert_eq!(smoother.percent(), None);
    for _ in 0..15 {
        smoother.push(4000);
    }
    let before = smoother.percent().unwrap();
    let after = smoother.push(3400);
    assert!(before >= 75);
    assert!(after >= 70 && after <= before);
}

#[test]
fn remap_buttons_and_gyro_suppress() {
    let mut profile = RemapProfile::default();
    profile.bindings.insert(
        ButtonName::Gl,
        RemapAction::Button {
            target: ButtonName::LStick,
        },
    );
    profile
        .bindings
        .insert(ButtonName::Gr, RemapAction::GyroSuppress);
    profile
        .bindings
        .insert(ButtonName::Chat, RemapAction::GyroToggle);
    let mut state = RemapState::default();
    let (btns, gyro) = state.apply(Buttons::GL, &profile);
    assert!(!btns.contains(Buttons::GL) && btns.contains(Buttons::L_STICK) && gyro);
    let (btns, gyro) = state.apply(Buttons::GR, &profile);
    assert!(!btns.contains(Buttons::GR) && !gyro);
    assert!(!state.apply(Buttons::CHAT, &profile).1);
    assert!(!state.apply(Buttons::empty(), &profile).1);
    assert!(state.apply(Buttons::CHAT, &profile).1);
}

#[test]
fn remap_gyro_enable_hold() {
    let mut profile = RemapProfile::default();
    profile
        .bindings
        .insert(ButtonName::Gl, RemapAction::GyroEnable);
    let mut state = RemapState::default();
    assert!(!state.apply(Buttons::empty(), &profile).1);
    assert!(state.apply(Buttons::GL, &profile).1);
}

#[test]
fn calibration_toml_supports_remap() {
    let mut cal = ControllerCalibration::default();
    cal.remap.bindings.insert(
        ButtonName::Gl,
        RemapAction::Button {
            target: ButtonName::LStick,
        },
    );
    cal.remap
        .bindings
        .insert(ButtonName::Chat, RemapAction::GyroToggle);
    let text = toml::to_string(&cal).unwrap();
    let parsed: ControllerCalibration = toml::from_str(&text).unwrap();
    assert_eq!(parsed, cal);
}

#[test]
fn ble_init_packets_sequence_and_no_pairing() {
    let pkts = ble_init_packets(1);
    assert_eq!(pkts.len(), 5);
    assert!(pkts
        .iter()
        .all(|p| p[0] != 0x15 && p[1] == 0x91 && p[2] == 0x01));
    assert_eq!((pkts[0][0], pkts[0][3], pkts[0][8]), (0x03, 0x0a, 0x09));
    assert_eq!((pkts[1][0], pkts[1][3]), (0x0c, 0x02));
    assert_eq!((pkts[2][0], pkts[2][3]), (0x0a, 0x02));
    assert_eq!((pkts[3][0], pkts[3][3], pkts[3][8]), (0x09, 0x07, 0x01));
    assert_eq!((pkts[4][0], pkts[4][3]), (0x0c, 0x04));
}

#[test]
fn parse_ble_report_supports_0x0e_and_shifted() {
    let mut r0e = [0u8; 64];
    r0e[0] = REPORT_ID_BLE_PROCON2;
    r0e[1] = 42;
    r0e[3] = Buttons::A.bits() as u8;
    let parsed = parse_ble_report(&r0e).unwrap();
    assert_eq!(parsed.report_id, REPORT_ID_BLE_PROCON2);
    assert_eq!(parsed.counter, 42);
    assert!(parsed.buttons.contains(Buttons::A));

    let mut shifted = [0u8; 63];
    shifted[0] = 7;
    shifted[2] = Buttons::B.bits() as u8;
    let parsed_shifted = parse_ble_report(&shifted).unwrap();
    assert_eq!(parsed_shifted.report_id, REPORT_ID_STANDARD);
    assert_eq!(parsed_shifted.counter, 7);
    assert!(parsed_shifted.buttons.contains(Buttons::B));

    assert!(parse_ble_report(&[0xaa; 20]).is_none());
}

fn pack_stick_pair(x: u16, y: u16) -> [u8; 3] {
    [
        (x & 0xff) as u8,
        (((x >> 8) & 0x0f) | ((y & 0x0f) << 4)) as u8,
        ((y >> 4) & 0xff) as u8,
    ]
}

#[test]
fn ble_shifted_63b_counter_0x05_0x09_0x0e_not_misaligned() {
    for ctr in [0x05u8, 0x09, 0x0e] {
        let mut frame = [0u8; 63];
        frame[0] = ctr;
        frame[5..8].copy_from_slice(&pack_stick_pair(2048, 2048));
        frame[47] = 0x7f;
        frame[48..50].copy_from_slice(&4096i16.to_le_bytes());
        let rep = parse_ble_report(&frame).unwrap();
        assert_eq!(rep.counter, ctr);
        assert_eq!(rep.buttons, Buttons::empty());
        assert_eq!(rep.left_stick, RawStick { x: 2048, y: 2048 });
        assert_eq!(rep.imu.unwrap().accel[0], 4096);
    }
}

#[test]
fn spi_switch2_left_and_user_magic_stick_cal() {
    let mut raw = [0u8; 9];
    raw[0..3].copy_from_slice(&pack_stick_pair(2048, 2040));
    raw[3..6].copy_from_slice(&pack_stick_pair(1650, 1600));
    raw[6..9].copy_from_slice(&pack_stick_pair(1620, 1590));
    let left = parse_spi_stick_cal(&raw, true).unwrap();
    assert_eq!((left.x.min, left.x.center, left.x.max), (428, 2048, 3698));

    let mut user = [0u8; 11];
    assert_eq!(parse_spi_user_stick_cal(&user, true), None);
    user[0..2].copy_from_slice(&NS2_USER_CAL_MAGIC);
    user[2..11].copy_from_slice(&raw);
    let parsed = parse_spi_user_stick_cal(&user, true).unwrap();
    assert_eq!(parsed.x.center, 2048);
}

#[test]
fn gyro_bias_not_double_subtracted_with_drift_tracker() {
    let cal = ImuCalibration {
        accel_offset: [0; 3],
        gyro_bias: [27, -10, 5],
    };
    let raw = ImuSample {
        accel: [0, 0, 4096],
        gyro: [29, -8, 6],
    };
    let mut drift = GyroDriftTracker::default();
    let mut scaled = ImuSample::default().to_scaled();
    for _ in 0..400 {
        scaled = drift.update_and_adjust(cal.remove_bias(raw)).to_scaled();
    }
    assert_eq!(scaled.gyro, [0, 0, 0]);
}
