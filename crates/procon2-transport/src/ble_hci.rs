use std::mem::size_of;

use crate::TransportError;

const AF_BLUETOOTH: libc::c_int = 31;
const BTPROTO_HCI: libc::c_int = 1;
const SOL_L2CAP: libc::c_int = 6;
const L2CAP_CONNINFO: libc::c_int = 2;
const HCI_COMMAND_PKT: u8 = 0x01;
const HCI_OP_LE_CONN_UPDATE: u16 = 0x2013;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct L2capConnInfo {
    pub hci_handle: u16,
    pub dev_class: [u8; 3],
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SockAddrHci {
    pub hci_family: libc::sa_family_t,
    pub hci_dev: u16,
    pub hci_channel: u16,
}

pub fn adapter_name_from_path(device_path: &str) -> &str {
    device_path
        .split('/')
        .find(|seg| seg.starts_with("hci") && seg.len() > 3)
        .unwrap_or("hci0")
}

pub fn hci_dev_index(adapter: &str) -> Option<u16> {
    adapter.strip_prefix("hci")?.parse::<u16>().ok()
}

pub fn encode_le_conn_update(
    handle: u16,
    min_u: u16,
    max_u: u16,
    latency: u16,
    timeout: u16,
) -> [u8; 18] {
    let op = HCI_OP_LE_CONN_UPDATE.to_le_bytes();
    let h = handle.to_le_bytes();
    let mn = min_u.to_le_bytes();
    let mx = max_u.to_le_bytes();
    let lt = latency.to_le_bytes();
    let to = timeout.to_le_bytes();
    [
        HCI_COMMAND_PKT,
        op[0],
        op[1],
        0x0e,
        h[0],
        h[1],
        mn[0],
        mn[1],
        mx[0],
        mx[1],
        lt[0],
        lt[1],
        to[0],
        to[1],
        0,
        0,
        0,
        0,
    ]
}

pub fn is_retryable_interval_err(err: &TransportError) -> bool {
    matches!(
        err,
        TransportError::Io(io_err)
            if matches!(
                io_err.raw_os_error(),
                Some(libc::ENOSYS | libc::EINVAL | libc::EOPNOTSUPP)
            )
    )
}

pub fn set_ble_conn_interval(adapter: &str, min_units: u16, max_units: u16) -> bool {
    let base = format!("/sys/kernel/debug/bluetooth/{adapter}");
    let min_p = format!("{base}/conn_min_interval");
    let max_p = format!("{base}/conn_max_interval");
    let min_s = min_units.to_string();
    let max_s = max_units.to_string();
    let ok = (std::fs::write(&min_p, &min_s).is_ok() && std::fs::write(&max_p, &max_s).is_ok())
        || (std::fs::write(&max_p, &max_s).is_ok() && std::fs::write(&min_p, &min_s).is_ok());
    let _ = std::fs::write(format!("{base}/conn_latency"), "0");
    ok
}

pub fn request_fast_le_interval(l2cap_fd: libc::c_int, adapter: &str) {
    let Some(handle) = get_hci_handle(l2cap_fd) else {
        tracing::debug!("L2CAP_CONNINFO unavailable for {adapter}");
        return;
    };
    let dev_id = hci_dev_index(adapter).unwrap_or(0);
    let cmd = encode_le_conn_update(handle, 6, 8, 0, 200);
    match send_hci_command(dev_id, &cmd) {
        Ok(()) => tracing::info!("requested HCI LE conn update handle=0x{handle:04x} 7.5..10.0 ms"),
        Err(err) => tracing::debug!("HCI LE conn update skipped for {adapter}: {err}"),
    }
}

fn get_hci_handle(l2cap_fd: libc::c_int) -> Option<u16> {
    let mut info = L2capConnInfo {
        hci_handle: 0,
        dev_class: [0; 3],
    };
    let mut len = size_of::<L2capConnInfo>() as libc::socklen_t;
    let ptr = (&mut info as *mut L2capConnInfo).cast();
    // SAFETY: Valid L2CAP socket fd and initialized L2capConnInfo buffer.
    let rc = unsafe { libc::getsockopt(l2cap_fd, SOL_L2CAP, L2CAP_CONNINFO, ptr, &mut len) };
    (rc == 0 && info.hci_handle != 0).then_some(info.hci_handle)
}

fn send_hci_command(dev_id: u16, cmd: &[u8]) -> std::io::Result<()> {
    // SAFETY: Opening a raw HCI socket to send a single LE connection update command.
    let fd = unsafe {
        libc::socket(
            AF_BLUETOOTH,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            BTPROTO_HCI,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let res = bind_and_write_hci(fd, dev_id, cmd);
    // SAFETY: Always closing the temporary HCI socket fd.
    unsafe { libc::close(fd) };
    res
}

fn bind_and_write_hci(fd: libc::c_int, dev_id: u16, cmd: &[u8]) -> std::io::Result<()> {
    let addr = SockAddrHci {
        hci_family: AF_BLUETOOTH as libc::sa_family_t,
        hci_dev: dev_id,
        hci_channel: 0,
    };
    let addr_ptr = (&addr as *const SockAddrHci).cast();
    let addr_len = size_of::<SockAddrHci>() as libc::socklen_t;
    // SAFETY: Binding newly created HCI socket to the target adapter index.
    if unsafe { libc::bind(fd, addr_ptr, addr_len) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: Writing complete HCI command packet into bound raw HCI socket.
    if unsafe { libc::write(fd, cmd.as_ptr().cast(), cmd.len()) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

pub fn create_att_socket(
    local: &crate::ble_l2cap::SockAddrL2,
) -> Result<libc::c_int, TransportError> {
    let flags = libc::SOCK_SEQPACKET | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC;
    // SAFETY: Standard POSIX socket creation for L2CAP SEQPACKET.
    let raw = unsafe { libc::socket(AF_BLUETOOTH, flags, 0) };
    if raw < 0 {
        return Err(TransportError::Io(std::io::Error::last_os_error()));
    }
    if let Err(err) = configure_att_socket(raw, local) {
        // SAFETY: Closing newly created fd on setup failure.
        unsafe { libc::close(raw) };
        return Err(TransportError::Io(err));
    }
    Ok(raw)
}

fn configure_att_socket(
    raw: libc::c_int,
    local: &crate::ble_l2cap::SockAddrL2,
) -> std::io::Result<()> {
    let sec = crate::ble_l2cap::BtSecurity {
        level: 1,
        key_size: 0,
    };
    let s_ptr = (&sec as *const crate::ble_l2cap::BtSecurity).cast();
    let s_len = size_of::<crate::ble_l2cap::BtSecurity>() as libc::socklen_t;
    // SAFETY: Valid socket fd and initialized BtSecurity struct.
    let sec_rc = unsafe { libc::setsockopt(raw, 274, 4, s_ptr, s_len) };
    let a_ptr = (local as *const crate::ble_l2cap::SockAddrL2).cast();
    let a_len = size_of::<crate::ble_l2cap::SockAddrL2>() as libc::socklen_t;
    // SAFETY: Valid socket fd and initialized SockAddrL2 struct.
    let bind_rc = unsafe { libc::bind(raw, a_ptr, a_len) };
    if sec_rc < 0 || bind_rc < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

pub fn is_socket_hung_up(fd: libc::c_int) -> bool {
    let flags = libc::POLLERR | libc::POLLHUP | libc::POLLRDHUP;
    let mut pfd = libc::pollfd {
        fd,
        events: flags,
        revents: 0,
    };
    // SAFETY: Valid owned socket fd and initialized pollfd struct with zero timeout.
    let rc = unsafe { libc::poll(&mut pfd, 1, 0) };
    rc < 0
        || (pfd.revents & (flags | libc::POLLNVAL)) != 0
        || crate::ble_spi::check_so_error(fd).is_err()
}
