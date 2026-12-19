use std::mem::size_of;

use procon2_protocol::{Buttons, ScaledImu};

use crate::uhid::{pack_input_report, parse_uhid_output};
use crate::uhid_sys::{
    hat_from_xy, UhidCreate2Req, UhidEvent, UhidInput2Req, UhidOutputReq, HID_INPUT_REPORT_ID,
    HID_INPUT_REPORT_SIZE, HID_OUTPUT_REPORT_ID, HID_REPORT_DESCRIPTOR, UHID_DATA_MAX,
};
use crate::uinput_ff::FfState;
use crate::uinput_gamepad::button_map;
use crate::uinput_sys::{
    FfEffect, UinputAbsSetup, UinputFfErase, UinputFfUpload, UinputSetup, BTN_EAST, BTN_NORTH,
    BTN_SOUTH, BTN_TRIGGER_HAPPY1, BTN_TRIGGER_HAPPY2, BTN_TRIGGER_HAPPY3, BTN_WEST, BTN_Z,
};
use crate::{ButtonLayout, ForceFeedbackEvent};

#[test]
fn uinput_kernel_abi_sizes() {
    assert_eq!(size_of::<UinputSetup>(), 92);
    assert_eq!(size_of::<UinputAbsSetup>(), 28);
    assert_eq!(size_of::<FfEffect>(), 48);
    assert_eq!(size_of::<UinputFfUpload>(), 104);
    assert_eq!(size_of::<UinputFfErase>(), 12);
}

#[test]
fn uhid_kernel_abi_sizes() {
    assert_eq!(size_of::<UhidCreate2Req>(), 4372);
    assert_eq!(size_of::<UhidInput2Req>(), 4098);
    assert_eq!(size_of::<UhidOutputReq>(), 4099);
    assert_eq!(size_of::<UhidEvent>(), 4380);
}

#[test]
fn hid_descriptor_and_input_report_packing() {
    assert_eq!(HID_REPORT_DESCRIPTOR[0], 0x05);
    assert_eq!(HID_REPORT_DESCRIPTOR[1], 0x01);
    assert_eq!(*HID_REPORT_DESCRIPTOR.last().unwrap(), 0xc0);
    assert!(HID_REPORT_DESCRIPTOR.windows(2).any(|w| w == [0x85, 0x01]));
    assert!(HID_REPORT_DESCRIPTOR.windows(2).any(|w| w == [0x85, 0x02]));

    let buttons = Buttons::A | Buttons::GL | Buttons::GR | Buttons::CHAT | Buttons::DPAD_RIGHT;
    let imu = ScaledImu {
        accel: [4096, -2048, 0],
        gyro: [15_000, -30_000, 5_000],
    };
    let rep = pack_input_report(buttons, (1000, -1000), (0, 32767), Some(imu), 83);
    assert_eq!(rep.len(), HID_INPUT_REPORT_SIZE);
    assert_eq!(rep[0], HID_INPUT_REPORT_ID);
    assert_eq!(rep[4], hat_from_xy(1, 0));
    assert_eq!(i16::from_le_bytes([rep[5], rep[6]]), 1000);
    assert_eq!(i16::from_le_bytes([rep[7], rep[8]]), -1000);
    assert_eq!(i16::from_le_bytes([rep[13], rep[14]]), 4096);
    assert_eq!(i16::from_le_bytes([rep[19], rep[20]]), 15);
    assert_eq!(rep[25], 83);
}

#[test]
fn uhid_output_report_parsing() {
    let mut payload = vec![0u8; UHID_DATA_MAX + 3];
    payload[0] = HID_OUTPUT_REPORT_ID;
    payload[1..3].copy_from_slice(&40000u16.to_le_bytes());
    payload[3..5].copy_from_slice(&12000u16.to_le_bytes());
    payload[UHID_DATA_MAX..UHID_DATA_MAX + 2].copy_from_slice(&6u16.to_le_bytes());
    match parse_uhid_output(&payload) {
        Some(ForceFeedbackEvent::SetRumble(pair)) => assert!(!pair.is_zero()),
        other => panic!("expected SetRumble, got {other:?}"),
    }

    payload[1..5].fill(0);
    assert_eq!(parse_uhid_output(&payload), Some(ForceFeedbackEvent::Stop));
}

#[test]
fn button_layouts_and_ff_gain_scaling() {
    let nintendo = button_map(ButtonLayout::Nintendo);
    assert_eq!(nintendo.len(), 17);
    assert!(nintendo.contains(&(Buttons::A, BTN_EAST)));
    assert!(nintendo.contains(&(Buttons::B, BTN_SOUTH)));
    assert!(nintendo.contains(&(Buttons::X, BTN_WEST)));
    assert!(nintendo.contains(&(Buttons::Y, BTN_NORTH)));
    assert!(nintendo.contains(&(Buttons::CAPTURE, BTN_Z)));
    assert!(nintendo.contains(&(Buttons::GL, BTN_TRIGGER_HAPPY1)));
    assert!(nintendo.contains(&(Buttons::GR, BTN_TRIGGER_HAPPY2)));
    assert!(nintendo.contains(&(Buttons::CHAT, BTN_TRIGGER_HAPPY3)));

    let xbox = button_map(ButtonLayout::Xbox);
    assert!(xbox.contains(&(Buttons::A, BTN_SOUTH)));
    assert!(xbox.contains(&(Buttons::B, BTN_EAST)));
    assert!(xbox.contains(&(Buttons::X, BTN_NORTH)));
    assert!(xbox.contains(&(Buttons::Y, BTN_WEST)));

    let mut eff = FfEffect::default();
    let mut bytes = [0u8; 8];
    bytes[0..2].copy_from_slice(&50000u16.to_ne_bytes());
    bytes[2..4].copy_from_slice(&20000u16.to_ne_bytes());
    eff.data[0] = u64::from_ne_bytes(bytes);
    assert_eq!(eff.rumble_magnitudes(), (50000, 20000));

    let mut ff = FfState::new();
    eff.effect_type = crate::uinput_sys::FF_RUMBLE;
    eff.id = 1;
    assert!(ff.upload_effect(eff));
    assert!(matches!(
        ff.start_effect(1, std::time::Instant::now()),
        Some(ForceFeedbackEvent::SetRumble(p)) if !p.is_zero()
    ));
    ff.gain = 0;
    assert_eq!(
        ff.mixed_event(std::time::Instant::now()),
        ForceFeedbackEvent::Stop
    );
}
