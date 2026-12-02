use serde::{Deserialize, Serialize};

pub const STICK_RAW_MAX: u16 = 4095;
pub const DEFAULT_DEADZONE: f32 = 0.04;
pub const NS2_USER_CAL_MAGIC: [u8; 2] = [0xb2, 0xa1];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RawStick {
    pub x: u16,
    pub y: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StickValues {
    pub x: f32,
    pub y: f32,
}

impl StickValues {
    pub fn to_i16_xy(self) -> (i16, i16) {
        (axis_to_i16(self.x), axis_to_i16(-self.y))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StickAxisCal {
    pub center: u16,
    pub min: u16,
    pub max: u16,
}

impl StickAxisCal {
    pub fn is_valid(self) -> bool {
        self.min < self.center
            && self.center < self.max
            && self.max <= STICK_RAW_MAX
            && (self.max - self.min) >= 400
    }

    pub fn normalize(self, raw: u16) -> f32 {
        let val = f32::from(raw);
        let center = f32::from(self.center);
        if val >= center {
            let span = f32::from(self.max.saturating_sub(self.center));
            if span <= 0.0 {
                return 0.0;
            }
            ((val - center) / span).clamp(0.0, 1.0)
        } else {
            let span = f32::from(self.center.saturating_sub(self.min));
            if span <= 0.0 {
                return 0.0;
            }
            ((val - center) / span).clamp(-1.0, 0.0)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StickCalibration {
    pub x: StickAxisCal,
    pub y: StickAxisCal,
    pub deadzone: f32,
}

impl StickCalibration {
    pub fn default_left() -> Self {
        Self {
            x: StickAxisCal {
                center: 2048,
                min: 350,
                max: 3750,
            },
            y: StickAxisCal {
                center: 2048,
                min: 350,
                max: 3750,
            },
            deadzone: DEFAULT_DEADZONE,
        }
    }

    pub fn default_right() -> Self {
        Self::default_left()
    }

    pub fn is_valid(self) -> bool {
        self.x.is_valid() && self.y.is_valid()
    }

    pub fn normalize(self, raw: RawStick) -> StickValues {
        let nx = self.x.normalize(raw.x);
        let ny = self.y.normalize(raw.y);
        apply_radial_deadzone(nx, ny, self.deadzone.clamp(0.0, 0.5))
    }
}

pub fn unpack_stick(bytes: [u8; 3]) -> RawStick {
    let x = u16::from(bytes[0]) | (u16::from(bytes[1] & 0x0f) << 8);
    let y = (u16::from(bytes[1]) >> 4) | (u16::from(bytes[2]) << 4);
    RawStick { x, y }
}

pub fn parse_spi_user_stick_cal(data: &[u8], is_left: bool) -> Option<StickCalibration> {
    if data.len() < 11 || data[0..2] != NS2_USER_CAL_MAGIC {
        return None;
    }
    parse_spi_stick_cal(&data[2..11], is_left)
}

pub fn parse_spi_stick_cal(data: &[u8], is_left: bool) -> Option<StickCalibration> {
    if data.len() < 9 {
        return None;
    }
    let a = unpack_stick([data[0], data[1], data[2]]);
    let b = unpack_stick([data[3], data[4], data[5]]);
    let c = unpack_stick([data[6], data[7], data[8]]);
    let sw2 = build_stick_cal(a, b, c);
    let sw1_left = build_stick_cal(b, a, c);
    match (sw2.is_valid(), is_left && sw1_left.is_valid()) {
        (true, true) => {
            if center_dist(sw1_left) < center_dist(sw2) {
                Some(sw1_left)
            } else {
                Some(sw2)
            }
        }
        (true, false) => Some(sw2),
        (false, true) => Some(sw1_left),
        (false, false) => {
            let direct = build_direct_cal(a, b, c);
            direct.is_valid().then_some(direct)
        }
    }
}

fn center_dist(cal: StickCalibration) -> u32 {
    let dx = cal.x.center.abs_diff(2048);
    let dy = cal.y.center.abs_diff(2048);
    u32::from(dx) + u32::from(dy)
}

fn build_stick_cal(center: RawStick, max_delta: RawStick, min_delta: RawStick) -> StickCalibration {
    StickCalibration {
        x: StickAxisCal {
            center: center.x,
            min: center.x.saturating_sub(min_delta.x),
            max: center.x.saturating_add(max_delta.x),
        },
        y: StickAxisCal {
            center: center.y,
            min: center.y.saturating_sub(min_delta.y),
            max: center.y.saturating_add(max_delta.y),
        },
        deadzone: DEFAULT_DEADZONE,
    }
}

fn build_direct_cal(center: RawStick, max_abs: RawStick, min_abs: RawStick) -> StickCalibration {
    StickCalibration {
        x: StickAxisCal {
            center: center.x,
            min: min_abs.x,
            max: max_abs.x,
        },
        y: StickAxisCal {
            center: center.y,
            min: min_abs.y,
            max: max_abs.y,
        },
        deadzone: DEFAULT_DEADZONE,
    }
}

fn apply_radial_deadzone(x: f32, y: f32, deadzone: f32) -> StickValues {
    let mag = (x * x + y * y).sqrt();
    if mag <= deadzone || mag == 0.0 {
        return StickValues::default();
    }
    let scaled = ((mag - deadzone) / (1.0 - deadzone)).clamp(0.0, 1.0);
    let factor = scaled / mag;
    StickValues {
        x: (x * factor).clamp(-1.0, 1.0),
        y: (y * factor).clamp(-1.0, 1.0),
    }
}

fn axis_to_i16(value: f32) -> i16 {
    let clamped = value.clamp(-1.0, 1.0);
    if clamped >= 0.0 {
        (clamped * f32::from(i16::MAX)).round() as i16
    } else {
        (clamped * 32768.0).round().clamp(f32::from(i16::MIN), 0.0) as i16
    }
}
