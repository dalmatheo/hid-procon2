use serde::{Deserialize, Serialize};

pub const ACCEL_RES_PER_G: i32 = 4096;
pub const GYRO_RES_PER_DPS: i32 = 14247;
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
    pub fn apply(self, raw: ImuSample) -> ScaledImu {
        let accel = [
            i32::from(raw.accel[0].saturating_sub(self.accel_offset[0])),
            i32::from(raw.accel[1].saturating_sub(self.accel_offset[1])),
            i32::from(raw.accel[2].saturating_sub(self.accel_offset[2])),
        ];
        let gyro = [
            i32::from(raw.gyro[0].saturating_sub(self.gyro_bias[0])) * GYRO_PREC_SCALE,
            i32::from(raw.gyro[1].saturating_sub(self.gyro_bias[1])) * GYRO_PREC_SCALE,
            i32::from(raw.gyro[2].saturating_sub(self.gyro_bias[2])) * GYRO_PREC_SCALE,
        ];
        ScaledImu { accel, gyro }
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
