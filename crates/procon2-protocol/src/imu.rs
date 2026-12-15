use serde::{Deserialize, Serialize};

pub const ACCEL_RES_PER_G: i32 = 4096;
pub const GYRO_RES_PER_DPS: i32 = 16434;
pub const GYRO_PREC_SCALE: i32 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImuSample {
    pub accel: [i16; 3],
    pub gyro: [i16; 3],
}

impl ImuSample {
    pub fn is_zero(self) -> bool {
        self.accel == [0; 3] && self.gyro == [0; 3]
    }

    pub fn to_scaled(self) -> ScaledImu {
        ScaledImu {
            accel: [
                i32::from(self.accel[0]),
                i32::from(self.accel[1]),
                i32::from(self.accel[2]),
            ],
            gyro: [
                i32::from(self.gyro[0]) * GYRO_PREC_SCALE,
                i32::from(self.gyro[1]) * GYRO_PREC_SCALE,
                i32::from(self.gyro[2]) * GYRO_PREC_SCALE,
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ImuCalibration {
    pub accel_offset: [i16; 3],
    pub gyro_bias: [i16; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScaledImu {
    pub accel: [i32; 3],
    pub gyro: [i32; 3],
}

impl ImuCalibration {
    pub fn remove_bias(self, raw: ImuSample) -> ImuSample {
        ImuSample {
            accel: [
                raw.accel[0].saturating_sub(self.accel_offset[0]),
                raw.accel[1].saturating_sub(self.accel_offset[1]),
                raw.accel[2].saturating_sub(self.accel_offset[2]),
            ],
            gyro: [
                raw.gyro[0].saturating_sub(self.gyro_bias[0]),
                raw.gyro[1].saturating_sub(self.gyro_bias[1]),
                raw.gyro[2].saturating_sub(self.gyro_bias[2]),
            ],
        }
    }

    pub fn apply(self, raw: ImuSample) -> ScaledImu {
        self.remove_bias(raw).to_scaled()
    }
}

pub fn parse_imu_block(data: &[u8]) -> Option<ImuSample> {
    if data.len() < 12 {
        return None;
    }
    Some(ImuSample {
        accel: [read_i16(data, 0), read_i16(data, 2), read_i16(data, 4)],
        gyro: [read_i16(data, 6), read_i16(data, 8), read_i16(data, 10)],
    })
}

pub fn parse_spi_gyro_bias(data: &[u8]) -> Option<[i16; 3]> {
    if data.iter().all(|b| *b == 0xff) {
        return None;
    }
    if data.len() >= 12 {
        let vals = [read_f32(data, 0), read_f32(data, 4), read_f32(data, 8)];
        let sane = vals.iter().all(|v| v.is_finite() && v.abs() < 2000.0);
        if sane && vals.iter().any(|v| v.abs() > 0.0001) {
            return Some([
                vals[0].round() as i16,
                vals[1].round() as i16,
                vals[2].round() as i16,
            ]);
        }
    }
    if data.len() >= 6 {
        let bias = [read_i16(data, 0), read_i16(data, 2), read_i16(data, 4)];
        if bias.iter().all(|v| v.unsigned_abs() < 2000) && bias != [0; 3] {
            return Some(bias);
        }
    }
    None
}

fn read_i16(data: &[u8], offset: usize) -> i16 {
    i16::from_le_bytes([data[offset], data[offset + 1]])
}

fn read_f32(data: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

pub const FRAME_PERIOD_US: i32 = 4000;
const STATIONARY_GYRO_DELTA: i32 = 18;
const STATIONARY_WINDOW: u32 = 64;
const DRIFT_ALPHA: f32 = 0.015;

#[derive(Debug, Clone, Copy, Default)]
pub struct FrameTimestamp {
    last_counter: Option<u8>,
    timestamp_us: i32,
}

impl FrameTimestamp {
    pub fn next(&mut self, counter: u8) -> i32 {
        let delta = match self.last_counter {
            None => 1,
            Some(prev) => {
                let d = counter.wrapping_sub(prev);
                if d == 0 || d > 10 {
                    1
                } else {
                    i32::from(d)
                }
            }
        };
        self.last_counter = Some(counter);
        self.timestamp_us = self.timestamp_us.wrapping_add(delta * FRAME_PERIOD_US);
        self.timestamp_us
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct GyroDriftTracker {
    bias: [f32; 3],
    prev_gyro: Option<[i16; 3]>,
    still_count: u32,
}

impl GyroDriftTracker {
    pub fn bias(self) -> [i16; 3] {
        [
            self.bias[0].round() as i16,
            self.bias[1].round() as i16,
            self.bias[2].round() as i16,
        ]
    }

    pub fn update_and_adjust(&mut self, raw: ImuSample) -> ImuSample {
        if self.is_stationary(raw) {
            self.still_count = self.still_count.saturating_add(1);
            if self.still_count >= STATIONARY_WINDOW {
                for i in 0..3 {
                    let g = f32::from(raw.gyro[i]);
                    self.bias[i] += DRIFT_ALPHA * (g - self.bias[i]);
                }
            }
        } else {
            self.still_count = 0;
        }
        self.prev_gyro = Some(raw.gyro);
        let b = self.bias();
        ImuSample {
            accel: raw.accel,
            gyro: [
                raw.gyro[0].saturating_sub(b[0]),
                raw.gyro[1].saturating_sub(b[1]),
                raw.gyro[2].saturating_sub(b[2]),
            ],
        }
    }

    fn is_stationary(&self, raw: ImuSample) -> bool {
        let Some(prev) = self.prev_gyro else {
            return false;
        };
        let gyro_still = (0..3)
            .all(|i| (i32::from(raw.gyro[i]) - i32::from(prev[i])).abs() <= STATIONARY_GYRO_DELTA);
        let ax = f32::from(raw.accel[0]);
        let ay = f32::from(raw.accel[1]);
        let az = f32::from(raw.accel[2]);
        let mag_sq = ax * ax + ay * ay + az * az;
        let g = ACCEL_RES_PER_G as f32;
        let accel_ok =
            mag_sq == 0.0 || (mag_sq > (0.65 * g) * (0.65 * g) && mag_sq < (1.4 * g) * (1.4 * g));
        gyro_still && accel_ok
    }
}
