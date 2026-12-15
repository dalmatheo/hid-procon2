use crate::buttons::Buttons;
use crate::imu::{parse_imu_block, ImuSample};
use crate::stick::{unpack_stick, RawStick};

pub const REPORT_ID_EXTENDED: u8 = 0x05;
pub const REPORT_ID_STANDARD: u8 = 0x09;
pub const REPORT_ID_BLE_PROCON2: u8 = 0x0e;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InputReport {
    pub report_id: u8,
    pub counter: u8,
    pub status: u8,
    pub buttons: Buttons,
    pub left_stick: RawStick,
    pub right_stick: RawStick,
    pub imu: Option<ImuSample>,
    pub imu_timestamp_us: Option<u32>,
    pub battery_mv: Option<u16>,
}

impl InputReport {
    pub fn battery_percent(self) -> Option<u8> {
        let mv = self.battery_mv?;
        if mv == 0 {
            return None;
        }
        let clamped = mv.clamp(3300, 4200);
        Some(((u32::from(clamped - 3300) * 100) / 900) as u8)
    }
}

pub fn parse_usb_report(data: &[u8]) -> Option<InputReport> {
    if data.len() < 12 {
        return None;
    }
    let report_id = data[0];
    if report_id != REPORT_ID_STANDARD && report_id != REPORT_ID_EXTENDED {
        return None;
    }
    Some(parse_with_id(report_id, data))
}

pub fn parse_ble_report(data: &[u8]) -> Option<InputReport> {
    if data.len() < 11 {
        return None;
    }
    if data.len() == 63 {
        return Some(parse_shifted_ble(data));
    }
    if data.len() >= 12
        && matches!(
            data[0],
            REPORT_ID_STANDARD | REPORT_ID_EXTENDED | REPORT_ID_BLE_PROCON2
        )
    {
        return Some(parse_with_id(data[0], data));
    }
    None
}

fn parse_with_id(report_id: u8, data: &[u8]) -> InputReport {
    let buttons = Buttons::from_bytes(data[3], data[4], data[5]);
    let left_stick = unpack_stick([data[6], data[7], data[8]]);
    let right_stick = unpack_stick([data[9], data[10], data[11]]);
    let imu = extract_imu(report_id, data);
    let imu_timestamp_us = extract_timestamp_us(data, 43);
    let battery_mv = extract_battery(data, 32);
    InputReport {
        report_id,
        counter: data[1],
        status: data[2],
        buttons,
        left_stick,
        right_stick,
        imu,
        imu_timestamp_us,
        battery_mv,
    }
}

fn parse_shifted_ble(data: &[u8]) -> InputReport {
    let buttons = Buttons::from_bytes(data[2], data[3], data[4]);
    let left_stick = unpack_stick([data[5], data[6], data[7]]);
    let right_stick = unpack_stick([data[8], data[9], data[10]]);
    let imu = data
        .get(48..60)
        .and_then(parse_imu_block)
        .filter(|sample| !sample.is_zero())
        .or_else(|| {
            data.get(0x15..0x21)
                .and_then(parse_imu_block)
                .filter(|sample| !sample.is_zero())
        });
    let imu_timestamp_us = extract_timestamp_us(data, 42);
    let battery_mv = extract_battery(data, 31);
    InputReport {
        report_id: REPORT_ID_STANDARD,
        counter: data[0],
        status: data[1],
        buttons,
        left_stick,
        right_stick,
        imu,
        imu_timestamp_us,
        battery_mv,
    }
}

fn extract_imu(report_id: u8, data: &[u8]) -> Option<ImuSample> {
    let primary = data
        .get(0x31..0x3d)
        .and_then(parse_imu_block)
        .filter(|sample| !sample.is_zero());
    if primary.is_some() || report_id == REPORT_ID_EXTENDED {
        return primary;
    }
    data.get(0x16..0x22)
        .and_then(parse_imu_block)
        .filter(|sample| !sample.is_zero())
}

fn extract_timestamp_us(data: &[u8], offset: usize) -> Option<u32> {
    let slice = data.get(offset..offset + 4)?;
    let ts = u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]);
    (ts != 0).then_some(ts)
}

fn extract_battery(data: &[u8], offset: usize) -> Option<u16> {
    let slice = data.get(offset..offset + 2)?;
    let mv = u16::from_le_bytes([slice[0], slice[1]]);
    (2500..=5000).contains(&mv).then_some(mv)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BatterySmoother {
    samples: [u16; 16],
    len: usize,
    idx: usize,
}

impl BatterySmoother {
    pub fn push(&mut self, mv: u16) -> u8 {
        if mv > 0 {
            self.samples[self.idx] = mv;
            self.idx = (self.idx + 1) % self.samples.len();
            if self.len < self.samples.len() {
                self.len += 1;
            }
        }
        self.percent().unwrap_or(0)
    }

    pub fn percent(&self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let sum: u32 = self.samples[..self.len].iter().map(|v| u32::from(*v)).sum();
        let avg = (sum / self.len as u32) as u16;
        let clamped = avg.clamp(3300, 4200);
        Some(((u32::from(clamped - 3300) * 100) / 900) as u8)
    }
}
