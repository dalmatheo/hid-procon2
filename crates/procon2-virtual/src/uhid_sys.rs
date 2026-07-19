use std::io;
use std::os::fd::RawFd;

pub const UHID_CREATE2: u32 = 11;
pub const UHID_INPUT2: u32 = 12;
pub const UHID_DESTROY: u32 = 1;
pub const UHID_OUTPUT: u32 = 6;
pub const UHID_DATA_MAX: usize = 4096;
pub const UHID_EVENT_PAYLOAD_SIZE: usize = 4376;

pub const HID_INPUT_REPORT_ID: u8 = 0x01;
pub const HID_OUTPUT_REPORT_ID: u8 = 0x02;
pub const HID_INPUT_REPORT_SIZE: usize = 26;

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct UhidCreate2Req {
    pub name: [u8; 128],
    pub phys: [u8; 64],
    pub uniq: [u8; 64],
    pub rd_size: u16,
    pub bus: u16,
    pub vendor: u32,
    pub product: u32,
    pub version: u32,
    pub country: u32,
    pub rd_data: [u8; UHID_DATA_MAX],
}

impl Default for UhidCreate2Req {
    fn default() -> Self {
        Self {
            name: [0; 128],
            phys: [0; 64],
            uniq: [0; 64],
            rd_size: 0,
            bus: 0,
            vendor: 0,
            product: 0,
            version: 0,
            country: 0,
            rd_data: [0; UHID_DATA_MAX],
        }
    }
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct UhidInput2Req {
    pub size: u16,
    pub data: [u8; UHID_DATA_MAX],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct UhidOutputReq {
    pub data: [u8; UHID_DATA_MAX],
    pub size: u16,
    pub rtype: u8,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct UhidEvent {
    pub event_type: u32,
    pub payload: [u8; UHID_EVENT_PAYLOAD_SIZE],
}

impl Default for UhidEvent {
    fn default() -> Self {
        Self {
            event_type: 0,
            payload: [0; UHID_EVENT_PAYLOAD_SIZE],
        }
    }
}

pub const HID_REPORT_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, 0x09, 0x05, 0xa1, 0x01, 0x85, 0x01, 0x05, 0x09, 0x19, 0x01, 0x29, 0x15, 0x15, 0x00,
    0x25, 0x01, 0x75, 0x01, 0x95, 0x15, 0x81, 0x02, 0x75, 0x03, 0x95, 0x01, 0x81, 0x01, 0x05, 0x01,
    0x09, 0x39, 0x15, 0x00, 0x25, 0x07, 0x35, 0x00, 0x46, 0x3b, 0x01, 0x65, 0x14, 0x75, 0x04, 0x95,
    0x01, 0x81, 0x42, 0x75, 0x04, 0x95, 0x01, 0x81, 0x01, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09,
    0x32, 0x09, 0x35, 0x16, 0x00, 0x80, 0x26, 0xff, 0x7f, 0x75, 0x10, 0x95, 0x04, 0x81, 0x02, 0x06,
    0x00, 0xff, 0x09, 0x20, 0x16, 0x00, 0x80, 0x26, 0xff, 0x7f, 0x75, 0x10, 0x95, 0x06, 0x81, 0x02,
    0x05, 0x06, 0x09, 0x20, 0x15, 0x00, 0x25, 0x64, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02, 0x85, 0x02,
    0x06, 0x00, 0xff, 0x09, 0x21, 0x15, 0x00, 0x26, 0xff, 0x00, 0x75, 0x08, 0x95, 0x05, 0x91, 0x02,
    0xc0,
];

pub fn hat_from_xy(hx: i32, hy: i32) -> u8 {
    match (hx, hy) {
        (0, -1) => 0,
        (1, -1) => 1,
        (1, 0) => 2,
        (1, 1) => 3,
        (0, 1) => 4,
        (-1, 1) => 5,
        (-1, 0) => 6,
        (-1, -1) => 7,
        _ => 0x0f,
    }
}

pub fn write_uhid_event(fd: RawFd, event: &UhidEvent) -> io::Result<()> {
    let size = std::mem::size_of::<UhidEvent>();
    // SAFETY: UhidEvent is repr(C, packed) initialized byte storage.
    let rc = unsafe { libc::write(fd, (event as *const UhidEvent).cast(), size) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn read_uhid_event(fd: RawFd) -> io::Result<Option<UhidEvent>> {
    let mut event = UhidEvent::default();
    let size = std::mem::size_of::<UhidEvent>();
    // SAFETY: event is an initialized repr(C, packed) buffer of size bytes.
    let n = unsafe { libc::read(fd, (&mut event as *mut UhidEvent).cast(), size) };
    if n < 0 {
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::WouldBlock {
            return Ok(None);
        }
        return Err(err);
    }
    if n as usize >= 4 {
        Ok(Some(event))
    } else {
        Ok(None)
    }
}
