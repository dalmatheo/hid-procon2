use std::ffi::CString;
use std::io;
use std::os::fd::RawFd;

pub const UI_DEV_CREATE: libc::c_ulong = 0x5501;
pub const UI_DEV_DESTROY: libc::c_ulong = 0x5502;
pub const UI_DEV_SETUP: libc::c_ulong = 0x405c_5503;
pub const UI_ABS_SETUP: libc::c_ulong = 0x401c_5504;
pub const UI_SET_EVBIT: libc::c_ulong = 0x4004_5564;
pub const UI_SET_KEYBIT: libc::c_ulong = 0x4004_5565;
pub const UI_SET_ABSBIT: libc::c_ulong = 0x4004_5567;
pub const UI_SET_MSCBIT: libc::c_ulong = 0x4004_5568;
pub const UI_SET_FFBIT: libc::c_ulong = 0x4004_556b;
pub const UI_SET_PHYS: libc::c_ulong = 0x4008_556c;
pub const UI_SET_PROPBIT: libc::c_ulong = 0x4004_556e;
pub const UI_BEGIN_FF_UPLOAD: libc::c_ulong = 0xc068_55c8;
pub const UI_END_FF_UPLOAD: libc::c_ulong = 0x4068_55c9;
pub const UI_BEGIN_FF_ERASE: libc::c_ulong = 0xc00c_55ca;
pub const UI_END_FF_ERASE: libc::c_ulong = 0x400c_55cb;

pub const EV_SYN: u16 = 0x00;
pub const EV_KEY: u16 = 0x01;
pub const EV_ABS: u16 = 0x03;
pub const EV_MSC: u16 = 0x04;
pub const EV_FF: u16 = 0x15;
pub const EV_UINPUT: u16 = 0x0101;
pub const SYN_REPORT: u16 = 0x00;
pub const MSC_TIMESTAMP: u16 = 0x05;
pub const UI_FF_UPLOAD: u16 = 1;
pub const UI_FF_ERASE: u16 = 2;
pub const FF_RUMBLE: u16 = 0x50;
pub const FF_PERIODIC: u16 = 0x51;
pub const FF_GAIN: u16 = 0x60;
pub const INPUT_PROP_ACCELEROMETER: u16 = 0x06;
pub const BUS_USB: u16 = 0x03;
pub const BUS_BLUETOOTH: u16 = 0x05;

pub const BTN_SOUTH: u16 = 0x130;
pub const BTN_EAST: u16 = 0x131;
pub const BTN_NORTH: u16 = 0x133;
pub const BTN_WEST: u16 = 0x134;
pub const BTN_Z: u16 = 0x135;
pub const BTN_TL: u16 = 0x136;
pub const BTN_TR: u16 = 0x137;
pub const BTN_TL2: u16 = 0x138;
pub const BTN_TR2: u16 = 0x139;
pub const BTN_SELECT: u16 = 0x13a;
pub const BTN_START: u16 = 0x13b;
pub const BTN_MODE: u16 = 0x13c;
pub const BTN_THUMBL: u16 = 0x13d;
pub const BTN_THUMBR: u16 = 0x13e;
pub const BTN_DPAD_UP: u16 = 0x220;
pub const BTN_DPAD_DOWN: u16 = 0x221;
pub const BTN_DPAD_LEFT: u16 = 0x222;
pub const BTN_DPAD_RIGHT: u16 = 0x223;
pub const BTN_TRIGGER_HAPPY1: u16 = 0x2c0;
pub const BTN_TRIGGER_HAPPY2: u16 = 0x2c1;
pub const BTN_TRIGGER_HAPPY3: u16 = 0x2c2;

