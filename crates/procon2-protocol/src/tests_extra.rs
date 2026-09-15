use crate::{
    BatterySmoother, ButtonName, Buttons, ControllerCalibration, FrameTimestamp, GyroDriftTracker,
    ImuSample, RemapAction, RemapProfile, RemapState, FRAME_PERIOD_US,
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
