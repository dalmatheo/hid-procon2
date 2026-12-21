pub mod ble;
pub mod ble_att;
pub mod ble_dbus;
pub mod ble_gatt;
pub mod ble_hci;
pub mod ble_l2cap;
pub mod ble_l2cap_cal;
pub mod ble_notify;
pub mod ble_setup;
pub mod ble_spi;
pub mod hotplug;
pub mod sysfs;
pub mod usb;
pub mod usbfs;

pub use ble::{BleController, BleScanner};
pub use ble_dbus::{BleCandidate, GattCharInfo};
pub use hotplug::{HotplugEvent, UsbHotplug};
pub use usb::{UsbController, UsbSpiSnapshot};

use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum TransportError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("device not found: {0}")]
    NotFound(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("dbus error: {0}")]
    Dbus(#[from] zbus::Error),
    #[error("operation timed out: {0}")]
    Timeout(&'static str),
    #[error("device disconnected")]
    Disconnected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportKind {
    Usb,
    Ble,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredDevice {
    pub id: String,
    pub kind: TransportKind,
    pub bus: u8,
    pub addr: u8,
    pub vendor: u16,
    pub product: u16,
    pub serial: Option<String>,
    pub usb_dev_path: PathBuf,
    pub hidraw_path: Option<PathBuf>,
    pub evdev_path: Option<PathBuf>,
}

impl DiscoveredDevice {
    pub fn phys_path(&self) -> String {
        match self.kind {
            TransportKind::Usb => format!("usb-{}-{}", self.bus, self.addr),
            TransportKind::Ble => format!("ble-{}", self.id),
        }
    }

    pub fn cal_key(&self) -> String {
        let base = self.serial.as_deref().unwrap_or(&self.id);
        format!("{:04x}:{:04x}:{base}", self.vendor, self.product)
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_extra;
