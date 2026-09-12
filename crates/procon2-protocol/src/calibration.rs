use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::imu::{ImuCalibration, ImuSample};
use crate::remap::RemapProfile;
use crate::stick::{RawStick, StickAxisCal, StickCalibration, STICK_RAW_MAX};

#[derive(Debug, Error)]
pub enum CalibrationError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse calibration toml: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("failed to serialize calibration toml: {0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControllerCalibration {
    pub left_stick: StickCalibration,
    pub right_stick: StickCalibration,
    pub imu: ImuCalibration,
    #[serde(default)]
    pub remap: RemapProfile,
}

impl Default for ControllerCalibration {
    fn default() -> Self {
        Self {
            left_stick: StickCalibration::default_left(),
            right_stick: StickCalibration::default_right(),
            imu: ImuCalibration::default(),
            remap: RemapProfile::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CalibrationStore {
    #[serde(default)]
    pub controllers: BTreeMap<String, ControllerCalibration>,
}

impl CalibrationStore {
    pub fn get(&self, id: &str) -> Option<&ControllerCalibration> {
        self.controllers.get(id)
    }

    pub fn set(&mut self, id: String, cal: ControllerCalibration) {
        self.controllers.insert(id, cal);
    }
}

pub fn default_config_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("hid-procon2").join("calibration.toml")
}

pub fn load_calibration_store(path: &Path) -> Result<CalibrationStore, CalibrationError> {
    if !path.exists() {
        return Ok(CalibrationStore::default());
    }
    let text = fs::read_to_string(path)?;
    Ok(toml::from_str(&text)?)
}

pub fn save_calibration_store(
    path: &Path,
    store: &CalibrationStore,
) -> Result<(), CalibrationError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = toml::to_string_pretty(store)?;
    fs::write(path, text)?;
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct CenterAccumulator {
    count: u64,
    lx: u64,
    ly: u64,
    rx: u64,
    ry: u64,
}

impl CenterAccumulator {
    pub fn push(&mut self, left: RawStick, right: RawStick) {
        self.count += 1;
        self.lx += u64::from(left.x);
        self.ly += u64::from(left.y);
        self.rx += u64::from(right.x);
        self.ry += u64::from(right.y);
    }

    pub fn finish(&self) -> Option<(RawStick, RawStick)> {
        if self.count == 0 {
            return None;
        }
        let left = RawStick {
            x: (self.lx / self.count) as u16,
            y: (self.ly / self.count) as u16,
        };
        let right = RawStick {
            x: (self.rx / self.count) as u16,
            y: (self.ry / self.count) as u16,
        };
        Some((left, right))
    }
}

#[derive(Debug, Clone)]
pub struct RangeAccumulator {
    count: u64,
    lx: (u16, u16),
    ly: (u16, u16),
    rx: (u16, u16),
    ry: (u16, u16),
}

impl Default for RangeAccumulator {
    fn default() -> Self {
        Self {
            count: 0,
            lx: (STICK_RAW_MAX, 0),
            ly: (STICK_RAW_MAX, 0),
            rx: (STICK_RAW_MAX, 0),
            ry: (STICK_RAW_MAX, 0),
        }
    }
}

impl RangeAccumulator {
    pub fn push(&mut self, left: RawStick, right: RawStick) {
        self.count += 1;
        update_bounds(&mut self.lx, left.x);
        update_bounds(&mut self.ly, left.y);
        update_bounds(&mut self.rx, right.x);
        update_bounds(&mut self.ry, right.y);
    }

    pub fn finish(
        &self,
        left_center: RawStick,
        right_center: RawStick,
        deadzone: f32,
    ) -> Option<(StickCalibration, StickCalibration)> {
        if self.count == 0 {
            return None;
        }
        let margin = 20;
        let left = StickCalibration {
            x: axis_from_bounds(left_center.x, self.lx, margin),
            y: axis_from_bounds(left_center.y, self.ly, margin),
            deadzone,
        };
        let right = StickCalibration {
            x: axis_from_bounds(right_center.x, self.rx, margin),
            y: axis_from_bounds(right_center.y, self.ry, margin),
            deadzone,
        };
        Some((left, right))
    }
}

#[derive(Debug, Clone, Default)]
pub struct GyroBiasAccumulator {
    count: u64,
    sum: [i64; 3],
}

impl GyroBiasAccumulator {
    pub fn push(&mut self, sample: ImuSample) {
        self.count += 1;
        self.sum[0] += i64::from(sample.gyro[0]);
        self.sum[1] += i64::from(sample.gyro[1]);
        self.sum[2] += i64::from(sample.gyro[2]);
    }

    pub fn finish(&self) -> Option<[i16; 3]> {
        if self.count == 0 {
            return None;
        }
        let c = self.count as i64;
        Some([
            (self.sum[0] / c) as i16,
            (self.sum[1] / c) as i16,
            (self.sum[2] / c) as i16,
        ])
    }
}

fn update_bounds(bounds: &mut (u16, u16), value: u16) {
    bounds.0 = bounds.0.min(value);
    bounds.1 = bounds.1.max(value);
}

fn axis_from_bounds(center: u16, bounds: (u16, u16), margin: u16) -> StickAxisCal {
    StickAxisCal {
        center,
        min: bounds
            .0
            .saturating_add(margin)
            .min(center.saturating_sub(1)),
        max: bounds
            .1
            .saturating_sub(margin)
            .max(center.saturating_add(1))
            .min(STICK_RAW_MAX),
    }
}
