use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

pub const USBDEVFS_BULK: libc::c_ulong = 0xc018_5502;
pub const USBDEVFS_CLAIMINTERFACE: libc::c_ulong = 0x8004_550f;
pub const USBDEVFS_RELEASEINTERFACE: libc::c_ulong = 0x8004_5510;
pub const USBDEVFS_DISCONNECT: libc::c_ulong = 0x5516;
pub const USBDEVFS_IOCTL: libc::c_ulong = 0xc010_5512;
pub const EVIOCGRAB: libc::c_ulong = 0x4004_4590;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct UsbdevfsBulkTransfer {
    pub ep: libc::c_uint,
    pub len: libc::c_uint,
    pub timeout: libc::c_uint,
    pub data: *mut c_void,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct UsbdevfsIoctl {
    pub ifno: libc::c_int,
    pub ioctl_code: libc::c_int,
    pub data: *mut c_void,
}

pub struct UsbfsInterface {
    file: File,
    iface_num: u8,
    ep_out: u8,
    ep_in: u8,
}

impl UsbfsInterface {
    pub fn open_and_claim(
        dev_path: &Path,
        iface_num: u8,
        ep_out: u8,
        ep_in: u8,
    ) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(dev_path)?;
        let fd = file.as_raw_fd();
        detach_kernel_driver(fd, i32::from(iface_num));
        let mut iface = libc::c_uint::from(iface_num);
        // SAFETY: fd is open to usbfs and iface points to initialized c_uint.
        let rc = unsafe { libc::ioctl(fd, USBDEVFS_CLAIMINTERFACE, &mut iface) };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            file,
            iface_num,
            ep_out,
            ep_in,
        })
    }

    pub fn bulk_write(&self, data: &[u8], timeout_ms: u32) -> io::Result<usize> {
        let mut stack = [0u8; 64];
        let mut heap;
        let ptr = if data.len() <= stack.len() {
            stack[..data.len()].copy_from_slice(data);
            stack.as_mut_ptr()
        } else {
            heap = data.to_vec();
            heap.as_mut_ptr()
        };
        let mut xfer = UsbdevfsBulkTransfer {
            ep: libc::c_uint::from(self.ep_out),
            len: data.len() as libc::c_uint,
            timeout: timeout_ms,
            data: ptr.cast(),
        };
        // SAFETY: file is claimed usbfs fd and backing buffer stays valid during ioctl.
        let rc = unsafe { libc::ioctl(self.file.as_raw_fd(), USBDEVFS_BULK, &mut xfer) };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(rc as usize)
    }

    pub fn bulk_read(&self, buf: &mut [u8], timeout_ms: u32) -> io::Result<usize> {
        let mut xfer = UsbdevfsBulkTransfer {
            ep: libc::c_uint::from(self.ep_in),
            len: buf.len() as libc::c_uint,
            timeout: timeout_ms,
            data: buf.as_mut_ptr().cast(),
        };
        // SAFETY: file is claimed usbfs fd and buf stays valid during ioctl.
        let rc = unsafe { libc::ioctl(self.file.as_raw_fd(), USBDEVFS_BULK, &mut xfer) };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(rc as usize)
    }
}

impl Drop for UsbfsInterface {
    fn drop(&mut self) {
        let mut iface = libc::c_uint::from(self.iface_num);
        // SAFETY: Best-effort release of claimed interface before closing fd.
        unsafe {
            libc::ioctl(self.file.as_raw_fd(), USBDEVFS_RELEASEINTERFACE, &mut iface);
        }
    }
}

pub struct EvdevGrab {
    file: File,
}

impl EvdevGrab {
    pub fn acquire(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        // SAFETY: file is a valid evdev fd and arg 1 enables exclusive grab.
        let rc = unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGRAB, 1 as libc::c_int) };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { file })
    }
}

impl Drop for EvdevGrab {
    fn drop(&mut self) {
        // SAFETY: Release exclusive evdev grab before closing file.
        unsafe {
            libc::ioctl(self.file.as_raw_fd(), EVIOCGRAB, 0 as libc::c_int);
        }
    }
}

fn detach_kernel_driver(fd: libc::c_int, iface: libc::c_int) {
    let mut cmd = UsbdevfsIoctl {
        ifno: iface,
        ioctl_code: USBDEVFS_DISCONNECT as libc::c_int,
        data: std::ptr::null_mut(),
    };
    // SAFETY: Best-effort disconnect; ENODATA is expected when no kernel driver is bound.
    unsafe {
        libc::ioctl(fd, USBDEVFS_IOCTL, &mut cmd);
    }
}
