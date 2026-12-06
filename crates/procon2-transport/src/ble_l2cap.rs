use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use procon2_protocol::{
    build_ble_stop_report, parse_ble_report, ControllerCalibration, InputReport,
};
use tokio::io::unix::AsyncFd;

use crate::ble_att::{encode_write_cmd, parse_mac_le, parse_notification};
use crate::ble_hci::{is_retryable_interval_err, request_fast_le_interval, set_ble_conn_interval};
use crate::ble_l2cap_cal::setup_att;
use crate::ble_spi::{map_sock_err, start_connect, wait_connected, InputRateTracker};
use crate::TransportError;

const AF_BLUETOOTH: libc::c_int = 31;
const BTPROTO_L2CAP: libc::c_int = 0;
const SOL_BLUETOOTH: libc::c_int = 274;
const BT_SECURITY: libc::c_int = 4;
const BT_SECURITY_LOW: u8 = 1;
const ATT_CID_LE: u16 = 4u16.to_le();
const BDADDR_LE_PUBLIC: u8 = 1;
const BDADDR_LE_RANDOM: u8 = 2;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SockAddrL2 {
    pub l2_family: libc::sa_family_t,
    pub l2_psm: u16,
    pub l2_bdaddr: [u8; 6],
    pub l2_cid: u16,
    pub l2_bdaddr_type: u8,
    pub _pad: u8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct BtSecurity {
    pub level: u8,
    pub key_size: u8,
}

pub struct L2capAttClient {
    fd: AsyncFd<OwnedFd>,
    pub handles: crate::ble_att::AttHandles,
    pub input_cccd: u16,
    pub cmd_cccd: u16,
    buf: [u8; 256],
    rate: InputRateTracker,
}

impl L2capAttClient {
    pub async fn connect(
        address: &str,
        adapter: &str,
        is_random: bool,
        player: u8,
    ) -> Result<(Self, ControllerCalibration), TransportError> {
        let fd = connect_with_interval_fallback(address, adapter, is_random).await?;
        request_fast_le_interval(fd.as_raw_fd(), adapter);
        let def = crate::ble_att::AttHandles::default();
        let mut client = Self {
            fd,
            handles: def,
            input_cccd: def.input + 1,
            cmd_cccd: def.cmd_notify + 1,
            buf: [0u8; 256],
            rate: InputRateTracker::default(),
        };
        let cal = setup_att(&mut client, player).await;
        Ok((client, cal))
    }

    pub async fn next_raw_frame(&mut self) -> Result<Vec<u8>, TransportError> {
        let end = self.read_input_pdu_end().await?;
        Ok(self.buf[3..end].to_vec())
    }

    pub async fn next_report(&mut self) -> Result<InputReport, TransportError> {
        loop {
            let end = self.read_input_pdu_end().await?;
            if let Some(report) = parse_ble_report(&self.buf[3..end]) {
                return Ok(report);
            }
        }
    }

    async fn read_input_pdu_end(&mut self) -> Result<usize, TransportError> {
        loop {
            let n = self.read_pdu_len().await?;
            if let Some((handle, payload)) = parse_notification(&self.buf[..n]) {
                if handle == self.handles.input {
                    self.rate.record_frame(payload);
                    return Ok(n);
                }
            }
        }
    }

    pub fn write_pdu(&self, data: &[u8]) -> Result<(), TransportError> {
        // SAFETY: fd owns a valid connected L2CAP SEQPACKET socket.
        let n = unsafe { libc::send(self.fd.as_raw_fd(), data.as_ptr().cast(), data.len(), 0) };
        if n < 0 {
            return Err(map_sock_err(io::Error::last_os_error()));
        }
        Ok(())
    }

    pub async fn read_pdu(&mut self) -> Result<Vec<u8>, TransportError> {
        let n = self.read_pdu_len().await?;
        Ok(self.buf[..n].to_vec())
    }

    async fn read_pdu_len(&mut self) -> Result<usize, TransportError> {
        loop {
            let mut guard = self.fd.readable().await?;
            // SAFETY: fd owns a valid non-blocking L2CAP SEQPACKET socket.
            let n = unsafe {
                libc::recv(
                    self.fd.as_raw_fd(),
                    self.buf.as_mut_ptr().cast(),
                    self.buf.len(),
                    0,
                )
            };
            if n == 0 {
                return Err(TransportError::Disconnected);
            }
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::WouldBlock {
                    guard.clear_ready();
                    continue;
                }
                return Err(map_sock_err(err));
            }
            guard.retain_ready();
            return Ok(n as usize);
        }
    }

    pub fn send_rumble_raw(&self, pkt: &[u8]) -> Result<(), TransportError> {
        self.write_pdu(&encode_write_cmd(self.handles.rumble, pkt))
    }

    pub async fn disconnect(mut self) {
        let _ = self.send_rumble_raw(&build_ble_stop_report());
        let (input_cccd, cmd_cccd) = (self.input_cccd, self.cmd_cccd);
        crate::ble_l2cap_cal::write_cccd(&mut self, input_cccd, false).await;
        crate::ble_l2cap_cal::write_cccd(&mut self, cmd_cccd, false).await;
    }
}

