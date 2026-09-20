use std::collections::HashMap;
use std::os::fd::RawFd;
use std::time::{Duration, Instant};

use procon2_protocol::RumblePair;

use crate::uinput_sys::{
    ioctl_ref, FfEffect, RawInputEvent, UinputFfErase, UinputFfUpload, EV_FF, EV_UINPUT, FF_GAIN,
    FF_PERIODIC, FF_RUMBLE, UI_BEGIN_FF_ERASE, UI_BEGIN_FF_UPLOAD, UI_END_FF_ERASE,
    UI_END_FF_UPLOAD, UI_FF_ERASE, UI_FF_UPLOAD,
};
use crate::{ForceFeedbackEvent, VirtualError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadedEffect {
    pub strong: u16,
    pub weak: u16,
    pub length_ms: u16,
    pub delay_ms: u16,
}

#[derive(Debug, Clone, Copy)]
struct ActiveEffect {
    strong: u16,
    weak: u16,
    starts_at: Instant,
    ends_at: Option<Instant>,
}

#[derive(Debug, Default)]
pub struct FfState {
    pub effects: HashMap<i16, UploadedEffect>,
    active: HashMap<i16, ActiveEffect>,
    pub gain: u16,
}

impl FfState {
    pub fn new() -> Self {
        Self {
            effects: HashMap::new(),
            active: HashMap::new(),
            gain: u16::MAX,
        }
    }

    pub fn upload_effect(&mut self, effect: FfEffect) -> bool {
        let Some((strong, weak)) = extract_magnitudes(effect) else {
            return false;
        };
        let uploaded = UploadedEffect {
            strong,
            weak,
            length_ms: effect.replay.length,
            delay_ms: effect.replay.delay,
        };
        self.effects.insert(effect.id, uploaded);
        true
    }

    pub fn start_effect(&mut self, id: i16, now: Instant) -> Option<ForceFeedbackEvent> {
        let eff = *self.effects.get(&id)?;
        let starts_at = now + Duration::from_millis(u64::from(eff.delay_ms));
        let ends_at = (eff.length_ms > 0)
            .then(|| starts_at + Duration::from_millis(u64::from(eff.length_ms)));
        self.active.insert(
            id,
            ActiveEffect {
                strong: eff.strong,
                weak: eff.weak,
                starts_at,
                ends_at,
            },
        );
        Some(self.mixed_event(now))
    }

    pub fn stop_effect(&mut self, id: i16, now: Instant) -> ForceFeedbackEvent {
        self.active.remove(&id);
        self.mixed_event(now)
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let now = Instant::now();
        self.active
            .values()
            .filter_map(|eff| {
                if eff.starts_at > now {
                    Some(eff.starts_at)
                } else {
                    eff.ends_at
                }
            })
            .min()
    }

    pub fn poll_timers(&mut self, now: Instant) -> Option<ForceFeedbackEvent> {
        let prev = self.active.len();
        let had_waiting = self.active.values().any(|e| e.starts_at <= now);
        self.active
            .retain(|_, eff| eff.ends_at.is_none_or(|t| t > now));
        if self.active.len() != prev || had_waiting {
            return Some(self.mixed_event(now));
        }
        None
    }

    pub fn mixed_event(&self, now: Instant) -> ForceFeedbackEvent {
        let (mut strong, mut weak) = (0u16, 0u16);
        for eff in self.active.values() {
            if eff.starts_at <= now && eff.ends_at.is_none_or(|t| t > now) {
                strong = strong.max(eff.strong);
                weak = weak.max(eff.weak);
            }
        }
        let g = f32::from(self.gain) / f32::from(u16::MAX);
        let s = (f32::from(strong) * g).round() as u16;
        let w = (f32::from(weak) * g).round() as u16;
        if s == 0 && w == 0 {
            ForceFeedbackEvent::Stop
        } else {
            ForceFeedbackEvent::SetRumble(RumblePair::from_ff(s, w))
        }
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
            return self.handle_erase(fd, event.value as u32);
        }
        Ok(self.handle_playback(event))
    }

    fn handle_upload(&mut self, fd: RawFd, request_id: u32) -> Result<(), VirtualError> {
        let mut upload = UinputFfUpload {
            request_id,
            ..Default::default()
        };
        ioctl_ref(fd, UI_BEGIN_FF_UPLOAD, &mut upload)?;
        upload.retval = if self.upload_effect(upload.effect) {
            0
        } else {
            -libc::EINVAL
        };
        ioctl_ref(fd, UI_END_FF_UPLOAD, &mut upload)?;
        Ok(())
    }

    fn handle_erase(
        &mut self,
        fd: RawFd,
        request_id: u32,
    ) -> Result<Option<ForceFeedbackEvent>, VirtualError> {
        let mut erase = UinputFfErase {
            request_id,
            ..Default::default()
        };
        ioctl_ref(fd, UI_BEGIN_FF_ERASE, &mut erase)?;
        let id = erase.effect_id as i16;
        self.effects.remove(&id);
        let ev = self.stop_effect(id, Instant::now());
        erase.retval = 0;
        ioctl_ref(fd, UI_END_FF_ERASE, &mut erase)?;
        Ok(Some(ev))
    }

    fn handle_playback(&mut self, event: RawInputEvent) -> Option<ForceFeedbackEvent> {
        if event.event_type != EV_FF {
            return None;
        }
        let now = Instant::now();
        if event.code == FF_GAIN {
            self.gain = event.value.clamp(0, i32::from(u16::MAX)) as u16;
            return (!self.active.is_empty()).then(|| self.mixed_event(now));
        }
        if event.value > 0 {
            self.start_effect(event.code as i16, now)
        } else {
            Some(self.stop_effect(event.code as i16, now))
        }
    }
}

fn extract_magnitudes(effect: FfEffect) -> Option<(u16, u16)> {
    match effect.effect_type {
        FF_RUMBLE => Some(effect.rumble_magnitudes()),
        FF_PERIODIC => {
            let mag = effect.periodic_magnitude();
            Some((mag, mag / 2))
        }
        _ => None,
    }
}
