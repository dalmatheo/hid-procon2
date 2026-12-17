use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::Duration;

use procon2_protocol::{
    build_usb_rumble_report, build_usb_stop_report, enable_features, parse_spi_gyro_bias,
    parse_spi_response, parse_spi_stick_cal, parse_spi_user_stick_cal, parse_usb_report,
    set_player_leds, spi_read_command, usb_init_packets, ControllerCalibration, InputReport,
    RumblePair, Transport, FEATURE_MASK_FULL, SPI_ADDR_GYRO_BIAS, SPI_ADDR_LEFT_STICK,
    SPI_ADDR_RIGHT_STICK, SPI_ADDR_USER_LEFT_STICK, SPI_ADDR_USER_RIGHT_STICK,
};
use tokio::io::unix::AsyncFd;

use crate::sysfs::{find_bulk_endpoints, find_evdev_for_usb, find_hidraw_for_usb};
use crate::usbfs::{EvdevGrab, UsbfsInterface};
use crate::{DiscoveredDevice, TransportError};

const USB_VENDOR_IFACE: u8 = 1;
const BULK_TIMEOUT_MS: u32 = 150;

#[derive(Debug, Clone, Default)]
pub struct UsbSpiSnapshot {
    pub user_left: Option<Vec<u8>>,
    pub user_right: Option<Vec<u8>>,
    pub factory_left: Option<Vec<u8>>,
    pub factory_right: Option<Vec<u8>>,
    pub gyro_bias: Option<Vec<u8>>,
}

impl UsbSpiSnapshot {
    pub fn to_calibration(&self) -> ControllerCalibration {
        let mut cal = ControllerCalibration::default();
        cal.left_stick = resolve_stick(
            self.user_left.as_deref(),
            self.factory_left.as_deref(),
            true,
        )
        .unwrap_or(cal.left_stick);
        cal.right_stick = resolve_stick(
            self.user_right.as_deref(),
            self.factory_right.as_deref(),
            false,
        )
        .unwrap_or(cal.right_stick);
        if let Some(bias) = self.gyro_bias.as_deref().and_then(parse_spi_gyro_bias) {
            cal.imu.gyro_bias = bias;
        }
        cal
    }
}

fn resolve_stick(
    user: Option<&[u8]>,
    factory: Option<&[u8]>,
    is_left: bool,
) -> Option<procon2_protocol::StickCalibration> {
    user.and_then(|d| parse_spi_user_stick_cal(d, is_left))
        .or_else(|| factory.and_then(|d| parse_spi_stick_cal(d, is_left)))
}

pub struct UsbController {
    _usbfs: UsbfsInterface,
    _grab: Option<EvdevGrab>,
    hidraw: AsyncFd<File>,
    rumble_counter: u8,
    read_buf: [u8; 64],
}

impl UsbController {
    pub async fn open(
        device: &DiscoveredDevice,
        player: u8,
    ) -> Result<(Self, ControllerCalibration), TransportError> {
        let (usbfs, snapshot) = open_and_snapshot(device).await?;
        let cal = snapshot.to_calibration();
        let _ = usbfs.bulk_write(&set_player_leds(Transport::Usb, player), BULK_TIMEOUT_MS);
        let grab = device
            .evdev_path
            .clone()
            .or_else(|| find_evdev_for_usb(device.bus, device.addr))
            .and_then(|p| EvdevGrab::acquire(&p).ok());
        let hid_path = device
            .hidraw_path
            .clone()
            .or_else(|| find_hidraw_for_usb(device.bus, device.addr))
            .ok_or_else(|| TransportError::NotFound("hidraw node".into()))?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(hid_path)?;
        // SAFETY: File owns the hidraw descriptor for the lifetime of AsyncFd.
        let hidraw = unsafe { AsyncFd::register(file) }.map_err(|e| e.into_parts().1)?;
        Ok((
            Self {
                _usbfs: usbfs,
                _grab: grab,
                hidraw,
                rumble_counter: 0,
                read_buf: [0u8; 64],
            },
            cal,
        ))
    }

    pub async fn open_with_snapshot(
        device: &DiscoveredDevice,
    ) -> Result<(Self, UsbSpiSnapshot), TransportError> {
        let (usbfs, snapshot) = open_and_snapshot(device).await?;
        let hid_path = device
            .hidraw_path
            .clone()
            .or_else(|| find_hidraw_for_usb(device.bus, device.addr))
            .ok_or_else(|| TransportError::NotFound("hidraw node".into()))?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(hid_path)?;
        // SAFETY: File owns the hidraw descriptor for the lifetime of AsyncFd.
        let hidraw = unsafe { AsyncFd::register(file) }.map_err(|e| e.into_parts().1)?;
        Ok((
            Self {
                _usbfs: usbfs,
                _grab: None,
                hidraw,
                rumble_counter: 0,
                read_buf: [0u8; 64],
            },
            snapshot,
        ))
    }

