pub mod uhid;
pub mod uhid_battery;
pub mod uhid_sys;
pub mod uinput;
pub mod uinput_ff;
pub mod uinput_gamepad;
pub mod uinput_imu;
pub mod uinput_sys;

pub use uhid::UhidOutput;
pub use uinput::UinputOutput;

use std::time::Instant;

use procon2_protocol::{Buttons, RumblePair, ScaledImu};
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

pub enum VirtualOutput {
    Uinput(UinputOutput),
    Uhid(UhidOutput),
}

impl VirtualOutput {
    pub fn create(
        backend: VirtualBackendKind,
        spec: &VirtualDeviceSpec,
    ) -> Result<Self, VirtualError> {
        match backend {
            VirtualBackendKind::Uinput => Ok(Self::Uinput(UinputOutput::create(spec)?)),
            VirtualBackendKind::Uhid => Ok(Self::Uhid(UhidOutput::create(spec)?)),
        }
    }

    pub fn update_state(
        &mut self,
        buttons: Buttons,
        left: (i16, i16),
        right: (i16, i16),
        imu: Option<ScaledImu>,
        battery_percent: Option<u8>,
        timestamp_us: i32,
    ) -> Result<(), VirtualError> {
        match self {
            Self::Uinput(dev) => {
                dev.update_state(buttons, left, right, imu, battery_percent, timestamp_us)
            }
            Self::Uhid(dev) => {
                dev.update_state(buttons, left, right, imu, battery_percent.unwrap_or(0))
            }
        }
    }

    pub async fn next_ff_event(&mut self) -> Result<Option<ForceFeedbackEvent>, VirtualError> {
        match self {
            Self::Uinput(dev) => dev.next_ff_event().await,
            Self::Uhid(dev) => dev.next_ff_event().await,
        }
    }

    pub fn ff_deadline(&self) -> Option<Instant> {
        match self {
            Self::Uinput(dev) => dev.ff_deadline(),
            Self::Uhid(_) => None,
        }
    }

    pub fn poll_ff_timers(&mut self) -> Option<ForceFeedbackEvent> {
        match self {
            Self::Uinput(dev) => dev.poll_ff_timers(),
            Self::Uhid(_) => None,
        }
    }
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

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_extra;
