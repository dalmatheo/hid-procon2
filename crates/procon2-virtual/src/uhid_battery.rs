use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

use crate::uhid_sys::{
    write_uhid_event, UhidCreate2Req, UhidEvent, UHID_CREATE2, UHID_DESTROY, UHID_INPUT2,
};
use crate::uinput_sys::copy_name;
use crate::{VirtualDeviceSpec, VirtualError};

pub const BATTERY_REPORT_DESCRIPTOR: &[u8] = &[
    0x05, 0x06, 0x09, 0x20, 0xa1, 0x01, 0x85, 0x01, 0x05, 0x06, 0x09, 0x20, 0x15, 0x00, 0x25, 0x64,
    0x75, 0x08, 0x95, 0x01, 0x81, 0x02, 0xc0,
];

pub struct VirtualBattery {
    file: File,
    last_percent: Option<u8>,
}

impl VirtualBattery {
    pub fn create(spec: &VirtualDeviceSpec) -> Result<Self, VirtualError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/uhid")?;
        let req = build_battery_create_req(spec);
        let event = pack_battery_create_event(&req);
        write_uhid_event(file.as_raw_fd(), &event)?;
        Ok(Self {
            file,
            last_percent: None,
        })
    }

    pub fn update(&mut self, percent: u8) -> Result<(), VirtualError> {
        let clamped = percent.min(100);
        if self.last_percent == Some(clamped) {
            return Ok(());
        }
        let mut event = UhidEvent {
            event_type: UHID_INPUT2,
            ..Default::default()
        };
        event.payload[0..2].copy_from_slice(&2u16.to_le_bytes());
        event.payload[2] = 0x01;
        event.payload[3] = clamped;
        write_uhid_event(self.file.as_raw_fd(), &event)?;
        self.last_percent = Some(clamped);
        Ok(())
    }
}

impl Drop for VirtualBattery {
    fn drop(&mut self) {
        let destroy = UhidEvent {
            event_type: UHID_DESTROY,
            ..Default::default()
        };
        let _ = write_uhid_event(self.file.as_raw_fd(), &destroy);
    }
}

fn build_battery_create_req(spec: &VirtualDeviceSpec) -> UhidCreate2Req {
    let mut req = UhidCreate2Req {
        rd_size: BATTERY_REPORT_DESCRIPTOR.len() as u16,
        bus: spec.bus,
        vendor: u32::from(spec.vendor),
        product: u32::from(spec.product),
        version: 1,
        ..Default::default()
    };
    copy_name(&mut req.name, &format!("{} (Battery)", spec.name));
    copy_name(&mut req.phys, &spec.phys);
    copy_name(&mut req.uniq, &spec.uniq);
    req.rd_data[..BATTERY_REPORT_DESCRIPTOR.len()].copy_from_slice(BATTERY_REPORT_DESCRIPTOR);
    req
}

fn pack_battery_create_event(req: &UhidCreate2Req) -> UhidEvent {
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
