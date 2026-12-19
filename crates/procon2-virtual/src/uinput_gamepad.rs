use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::Instant;

use procon2_protocol::Buttons;
use tokio::io::unix::AsyncFd;

use crate::uinput_ff::FfState;
use crate::uinput_sys::*;
use crate::{ButtonLayout, ForceFeedbackEvent, VirtualDeviceSpec, VirtualError};

const MAX_FF_EFFECTS: usize = 16;

pub struct VirtualGamepad {
    fd: AsyncFd<std::fs::File>,
    layout: ButtonLayout,
    last_buttons: Buttons,
    last_axes: [i32; 6],
    ff: FfState,
}

impl VirtualGamepad {
    pub fn create(spec: &VirtualDeviceSpec) -> Result<Self, VirtualError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/uinput")?;
        configure_gamepad(file.as_raw_fd(), spec)?;
        // SAFETY: File owns the /dev/uinput descriptor for the lifetime of AsyncFd.
        let fd = unsafe { AsyncFd::register(file) }.map_err(|e| e.into_parts().1)?;
        Ok(Self {
            fd,
            layout: spec.layout,
            last_buttons: Buttons::empty(),
            last_axes: [0; 6],
            ff: FfState::new(),
        })
    }

    pub fn update(
        &mut self,
        buttons: Buttons,
        left: (i16, i16),
        right: (i16, i16),
    ) -> Result<(), VirtualError> {
        let mut events = [RawInputEvent::default(); 24];
        let mut len = self.push_button_diffs(buttons, &mut events, 0);
        let (hx, hy) = buttons.dpad_hat();
        let axes = [
            i32::from(left.0),
            i32::from(left.1),
            i32::from(right.0),
            i32::from(right.1),
            hx,
            hy,
        ];
        len = self.push_axis_diffs(axes, &mut events, len);
        if len == 0 {
            return Ok(());
        }
        events[len] = ev(EV_SYN, SYN_REPORT, 0);
        write_events(self.fd.as_raw_fd(), &events[..=len])?;
        self.last_buttons = buttons;
        self.last_axes = axes;
        Ok(())
    }

    pub async fn next_ff_event(&mut self) -> Result<Option<ForceFeedbackEvent>, VirtualError> {
        let mut guard = self.fd.readable().await?;
        let mut latest = None;
        while let Some(event) = read_event(self.fd.as_raw_fd())? {
            if let Some(ev) = self.ff.handle_event(self.fd.as_raw_fd(), event)? {
                latest = Some(ev);
            }
        }
        guard.clear_ready();
        Ok(latest)
    }

    pub fn ff_deadline(&self) -> Option<Instant> {
        self.ff.next_deadline()
    }

    pub fn poll_ff_timers(&mut self) -> Option<ForceFeedbackEvent> {
        self.ff.poll_timers(Instant::now())
    }

    fn push_button_diffs(
        &self,
        buttons: Buttons,
        out: &mut [RawInputEvent; 24],
        mut idx: usize,
    ) -> usize {
        let changed = buttons ^ self.last_buttons;
        for (flag, code) in button_map(self.layout) {
            if changed.contains(flag) {
                out[idx] = ev(EV_KEY, code, i32::from(buttons.contains(flag)));
                idx += 1;
            }
        }
        idx
    }

    fn push_axis_diffs(
        &self,
        axes: [i32; 6],
        out: &mut [RawInputEvent; 24],
        mut idx: usize,
    ) -> usize {
        let codes = [ABS_X, ABS_Y, ABS_RX, ABS_RY, ABS_HAT0X, ABS_HAT0Y];
        for i in 0..codes.len() {
            if axes[i] != self.last_axes[i] {
                out[idx] = ev(EV_ABS, codes[i], axes[i]);
                idx += 1;
            }
        }
        idx
    }
}

impl Drop for VirtualGamepad {
    fn drop(&mut self) {
        let _ = ioctl_val(self.fd.as_raw_fd(), UI_DEV_DESTROY, 0);
    }
}

