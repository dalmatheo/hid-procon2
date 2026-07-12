use std::collections::HashMap;
use std::os::fd::RawFd;

use procon2_protocol::RumblePair;

use crate::uinput_sys::{
    ioctl_ref, RawInputEvent, UinputFfErase, UinputFfUpload, EV_FF, EV_UINPUT, FF_GAIN, FF_RUMBLE,
    UI_BEGIN_FF_ERASE, UI_BEGIN_FF_UPLOAD, UI_END_FF_ERASE, UI_END_FF_UPLOAD, UI_FF_ERASE,
    UI_FF_UPLOAD,
};
use crate::{ForceFeedbackEvent, VirtualError};

#[derive(Debug, Default)]
pub struct FfState {
    pub effects: HashMap<i16, (u16, u16)>,
    pub gain: u16,
}

impl FfState {
    pub fn new() -> Self {
        Self {
            effects: HashMap::new(),
            gain: u16::MAX,
        }
    }

    pub fn scaled_rumble(&self, effect_id: i16) -> Option<RumblePair> {
        let &(strong, weak) = self.effects.get(&effect_id)?;
        let g = f32::from(self.gain) / f32::from(u16::MAX);
        let s = (f32::from(strong) * g).round() as u16;
        let w = (f32::from(weak) * g).round() as u16;
        Some(RumblePair::from_ff(s, w))
    }

    pub fn handle_event(
        &mut self,
        fd: RawFd,
        event: RawInputEvent,
    ) -> Result<Option<ForceFeedbackEvent>, VirtualError> {
        if event.event_type == EV_UINPUT && event.code == UI_FF_UPLOAD {
            self.handle_upload(fd, event.value as u32)?;
            return Ok(None);
        }
        if event.event_type == EV_UINPUT && event.code == UI_FF_ERASE {
            self.handle_erase(fd, event.value as u32)?;
            return Ok(Some(ForceFeedbackEvent::Stop));
        }
        Ok(self.handle_playback(event))
    }

    fn handle_upload(&mut self, fd: RawFd, request_id: u32) -> Result<(), VirtualError> {
        let mut upload = UinputFfUpload {
            request_id,
            ..Default::default()
        };
        ioctl_ref(fd, UI_BEGIN_FF_UPLOAD, &mut upload)?;
        if upload.effect.effect_type == FF_RUMBLE {
            self.effects
                .insert(upload.effect.id, upload.effect.rumble_magnitudes());
            upload.retval = 0;
        }
        ioctl_ref(fd, UI_END_FF_UPLOAD, &mut upload)?;
        Ok(())
    }

    fn handle_erase(&mut self, fd: RawFd, request_id: u32) -> Result<(), VirtualError> {
        let mut erase = UinputFfErase {
            request_id,
            ..Default::default()
        };
        ioctl_ref(fd, UI_BEGIN_FF_ERASE, &mut erase)?;
        self.effects.remove(&(erase.effect_id as i16));
        erase.retval = 0;
        ioctl_ref(fd, UI_END_FF_ERASE, &mut erase)?;
        Ok(())
    }

    fn handle_playback(&mut self, event: RawInputEvent) -> Option<ForceFeedbackEvent> {
        if event.event_type != EV_FF {
            return None;
        }
        if event.code == FF_GAIN {
            self.gain = event.value.clamp(0, i32::from(u16::MAX)) as u16;
            return None;
        }
        if event.value > 0 {
            let pair = self.scaled_rumble(event.code as i16)?;
            return Some(ForceFeedbackEvent::SetRumble(pair));
        }
        Some(ForceFeedbackEvent::Stop)
    }
}
