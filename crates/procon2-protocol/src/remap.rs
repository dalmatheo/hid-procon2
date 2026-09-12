use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::buttons::Buttons;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonName {
    A,
    B,
    X,
    Y,
    L,
    R,
    Zl,
    Zr,
    Minus,
    Plus,
    Home,
    Capture,
    LStick,
    RStick,
    Gl,
    Gr,
    Chat,
}

impl ButtonName {
    pub fn to_flag(self) -> Buttons {
        match self {
            Self::A => Buttons::A,
            Self::B => Buttons::B,
            Self::X => Buttons::X,
            Self::Y => Buttons::Y,
            Self::L => Buttons::L,
            Self::R => Buttons::R,
            Self::Zl => Buttons::ZL,
            Self::Zr => Buttons::ZR,
            Self::Minus => Buttons::MINUS,
            Self::Plus => Buttons::PLUS,
            Self::Home => Buttons::HOME,
            Self::Capture => Buttons::CAPTURE,
            Self::LStick => Buttons::L_STICK,
            Self::RStick => Buttons::R_STICK,
            Self::Gl => Buttons::GL,
            Self::Gr => Buttons::GR,
            Self::Chat => Buttons::CHAT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RemapAction {
    Button { target: ButtonName },
    GyroEnable,
    GyroSuppress,
    GyroToggle,
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RemapProfile {
    #[serde(default)]
    pub bindings: BTreeMap<ButtonName, RemapAction>,
}

#[derive(Debug, Clone, Default)]
pub struct RemapState {
    gyro_toggled: bool,
    prev_toggle_pressed: bool,
}

impl RemapState {
    pub fn apply(&mut self, raw: Buttons, profile: &RemapProfile) -> (Buttons, bool) {
        if profile.bindings.is_empty() {
            return (raw, true);
        }
        let mut out = raw;
        let mut has_enable = false;
        let mut enable_held = false;
        let mut suppress_held = false;
        let mut toggle_held = false;
        for (src, action) in &profile.bindings {
            let flag = src.to_flag();
            let pressed = raw.contains(flag);
            out.remove(flag);
            match action {
                RemapAction::Button { target } if pressed => out.insert(target.to_flag()),
                RemapAction::GyroEnable => {
                    has_enable = true;
                    enable_held |= pressed;
                }
                RemapAction::GyroSuppress => suppress_held |= pressed,
                RemapAction::GyroToggle => toggle_held |= pressed,
                _ => {}
            }
        }
        let gyro_on = self.eval_gyro(has_enable, enable_held, suppress_held, toggle_held);
        (out, gyro_on)
    }

    fn eval_gyro(
        &mut self,
        has_enable: bool,
        enable_held: bool,
        suppress_held: bool,
        toggle_held: bool,
    ) -> bool {
        if toggle_held && !self.prev_toggle_pressed {
            self.gyro_toggled = !self.gyro_toggled;
        }
        self.prev_toggle_pressed = toggle_held;
        let base = if has_enable {
            enable_held
        } else {
            !self.gyro_toggled
        };
        base && !suppress_held
    }
}