async fn connect_with_interval_fallback(
    address: &str,
    adapter: &str,
    is_random: bool,
) -> Result<AsyncFd<OwnedFd>, TransportError> {
    let mut last_err = None;
    for (min_u, max_u) in [(6u16, 9u16), (6, 12), (12, 24), (24, 40)] {
        let tuned = set_ble_conn_interval(adapter, min_u, max_u);
        if tuned {
            tracing::info!(
                "BLE {adapter} interval set to {min_u}..{max_u} ({:.1}..{:.1} ms)",
                f32::from(min_u) * 1.25,
                f32::from(max_u) * 1.25
            );
        }
        match open_l2cap_att(address, is_random).await {
            Ok(fd) => return Ok(fd),
            Err(err) if tuned && is_retryable_interval_err(&err) => {
                tracing::warn!(
                    "L2CAP connect rejected at {min_u}..{max_u} ({err}), trying wider interval"
                );
                last_err = Some(err);
            }
            Err(err) => return Err(err),
        }
    }
    Err(last_err.unwrap_or(TransportError::Timeout("L2CAP connect")))
}

async fn open_l2cap_att(
    address: &str,
    is_random: bool,
) -> Result<AsyncFd<OwnedFd>, TransportError> {
    let mac = parse_mac_le(address)
        .ok_or_else(|| TransportError::Protocol(format!("invalid BLE address: {address}")))?;
    let raw = create_att_socket()?;
    // SAFETY: raw is a fresh valid fd owned exclusively by OwnedFd.
    let owned = unsafe { OwnedFd::from_raw_fd(raw) };
    let dst = SockAddrL2 {
        l2_family: AF_BLUETOOTH as libc::sa_family_t,
        l2_psm: 0,
        l2_bdaddr: mac,
        l2_cid: ATT_CID_LE,
        l2_bdaddr_type: if is_random {
            BDADDR_LE_RANDOM
        } else {
            BDADDR_LE_PUBLIC
        },
        _pad: 0,
    };
    start_connect(owned.as_raw_fd(), &dst)?;
    // SAFETY: owned wraps the valid non-blocking L2CAP fd for AsyncFd lifetime.
    let async_fd = unsafe { AsyncFd::register(owned) }.map_err(|e| e.into_parts().1)?;
    wait_connected(&async_fd).await?;
    Ok(async_fd)
}

fn create_att_socket() -> Result<libc::c_int, TransportError> {
    let flags = libc::SOCK_SEQPACKET | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC;
    // SAFETY: Standard POSIX socket creation for L2CAP SEQPACKET.
    let raw = unsafe { libc::socket(AF_BLUETOOTH, flags, BTPROTO_L2CAP) };
    if raw < 0 {
        return Err(TransportError::Io(io::Error::last_os_error()));
    }
    if let Err(err) = configure_att_socket(raw) {
        // SAFETY: Closing newly created fd on setup failure.
        unsafe { libc::close(raw) };
        return Err(TransportError::Io(err));
    }
    Ok(raw)
}

fn configure_att_socket(raw: libc::c_int) -> io::Result<()> {
    let sec = BtSecurity {
        level: BT_SECURITY_LOW,
        key_size: 0,
    };
    let sec_len = size_of::<BtSecurity>() as libc::socklen_t;
    let sec_ptr = (&sec as *const BtSecurity).cast();
    // SAFETY: Valid socket fd and initialized BtSecurity struct.
    let sec_rc = unsafe { libc::setsockopt(raw, SOL_BLUETOOTH, BT_SECURITY, sec_ptr, sec_len) };
    let local = SockAddrL2 {
        l2_family: AF_BLUETOOTH as libc::sa_family_t,
        l2_psm: 0,
        l2_bdaddr: [0u8; 6],
        l2_cid: ATT_CID_LE,
        l2_bdaddr_type: BDADDR_LE_PUBLIC,
        _pad: 0,
    };
    let addr_len = size_of::<SockAddrL2>() as libc::socklen_t;
    let addr_ptr = (&local as *const SockAddrL2).cast();
    // SAFETY: Valid socket fd and initialized SockAddrL2 struct.
    let bind_rc = unsafe { libc::bind(raw, addr_ptr, addr_len) };
    if sec_rc < 0 || bind_rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
