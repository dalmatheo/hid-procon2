use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

use procon2_protocol::{Buttons, RumblePair, ScaledImu};
use tokio::io::unix::AsyncFd;

use crate::uhid_sys::*;
use crate::uinput_sys::copy_name;
use crate::{ForceFeedbackEvent, VirtualDeviceSpec, VirtualError};

pub struct UhidOutput {
    fd: AsyncFd<std::fs::File>,
}

impl UhidOutput {
    pub fn create(spec: &VirtualDeviceSpec) -> Result<Self, VirtualError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/uhid")?;
        let req = build_create_req(spec);
        let event = pack_create_event(&req);
        write_uhid_event(file.as_raw_fd(), &event)?;
        // SAFETY: File owns the /dev/uhid descriptor for the lifetime of AsyncFd.
        let fd = unsafe { AsyncFd::register(file) }.map_err(|e| e.into_parts().1)?;
        Ok(Self { fd })
    }

    pub fn update_state(
        &mut self,
        buttons: Buttons,
        left: (i16, i16),
        right: (i16, i16),
        imu: Option<ScaledImu>,
        battery_percent: u8,
    ) -> Result<(), VirtualError> {
        let report = pack_input_report(buttons, left, right, imu, battery_percent);
        let mut event = UhidEvent {
            event_type: UHID_INPUT2,
            ..Default::default()
        };
        let len_bytes = (report.len() as u16).to_le_bytes();
        event.payload[0..2].copy_from_slice(&len_bytes);
        event.payload[2..2 + report.len()].copy_from_slice(&report);
        write_uhid_event(self.fd.as_raw_fd(), &event)?;
        Ok(())
    }

    pub async fn next_ff_event(&mut self) -> Result<Option<ForceFeedbackEvent>, VirtualError> {
        let mut guard = self.fd.readable().await?;
        let maybe_ev = read_uhid_event(self.fd.as_raw_fd())?;
        guard.clear_ready();
        let Some(event) = maybe_ev else {
            return Ok(None);
        };
        if event.event_type != UHID_OUTPUT {
            return Ok(None);
        }
        Ok(parse_uhid_output(&event.payload))
    }
}

impl Drop for UhidOutput {
    fn drop(&mut self) {
        let destroy = UhidEvent {
            event_type: UHID_DESTROY,
            ..Default::default()
        };
        let _ = write_uhid_event(self.fd.as_raw_fd(), &destroy);
    }
}

fn build_create_req(spec: &VirtualDeviceSpec) -> UhidCreate2Req {
    let mut req = UhidCreate2Req {
        rd_size: HID_REPORT_DESCRIPTOR.len() as u16,
        bus: spec.bus,
        vendor: u32::from(spec.vendor),
        product: u32::from(spec.product),
        version: 1,
        ..Default::default()
    };
    copy_name(&mut req.name, &spec.name);
    copy_name(&mut req.phys, &spec.phys);
    copy_name(&mut req.uniq, &spec.uniq);
    req.rd_data[..HID_REPORT_DESCRIPTOR.len()].copy_from_slice(HID_REPORT_DESCRIPTOR);
    req
}

fn pack_create_event(req: &UhidCreate2Req) -> UhidEvent {
    let mut event = UhidEvent {
        event_type: UHID_CREATE2,
        ..Default::default()
    };
    let size = std::mem::size_of::<UhidCreate2Req>();
    // SAFETY: UhidCreate2Req is repr(C, packed) with no invalid bit patterns.
    let bytes = unsafe { std::slice::from_raw_parts((req as *const UhidCreate2Req).cast(), size) };
    event.payload[..size].copy_from_slice(bytes);
    event
}

pub fn pack_input_report(
    buttons: Buttons,
    left: (i16, i16),
    right: (i16, i16),
    imu: Option<ScaledImu>,
    battery_percent: u8,
) -> [u8; HID_INPUT_REPORT_SIZE] {
    let mut buf = [0u8; HID_INPUT_REPORT_SIZE];
    buf[0] = HID_INPUT_REPORT_ID;
    let b = buttons.bits().to_le_bytes();
    buf[1..4].copy_from_slice(&b[..3]);
    let (hx, hy) = buttons.dpad_hat();
    buf[4] = hat_from_xy(hx, hy);
    buf[5..7].copy_from_slice(&left.0.to_le_bytes());
    buf[7..9].copy_from_slice(&left.1.to_le_bytes());
    buf[9..11].copy_from_slice(&right.0.to_le_bytes());
    buf[11..13].copy_from_slice(&right.1.to_le_bytes());
    if let Some(sample) = imu {
        write_imu_i16(&mut buf[13..25], sample);
    }
    buf[25] = battery_percent.min(100);
    buf
}

fn write_imu_i16(dst: &mut [u8], sample: ScaledImu) {
    for i in 0..3 {
        let a = sample.accel[i].clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        dst[i * 2..i * 2 + 2].copy_from_slice(&a.to_le_bytes());
        let g = (sample.gyro[i] / 1000).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        dst[6 + i * 2..8 + i * 2].copy_from_slice(&g.to_le_bytes());
    }
}

pub fn parse_uhid_output(payload: &[u8]) -> Option<ForceFeedbackEvent> {
    if payload.len() < UHID_DATA_MAX + 3 {
        return None;
    }
    let size = u16::from_le_bytes([payload[UHID_DATA_MAX], payload[UHID_DATA_MAX + 1]]) as usize;
    if size < 5 || payload[0] != HID_OUTPUT_REPORT_ID {
        return None;
    }
    let strong = u16::from_le_bytes([payload[1], payload[2]]);
    let weak = u16::from_le_bytes([payload[3], payload[4]]);
    if strong == 0 && weak == 0 {
        return Some(ForceFeedbackEvent::Stop);
    }
    Some(ForceFeedbackEvent::SetRumble(RumblePair::from_ff(
        strong, weak,
    )))
}
