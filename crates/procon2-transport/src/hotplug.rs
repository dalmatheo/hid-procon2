use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use tokio::io::unix::AsyncFd;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotplugEvent {
    Added,
    Removed,
}

pub struct UsbHotplug {
    fd: AsyncFd<OwnedFd>,
    buf: [u8; 4096],
}

impl UsbHotplug {
    pub fn bind() -> io::Result<Self> {
        let owned = open_uevent_socket()?;
        // SAFETY: OwnedFd owns the netlink socket for the lifetime of AsyncFd.
        let fd = unsafe { AsyncFd::register(owned) }.map_err(|e| e.into_parts().1)?;
        Ok(Self {
            fd,
            buf: [0u8; 4096],
        })
    }

    pub async fn next_event(&mut self) -> io::Result<HotplugEvent> {
        loop {
            let mut guard = self.fd.readable().await?;
            match recv_packet(self.fd.as_raw_fd(), &mut self.buf) {
                Ok(n) => {
                    guard.retain_ready();
                    if let Some(ev) = parse_uevent(&self.buf[..n]) {
                        return Ok(ev);
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    guard.clear_ready();
                }
                Err(err) => return Err(err),
            }
        }
    }
}

pub fn parse_uevent(raw: &[u8]) -> Option<HotplugEvent> {
    let mut action = None;
    let mut subsystem = None;
    for part in raw.split(|b| *b == 0) {
        let Ok(line) = std::str::from_utf8(part) else {
            continue;
        };
        if let Some(val) = line.strip_prefix("ACTION=") {
            action = Some(val);
        } else if let Some(val) = line.strip_prefix("SUBSYSTEM=") {
            subsystem = Some(val);
        }
    }
    if !matches!(subsystem, Some("usb" | "hidraw")) {
        return None;
    }
    match action {
        Some("add") => Some(HotplugEvent::Added),
        Some("remove") => Some(HotplugEvent::Removed),
        _ => None,
    }
}

fn open_uevent_socket() -> io::Result<OwnedFd> {
    // SAFETY: Standard Linux netlink kobject uevent datagram socket creation.
    let raw = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            libc::NETLINK_KOBJECT_UEVENT,
        )
    };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: raw is a newly created valid socket descriptor.
    let owned = unsafe { OwnedFd::from_raw_fd(raw) };
    bind_netlink(owned.as_raw_fd())?;
    Ok(owned)
}

fn bind_netlink(fd: libc::c_int) -> io::Result<()> {
    // SAFETY: sockaddr_nl is plain C data; zeroing initializes padding cleanly.
    let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;
    addr.nl_groups = 1;
    // SAFETY: addr is properly initialized for AF_NETLINK bind.
    let rc = unsafe {
        libc::bind(
            fd,
            (&addr as *const libc::sockaddr_nl).cast(),
            std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
        )
    };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn recv_packet(fd: libc::c_int, buf: &mut [u8]) -> io::Result<usize> {
    // SAFETY: fd is a valid non-blocking netlink socket and buf is writable.
    let n = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(n as usize)
}
