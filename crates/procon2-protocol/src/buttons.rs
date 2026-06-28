use bitflags::bitflags;

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct Buttons: u32 {
        const B = 1 << 0;
        const A = 1 << 1;
        const Y = 1 << 2;
        const X = 1 << 3;
        const R = 1 << 4;
        const ZR = 1 << 5;
        const PLUS = 1 << 6;
        const R_STICK = 1 << 7;

        const DPAD_DOWN = 1 << 8;
        const DPAD_RIGHT = 1 << 9;
        const DPAD_LEFT = 1 << 10;
        const DPAD_UP = 1 << 11;
        const L = 1 << 12;
        const ZL = 1 << 13;
        const MINUS = 1 << 14;
        const L_STICK = 1 << 15;

        const HOME = 1 << 16;
        const CAPTURE = 1 << 17;
        const GR = 1 << 18;
        const GL = 1 << 19;
        const CHAT = 1 << 20;
    }
}

impl Buttons {
    pub fn from_bytes(b3: u8, b4: u8, b5: u8) -> Self {
        let raw = u32::from(b3) | (u32::from(b4) << 8) | (u32::from(b5 & 0x1f) << 16);
        Self::from_bits_truncate(raw)
    }

    pub fn dpad_hat(self) -> (i32, i32) {
        let x =
            i32::from(self.contains(Self::DPAD_RIGHT)) - i32::from(self.contains(Self::DPAD_LEFT));
        let y = i32::from(self.contains(Self::DPAD_DOWN)) - i32::from(self.contains(Self::DPAD_UP));
        (x, y)
    }

    pub fn names(self) -> Vec<&'static str> {
        let table = [
            (Self::A, "A"),
            (Self::B, "B"),
            (Self::X, "X"),
            (Self::Y, "Y"),
            (Self::L, "L"),
            (Self::R, "R"),
            (Self::ZL, "ZL"),
            (Self::ZR, "ZR"),
            (Self::DPAD_UP, "UP"),
            (Self::DPAD_DOWN, "DOWN"),
            (Self::DPAD_LEFT, "LEFT"),
            (Self::DPAD_RIGHT, "RIGHT"),
            (Self::MINUS, "-"),
            (Self::PLUS, "+"),
            (Self::HOME, "HOME"),
            (Self::CAPTURE, "CAPTURE"),
            (Self::CHAT, "CHAT"),
            (Self::L_STICK, "L3"),
            (Self::R_STICK, "R3"),
            (Self::GL, "GL"),
            (Self::GR, "GR"),
        ];
        table
            .into_iter()
            .filter_map(|(flag, name)| self.contains(flag).then_some(name))
            .collect()
    }
}