fn configure_gamepad(fd: libc::c_int, spec: &VirtualDeviceSpec) -> Result<(), VirtualError> {
    for bit in [EV_KEY, EV_ABS, EV_SYN, EV_FF] {
        ioctl_val(fd, UI_SET_EVBIT, i32::from(bit))?;
    }
    for (_, key) in button_map(spec.layout) {
        ioctl_val(fd, UI_SET_KEYBIT, i32::from(key))?;
    }
    for axis in [ABS_X, ABS_Y, ABS_RX, ABS_RY, ABS_HAT0X, ABS_HAT0Y] {
        ioctl_val(fd, UI_SET_ABSBIT, i32::from(axis))?;
    }
    for ff in [FF_RUMBLE, FF_PERIODIC, FF_GAIN] {
        ioctl_val(fd, UI_SET_FFBIT, i32::from(ff))?;
    }
    let _ = ioctl_phys(fd, &spec.phys);
    setup_gamepad_axes(fd)?;
    let mut setup = make_uinput_setup(spec);
    ioctl_ref(fd, UI_DEV_SETUP, &mut setup)?;
    ioctl_val(fd, UI_DEV_CREATE, 0)?;
    Ok(())
}

fn make_uinput_setup(spec: &VirtualDeviceSpec) -> UinputSetup {
    let mut setup = UinputSetup {
        id: InputId {
            bustype: spec.bus,
            vendor: spec.vendor,
            product: spec.product,
            version: 1,
        },
        name: [0u8; 80],
        ff_effects_max: MAX_FF_EFFECTS as u32,
    };
    copy_name(&mut setup.name, &spec.name);
    setup
}

fn setup_gamepad_axes(fd: libc::c_int) -> Result<(), VirtualError> {
    for code in [ABS_X, ABS_Y, ABS_RX, ABS_RY] {
        let mut setup = UinputAbsSetup {
            code,
            absinfo: InputAbsinfo {
                minimum: -32768,
                maximum: 32767,
                ..Default::default()
            },
        };
        ioctl_ref(fd, UI_ABS_SETUP, &mut setup)?;
    }
    for code in [ABS_HAT0X, ABS_HAT0Y] {
        let mut setup = UinputAbsSetup {
            code,
            absinfo: InputAbsinfo {
                minimum: -1,
                maximum: 1,
                ..Default::default()
            },
        };
        ioctl_ref(fd, UI_ABS_SETUP, &mut setup)?;
    }
    Ok(())
}

pub fn button_map(layout: ButtonLayout) -> [(Buttons, u16); 17] {
    let (a, b, x, y) = match layout {
        ButtonLayout::Nintendo => (BTN_EAST, BTN_SOUTH, BTN_WEST, BTN_NORTH),
        ButtonLayout::Xbox => (BTN_SOUTH, BTN_EAST, BTN_NORTH, BTN_WEST),
    };
    [
        (Buttons::A, a),
        (Buttons::B, b),
        (Buttons::X, x),
        (Buttons::Y, y),
        (Buttons::L, BTN_TL),
        (Buttons::R, BTN_TR),
        (Buttons::ZL, BTN_TL2),
        (Buttons::ZR, BTN_TR2),
        (Buttons::MINUS, BTN_SELECT),
        (Buttons::PLUS, BTN_START),
        (Buttons::HOME, BTN_MODE),
        (Buttons::CAPTURE, BTN_Z),
        (Buttons::L_STICK, BTN_THUMBL),
        (Buttons::R_STICK, BTN_THUMBR),
        (Buttons::GL, BTN_TRIGGER_HAPPY1),
        (Buttons::GR, BTN_TRIGGER_HAPPY2),
        (Buttons::CHAT, BTN_TRIGGER_HAPPY3),
    ]
}

fn ev(event_type: u16, code: u16, value: i32) -> RawInputEvent {
    RawInputEvent {
        event_type,
        code,
        value,
        ..Default::default()
    }
}