    pub async fn next_raw_frame(&mut self) -> Result<Vec<u8>, TransportError> {
        loop {
            let mut guard = self.hidraw.readable().await?;
            match read_hidraw_frame(self.hidraw.as_raw_fd(), &mut self.read_buf) {
                Ok(0) => return Err(TransportError::Disconnected),
                Ok(n) => {
                    guard.retain_ready();
                    return Ok(self.read_buf[..n].to_vec());
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => guard.clear_ready(),
                Err(err) => return Err(map_io_error(err)),
            }
        }
    }

    pub async fn next_report(&mut self) -> Result<InputReport, TransportError> {
        loop {
            let frame = self.next_raw_frame().await?;
            if let Some(report) = parse_usb_report(&frame) {
                return Ok(report);
            }
        }
    }

    pub fn send_rumble(&mut self, pair: RumblePair) -> Result<(), TransportError> {
        let pkt = build_usb_rumble_report(pair, self.rumble_counter);
        self.rumble_counter = self.rumble_counter.wrapping_add(1) & 0x0f;
        write_hidraw_frame(self.hidraw.as_raw_fd(), &pkt).map_err(map_io_error)
    }

    pub fn stop_rumble(&mut self) -> Result<(), TransportError> {
        let pkt = build_usb_stop_report();
        write_hidraw_frame(self.hidraw.as_raw_fd(), &pkt).map_err(map_io_error)
    }
}

async fn open_and_snapshot(
    device: &DiscoveredDevice,
) -> Result<(UsbfsInterface, UsbSpiSnapshot), TransportError> {
    let (ep_out, ep_in) = find_bulk_endpoints(device.bus, device.addr, USB_VENDOR_IFACE)
        .ok_or_else(|| TransportError::NotFound("bulk endpoints on interface 1".into()))?;
    let usbfs =
        UsbfsInterface::open_and_claim(&device.usb_dev_path, USB_VENDOR_IFACE, ep_out, ep_in)?;
    run_usb_init(&usbfs).await;
    let snapshot = UsbSpiSnapshot {
        user_left: spi_read_usb(&usbfs, SPI_ADDR_USER_LEFT_STICK, 11),
        user_right: spi_read_usb(&usbfs, SPI_ADDR_USER_RIGHT_STICK, 11),
        factory_left: spi_read_usb(&usbfs, SPI_ADDR_LEFT_STICK, 9),
        factory_right: spi_read_usb(&usbfs, SPI_ADDR_RIGHT_STICK, 9),
        gyro_bias: spi_read_usb(&usbfs, SPI_ADDR_GYRO_BIAS, 12),
    };
    let enable = enable_features(Transport::Usb, FEATURE_MASK_FULL);
    let _ = usbfs.bulk_write(&enable, BULK_TIMEOUT_MS);
    Ok((usbfs, snapshot))
}

async fn run_usb_init(usbfs: &UsbfsInterface) {
    let mut drain = [0u8; 64];
    for pkt in usb_init_packets() {
        if let Err(err) = usbfs.bulk_write(&pkt, BULK_TIMEOUT_MS) {
            tracing::debug!("usb init write failed: {err}");
        }
        tokio::time::sleep(Duration::from_millis(12)).await;
        let _ = usbfs.bulk_read(&mut drain, 20);
    }
}

fn spi_read_usb(usbfs: &UsbfsInterface, addr: u32, size: u8) -> Option<Vec<u8>> {
    let cmd = spi_read_command(Transport::Usb, addr, size);
    usbfs.bulk_write(&cmd, BULK_TIMEOUT_MS).ok()?;
    let mut buf = [0u8; 64];
    for _ in 0..4 {
        let n = usbfs.bulk_read(&mut buf, 60).ok()?;
        if let Some(slice) = parse_spi_response(&buf[..n], usize::from(size)) {
            return Some(slice.to_vec());
        }
    }
    None
}

fn read_hidraw_frame(fd: libc::c_int, buf: &mut [u8]) -> io::Result<usize> {
    // SAFETY: fd is a valid non-blocking hidraw fd and buf is writable.
    let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(n as usize)
}

fn write_hidraw_frame(fd: libc::c_int, data: &[u8]) -> io::Result<()> {
    // SAFETY: fd is a valid hidraw fd and data is readable.
    let n = unsafe { libc::write(fd, data.as_ptr().cast(), data.len()) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn map_io_error(err: io::Error) -> TransportError {
    match err.raw_os_error() {
        Some(libc::ENODEV | libc::EIO | libc::ESHUTDOWN) => TransportError::Disconnected,
        _ => TransportError::Io(err),
    }
}
