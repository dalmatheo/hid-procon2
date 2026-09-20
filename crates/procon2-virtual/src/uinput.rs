use std::time::Instant;

use procon2_protocol::{Buttons, ScaledImu};

use crate::uinput_gamepad::VirtualGamepad;
use crate::uinput_imu::VirtualImu;
use crate::{ForceFeedbackEvent, VirtualDeviceSpec, VirtualError};

pub struct UinputOutput {
    gamepad: VirtualGamepad,
    imu: Option<VirtualImu>,
}

impl UinputOutput {
    pub fn create(spec: &VirtualDeviceSpec) -> Result<Self, VirtualError> {
        let gamepad = VirtualGamepad::create(spec)?;
        let imu = if spec.enable_imu {
            match VirtualImu::create(spec) {
                Ok(dev) => Some(dev),
                Err(err) => {
                    tracing::warn!("failed to create virtual IMU device: {err}");
                    None
                }
            }
        } else {
            None
        };
        Ok(Self { gamepad, imu })
    }

    pub fn update_state(
        &mut self,
        buttons: Buttons,
        left: (i16, i16),
        right: (i16, i16),
        imu: Option<ScaledImu>,
        timestamp_us: i32,
    ) -> Result<(), VirtualError> {
        self.gamepad.update(buttons, left, right)?;
        if let (Some(dev), Some(sample)) = (&self.imu, imu) {
            dev.update(sample, timestamp_us)?;
        }
        Ok(())
    }

    pub async fn next_ff_event(&mut self) -> Result<Option<ForceFeedbackEvent>, VirtualError> {
        self.gamepad.next_ff_event().await
    }

    pub fn ff_deadline(&self) -> Option<Instant> {
        self.gamepad.ff_deadline()
    }

    pub fn poll_ff_timers(&mut self) -> Option<ForceFeedbackEvent> {
        self.gamepad.poll_ff_timers()
    }
}
