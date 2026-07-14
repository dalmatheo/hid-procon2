pub mod uinput;
pub mod uinput_ff;
pub mod uinput_gamepad;
pub mod uinput_imu;
pub mod uinput_sys;

pub use uinput::UinputOutput;

use procon2_protocol::RumblePair;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum VirtualError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("device setup failed: {0}")]
    Setup(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonLayout {
    #[default]
    Nintendo,
    Xbox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VirtualBackendKind {
    #[default]
    Uinput,
    Uhid,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ForceFeedbackEvent {
    SetRumble(RumblePair),
    Stop,
}

#[derive(Debug, Clone)]
pub struct VirtualDeviceSpec {
    pub name: String,
    pub player: u8,
    pub vendor: u16,
    pub product: u16,
    pub bus: u16,
    pub phys: String,
    pub uniq: String,
    pub layout: ButtonLayout,
    pub enable_imu: bool,
}

impl VirtualDeviceSpec {
    pub fn for_player(player: u8, bus: u16, uniq: String, phys: String) -> Self {
        Self {
            name: format!("Nintendo Switch 2 Pro Controller (Player {player})"),
            player,
            vendor: procon2_protocol::NINTENDO_VID,
            product: procon2_protocol::PROCON2_PID,
            bus,
            phys,
            uniq,
            layout: ButtonLayout::Nintendo,
            enable_imu: true,
        }
    }
}
