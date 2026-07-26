use std::fs;
use std::path::{Path, PathBuf};

use procon2_protocol::{NINTENDO_VID, PROCON2_ALT_PID, PROCON2_PID};

use crate::{DiscoveredDevice, TransportKind};

pub fn scan_usb_devices() -> Vec<DiscoveredDevice> {
    let Ok(entries) = fs::read_dir("/sys/bus/usb/devices") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        if let Some(dev) = inspect_usb_dir(&entry.path()) {
            found.push(dev);
        }
    }
    found
}

fn inspect_usb_dir(dir: &Path) -> Option<DiscoveredDevice> {
    let vendor = read_hex_u16(&dir.join("idVendor"))?;
    let product = read_hex_u16(&dir.join("idProduct"))?;
    if vendor != NINTENDO_VID || (product != PROCON2_PID && product != PROCON2_ALT_PID) {
        return None;
    }
    let bus = read_dec_u8(&dir.join("busnum"))?;
    let addr = read_dec_u8(&dir.join("devnum"))?;
    let serial = read_trimmed(&dir.join("serial")).filter(|s| !s.is_empty());
    let usb_dev_path = format_usb_dev_path(bus, addr);
    Some(DiscoveredDevice {
        id: format!("usb-{bus:03}-{addr:03}"),
        kind: TransportKind::Usb,
        bus,
        addr,
        vendor,
        product,
        serial,
        usb_dev_path,
        hidraw_path: find_hidraw_for_usb(bus, addr),
        evdev_path: find_evdev_for_usb(bus, addr),
    })
}

pub fn format_usb_dev_path(bus: u8, addr: u8) -> PathBuf {
    PathBuf::from(format!("/dev/bus/usb/{bus:03}/{addr:03}"))
}

pub fn find_hidraw_for_usb(bus: u8, addr: u8) -> Option<PathBuf> {
    find_matching_class_node("/sys/class/hidraw", "hidraw", "/dev", bus, addr)
}

pub fn find_evdev_for_usb(bus: u8, addr: u8) -> Option<PathBuf> {
    find_matching_class_node("/sys/class/input", "event", "/dev/input", bus, addr)
}

pub fn find_bulk_endpoints(bus: u8, addr: u8, iface_num: u8) -> Option<(u8, u8)> {
    let entries = fs::read_dir("/sys/bus/usb/devices").ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        if read_dec_u8(&dir.join("busnum")) != Some(bus)
            || read_dec_u8(&dir.join("devnum")) != Some(addr)
        {
            continue;
        }
        return scan_iface_endpoints(&dir, iface_num);
    }
    None
}

fn scan_iface_endpoints(dev_dir: &Path, target_iface: u8) -> Option<(u8, u8)> {
    let entries = fs::read_dir(dev_dir).ok()?;
    for entry in entries.flatten() {
        let iface_dir = entry.path();
        if read_hex_u8(&iface_dir.join("bInterfaceNumber")) != Some(target_iface) {
            continue;
        }
        return parse_endpoint_pair(&iface_dir);
    }
    None
}

fn parse_endpoint_pair(iface_dir: &Path) -> Option<(u8, u8)> {
    let mut ep_in = None;
    let mut ep_out = None;
    for entry in fs::read_dir(iface_dir).ok()?.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with("ep_") {
            continue;
        }
        let path = entry.path();
        let addr = read_hex_u8(&path.join("bEndpointAddress"))?;
        let ep_type = read_trimmed(&path.join("type")).unwrap_or_default();
        if addr & 0x80 != 0 && (ep_type == "Bulk" || ep_type == "Interrupt") {
            ep_in = Some(addr);
        } else if addr & 0x80 == 0 && ep_type == "Bulk" {
            ep_out = Some(addr);
        }
    }
    Some((ep_out?, ep_in?))
}

fn find_matching_class_node(
    class_dir: &str,
    prefix: &str,
    dev_root: &str,
    bus: u8,
    addr: u8,
) -> Option<PathBuf> {
    for entry in fs::read_dir(class_dir).ok()?.flatten() {
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if !text.starts_with(prefix) {
            continue;
        }
        let dev_link = entry.path().join("device");
        if matches_usb_bus_addr(&dev_link, bus, addr) {
            return Some(PathBuf::from(dev_root).join(name));
        }
    }
    None
}

fn matches_usb_bus_addr(start: &Path, target_bus: u8, target_addr: u8) -> bool {
    let Ok(mut dir) = fs::canonicalize(start) else {
        return false;
    };
    for _ in 0..8 {
        if let (Some(bus), Some(addr)) = (
            read_dec_u8(&dir.join("busnum")),
            read_dec_u8(&dir.join("devnum")),
        ) {
            return bus == target_bus && addr == target_addr;
        }
        if !dir.pop() {
            break;
        }
    }
    false
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn read_hex_u16(path: &Path) -> Option<u16> {
    u16::from_str_radix(&read_trimmed(path)?, 16).ok()
}

fn read_hex_u8(path: &Path) -> Option<u8> {
    u8::from_str_radix(&read_trimmed(path)?, 16).ok()
}

fn read_dec_u8(path: &Path) -> Option<u8> {
    read_trimmed(path)?.parse::<u8>().ok()
}
