use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use crate::ble_hci::is_socket_hung_up;
use crate::ble_spi::map_sock_err;
use crate::TransportError;

#[test]
fn socket_hangup_detects_closed_seqpacket_peer() {
    let mut fds = [0 as libc::c_int; 2];
    let rc = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    };
    assert_eq!(rc, 0);
    let a = unsafe { OwnedFd::from_raw_fd(fds[0]) };
    let b = unsafe { OwnedFd::from_raw_fd(fds[1]) };
    assert!(!is_socket_hung_up(a.as_raw_fd()));
    drop(b);
    assert!(is_socket_hung_up(a.as_raw_fd()));
}

#[test]
fn map_sock_err_classifies_bt_disconnects() {
    for code in [
        libc::ETIMEDOUT,
        libc::ECONNABORTED,
        libc::EHOSTDOWN,
        libc::EHOSTUNREACH,
        libc::ENOTCONN,
        libc::ECONNRESET,
    ] {
        let err = map_sock_err(io::Error::from_raw_os_error(code));
        assert!(matches!(err, TransportError::Disconnected));
    }
    let other = map_sock_err(io::Error::from_raw_os_error(libc::EINVAL));
    assert!(matches!(other, TransportError::Io(_)));
}
