const LOW_FREQ_MIN_HZ: f32 = 40.0;
const LOW_FREQ_MAX_HZ: f32 = 320.0;
const HIGH_FREQ_MIN_HZ: f32 = 160.0;
const HIGH_FREQ_MAX_HZ: f32 = 1280.0;
const MAX_AMPLITUDE: u16 = 0x03ff;
const MAX_FREQ_BITS: u16 = 0x01ff;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RumbleBand {
    pub frequency_hz: f32,
    pub amplitude: f32,
}

impl RumbleBand {
    pub const fn neutral() -> Self {
        Self {
            frequency_hz: 160.0,
            amplitude: 0.0,
        }
    }

    fn encode_low(self) -> u64 {
        encode_band_bits(self, LOW_FREQ_MIN_HZ, LOW_FREQ_MAX_HZ)
    }

    fn encode_high(self) -> u64 {
        encode_band_bits(self, HIGH_FREQ_MIN_HZ, HIGH_FREQ_MAX_HZ)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RumbleFrame {
    pub low: RumbleBand,
    pub high: RumbleBand,
}

impl RumbleFrame {
    pub const fn neutral() -> Self {
        Self {
            low: RumbleBand::neutral(),
            high: RumbleBand::neutral(),
        }
    }

    pub fn from_ff_magnitudes(strong: u16, weak: u16) -> Self {
        let low_amp = f32::from(strong) / f32::from(u16::MAX);
        let high_amp = f32::from(weak) / f32::from(u16::MAX);
        Self {
            low: RumbleBand {
                frequency_hz: 160.0,
                amplitude: low_amp,
            },
            high: RumbleBand {
                frequency_hz: 320.0,
                amplitude: high_amp,
            },
        }
    }

    pub fn is_zero(self) -> bool {
        self.low.amplitude <= 0.001 && self.high.amplitude <= 0.001
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RumblePair {
    pub left: RumbleFrame,
    pub right: RumbleFrame,
}

impl RumblePair {
    pub const fn neutral() -> Self {
        Self {
            left: RumbleFrame::neutral(),
            right: RumbleFrame::neutral(),
        }
    }

    pub fn from_ff(strong: u16, weak: u16) -> Self {
        let frame = RumbleFrame::from_ff_magnitudes(strong, weak);
        Self {
            left: frame,
            right: frame,
        }
    }

    pub fn is_zero(self) -> bool {
        self.left.is_zero() && self.right.is_zero()
    }
}

pub fn encode_frame_40bit(frame: RumbleFrame) -> [u8; 5] {
    if frame.is_zero() {
        return [0u8; 5];
    }
    let packed = frame.low.encode_low() | (frame.high.encode_high() << 20);
    let bytes = packed.to_le_bytes();
    [bytes[0], bytes[1], bytes[2], bytes[3], bytes[4]]
}

pub fn build_usb_rumble_report(pair: RumblePair, counter: u8) -> [u8; 64] {
    let mut buf = [0u8; 64];
    let header = 0x50 | (counter & 0x0f);
    buf[0] = 0x02;
    write_actuator_block(&mut buf[1..17], header, encode_frame_40bit(pair.left));
    write_actuator_block(&mut buf[17..33], header, encode_frame_40bit(pair.right));
    buf
}

pub fn build_ble_rumble_report(pair: RumblePair, counter: u8) -> [u8; 33] {
    let mut buf = [0u8; 33];
    let header = 0x50 | (counter & 0x0f);
    buf[0] = 0x02;
    write_actuator_block(&mut buf[1..17], header, encode_frame_40bit(pair.left));
    write_actuator_block(&mut buf[17..33], header, encode_frame_40bit(pair.right));
    buf
}

pub fn build_usb_stop_report() -> [u8; 64] {
    let mut buf = [0u8; 64];
    buf[0] = 0x02;
    buf[1] = 0x50;
    buf[17] = 0x50;
    buf
}

pub fn build_ble_stop_report() -> [u8; 33] {
    let mut buf = [0u8; 33];
    buf[0] = 0x02;
    buf[1] = 0x50;
    buf[17] = 0x50;
    buf
}

fn write_actuator_block(dst: &mut [u8], header: u8, frame: [u8; 5]) {
    dst[0] = header;
    dst[1..6].copy_from_slice(&frame);
    dst[6..11].copy_from_slice(&frame);
    dst[11..16].copy_from_slice(&frame);
}

fn encode_band_bits(band: RumbleBand, min_hz: f32, max_hz: f32) -> u64 {
    let amp = band.amplitude.clamp(0.0, 1.0);
    if amp <= 0.001 {
        return 0;
    }
    let ratio = (band.frequency_hz.clamp(min_hz, max_hz) / min_hz).log2();
    let span = (max_hz / min_hz).log2();
    let freq_bits = ((ratio / span) * f32::from(MAX_FREQ_BITS)).round() as u16;
    let amp_bits = (amp * f32::from(MAX_AMPLITUDE)).round() as u16;
    u64::from(freq_bits & MAX_FREQ_BITS) | (1u64 << 9) | (u64::from(amp_bits & MAX_AMPLITUDE) << 10)
}