pub const ABS_X: u16 = 0x00;
pub const ABS_Y: u16 = 0x01;
pub const ABS_Z: u16 = 0x02;
pub const ABS_RX: u16 = 0x03;
pub const ABS_RY: u16 = 0x04;
pub const ABS_RZ: u16 = 0x05;
pub const ABS_HAT0X: u16 = 0x10;
pub const ABS_HAT0Y: u16 = 0x11;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct InputId {
    pub bustype: u16,
    pub vendor: u16,
    pub product: u16,
    pub version: u16,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct InputAbsinfo {
    pub value: i32,
    pub minimum: i32,
    pub maximum: i32,
    pub fuzz: i32,
    pub flat: i32,
    pub resolution: i32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct UinputSetup {
    pub id: InputId,
    pub name: [u8; 80],
    pub ff_effects_max: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct UinputAbsSetup {
    pub code: u16,
    pub absinfo: InputAbsinfo,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FfTrigger {
    pub button: u16,
    pub interval: u16,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FfReplay {
    pub length: u16,
    pub delay: u16,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FfEffect {
    pub effect_type: u16,
    pub id: i16,
    pub direction: u16,
    pub trigger: FfTrigger,
    pub replay: FfReplay,
    pub data: [u64; 4],
}

impl FfEffect {
    pub fn rumble_magnitudes(self) -> (u16, u16) {
        let bytes = self.data[0].to_ne_bytes();
        let strong = u16::from_ne_bytes([bytes[0], bytes[1]]);
        let weak = u16::from_ne_bytes([bytes[2], bytes[3]]);
        (strong, weak)
    }

    pub fn periodic_magnitude(self) -> u16 {
        let bytes = self.data[0].to_ne_bytes();
        i16::from_ne_bytes([bytes[4], bytes[5]]).unsigned_abs()
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct UinputFfUpload {
    pub request_id: u32,
    pub retval: i32,
    pub effect: FfEffect,
    pub old: FfEffect,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct UinputFfErase {
    pub request_id: u32,
    pub retval: i32,
    pub effect_id: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct RawInputEvent {
    pub tv_sec: i64,
    pub tv_usec: i64,
    pub event_type: u16,
    pub code: u16,
    pub value: i32,
}

pub fn copy_name(dst: &mut [u8], text: &str) {
    let len = text.len().min(dst.len().saturating_sub(1));
    dst[..len].copy_from_slice(&text.as_bytes()[..len]);
}

pub fn ioctl_val(fd: RawFd, req: libc::c_ulong, val: libc::c_int) -> io::Result<()> {
    // SAFETY: Caller supplies a valid uinput fd and scalar ioctl argument.
    let rc = unsafe { libc::ioctl(fd, req, val) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn ioctl_ref<T>(fd: RawFd, req: libc::c_ulong, val: &mut T) -> io::Result<()> {
    // SAFETY: Caller supplies a valid uinput fd and initialized mutable reference matching req.
    let rc = unsafe { libc::ioctl(fd, req, val as *mut T) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn ioctl_phys(fd: RawFd, phys: &str) -> io::Result<()> {
    let cstr = CString::new(phys).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: cstr stays alive across the ioctl call.
    let rc = unsafe { libc::ioctl(fd, UI_SET_PHYS, cstr.as_ptr()) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn write_events(fd: RawFd, events: &[RawInputEvent]) -> io::Result<()> {
    if events.is_empty() {
        return Ok(());
    }
    let byte_len = std::mem::size_of_val(events);
    // SAFETY: RawInputEvent is plain repr(C) data with no padding uninit guarantees broken.
    let written = unsafe { libc::write(fd, events.as_ptr().cast(), byte_len) };
    if written < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn read_event(fd: RawFd) -> io::Result<Option<RawInputEvent>> {
    let mut ev = RawInputEvent::default();
    let size = std::mem::size_of::<RawInputEvent>();
    // SAFETY: ev is a valid repr(C) buffer of size bytes.
    let n = unsafe { libc::read(fd, (&mut ev as *mut RawInputEvent).cast(), size) };
    if n < 0 {
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::WouldBlock {
            return Ok(None);
        }
        return Err(err);
    }
    if n as usize == size {
        Ok(Some(ev))
    } else {
        Ok(None)
    }
}
