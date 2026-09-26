#[cfg(test)]
use std::time::{Duration, Instant};

use crate::uhid_battery::BATTERY_REPORT_DESCRIPTOR;
use crate::uinput_ff::FfState;
use crate::uinput_sys::{FfEffect, FfReplay, FF_PERIODIC, FF_RUMBLE};
use crate::ForceFeedbackEvent;

fn rumble_effect(id: i16, strong: u16, weak: u16, length_ms: u16, delay_ms: u16) -> FfEffect {
    let mut eff = FfEffect {
        effect_type: FF_RUMBLE,
        id,
        replay: FfReplay {
            length: length_ms,
            delay: delay_ms,
        },
        ..Default::default()
    };
    let mut bytes = [0u8; 8];
    bytes[0..2].copy_from_slice(&strong.to_ne_bytes());
    bytes[2..4].copy_from_slice(&weak.to_ne_bytes());
    eff.data[0] = u64::from_ne_bytes(bytes);
    eff
}

#[test]
fn ff_replay_duration_delay_and_expiry() {
    let mut ff = FfState::new();
    let now = Instant::now();
    assert!(ff.upload_effect(rumble_effect(1, 30000, 10000, 200, 50)));
    assert_eq!(ff.start_effect(1, now), Some(ForceFeedbackEvent::Stop));
    assert!(ff.next_deadline().is_some());

    let during = now + Duration::from_millis(80);
    assert!(matches!(
        ff.poll_timers(during),
        Some(ForceFeedbackEvent::SetRumble(p)) if !p.is_zero()
    ));

    let after = now + Duration::from_millis(300);
    assert_eq!(ff.poll_timers(after), Some(ForceFeedbackEvent::Stop));
    assert_eq!(ff.next_deadline(), None);
}

#[test]
fn ff_periodic_and_unsupported_rejection() {
    let mut ff = FfState::new();
    let mut periodic = FfEffect {
        effect_type: FF_PERIODIC,
        id: 2,
        ..Default::default()
    };
    let mut bytes = [0u8; 8];
    bytes[4..6].copy_from_slice(&(-24000i16).to_ne_bytes());
    periodic.data[0] = u64::from_ne_bytes(bytes);
    assert!(ff.upload_effect(periodic));
    assert_eq!(
        ff.effects.get(&2).map(|e| (e.strong, e.weak)),
        Some((24000, 12000))
    );

    let unsupported = FfEffect {
        effect_type: 0x52,
        id: 3,
        ..Default::default()
    };
    assert!(!ff.upload_effect(unsupported));
}

#[test]
fn ff_multi_effect_mixing() {
    let mut ff = FfState::new();
    let now = Instant::now();
    ff.upload_effect(rumble_effect(1, 40000, 0, 0, 0));
    ff.upload_effect(rumble_effect(2, 0, 50000, 0, 0));
    ff.start_effect(1, now);
    ff.start_effect(2, now);
    assert!(matches!(
        ff.mixed_event(now),
        ForceFeedbackEvent::SetRumble(p) if !p.is_zero()
    ));
    assert!(matches!(
        ff.stop_effect(1, now),
        ForceFeedbackEvent::SetRumble(p) if !p.is_zero()
    ));
    assert_eq!(ff.stop_effect(2, now), ForceFeedbackEvent::Stop);
}

#[test]
fn battery_descriptor_is_standalone() {
    assert_eq!(&BATTERY_REPORT_DESCRIPTOR[0..4], &[0x05, 0x06, 0x09, 0x20]);
    assert_eq!(BATTERY_REPORT_DESCRIPTOR.last(), Some(&0xc0));
    assert!(!BATTERY_REPORT_DESCRIPTOR
        .windows(2)
        .any(|w| w == [0x09, 0x05]));
}
