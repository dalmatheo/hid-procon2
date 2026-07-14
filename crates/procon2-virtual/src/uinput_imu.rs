use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

use procon2_protocol::{ScaledImu, ACCEL_RES_PER_G, GYRO_RES_PER_DPS};

use crate::uinput_sys::*;
use crate::{VirtualDeviceSpec, VirtualError};

pub struct VirtualImu {
    file: File,
}

impl VirtualImu {
    pub fn create(spec: &VirtualDeviceSpec) -> Result<Self, VirtualError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/uinput")?;
        configure_imu(file.as_raw_fd(), spec)?;
        Ok(Self { file })
    }

    pub fn update(&self, imu: ScaledImu, timestamp_us: i32) -> Result<(), VirtualError> {
        let events = [
            ev(EV_ABS, ABS_X, imu.accel[0]),
            ev(EV_ABS, ABS_Y, imu.accel[1]),
            ev(EV_ABS, ABS_Z, imu.accel[2]),
            ev(EV_ABS, ABS_RX, imu.gyro[0]),
            ev(EV_ABS, ABS_RY, imu.gyro[1]),
            ev(EV_ABS, ABS_RZ, imu.gyro[2]),
            ev(EV_MSC, MSC_TIMESTAMP, timestamp_us),
            ev(EV_SYN, SYN_REPORT, 0),
        ];
        write_events(self.file.as_raw_fd(), &events)?;
        Ok(())
    }
}

impl Drop for VirtualImu {
    fn drop(&mut self) {
        let _ = ioctl_val(self.file.as_raw_fd(), UI_DEV_DESTROY, 0);
    }
}

fn configure_imu(fd: libc::c_int, spec: &VirtualDeviceSpec) -> Result<(), VirtualError> {
    ioctl_val(fd, UI_SET_EVBIT, i32::from(EV_ABS))?;
    ioctl_val(fd, UI_SET_EVBIT, i32::from(EV_MSC))?;
    ioctl_val(fd, UI_SET_EVBIT, i32::from(EV_SYN))?;
    ioctl_val(fd, UI_SET_MSCBIT, i32::from(MSC_TIMESTAMP))?;
    ioctl_val(fd, UI_SET_PROPBIT, i32::from(INPUT_PROP_ACCELEROMETER))?;
    let _ = ioctl_phys(fd, &spec.phys);
    setup_imu_axes(fd)?;
    let mut setup = UinputSetup {
        id: InputId {
            bustype: spec.bus,
            vendor: spec.vendor,
            product: spec.product,
            version: 1,
        },
        name: [0u8; 80],
        ff_effects_max: 0,
    };
    copy_name(&mut setup.name, &format!("{} (IMU)", spec.name));
    ioctl_ref(fd, UI_DEV_SETUP, &mut setup)?;
    ioctl_val(fd, UI_DEV_CREATE, 0)?;
    Ok(())
}

fn setup_imu_axes(fd: libc::c_int) -> Result<(), VirtualError> {
    for code in [ABS_X, ABS_Y, ABS_Z] {
        ioctl_val(fd, UI_SET_ABSBIT, i32::from(code))?;
        let mut setup = UinputAbsSetup {
            code,
            absinfo: InputAbsinfo {
                minimum: -32768,
                maximum: 32767,
                resolution: ACCEL_RES_PER_G,
                ..Default::default()
            },
        };
        ioctl_ref(fd, UI_ABS_SETUP, &mut setup)?;
    }
    for code in [ABS_RX, ABS_RY, ABS_RZ] {
        ioctl_val(fd, UI_SET_ABSBIT, i32::from(code))?;
        let mut setup = UinputAbsSetup {
            code,
            absinfo: InputAbsinfo {
                minimum: -32_768_000,
                maximum: 32_767_000,
                resolution: GYRO_RES_PER_DPS,
                ..Default::default()
            },
        };
        ioctl_ref(fd, UI_ABS_SETUP, &mut setup)?;
    }
    Ok(())
}

fn ev(event_type: u16, code: u16, value: i32) -> RawInputEvent {
    RawInputEvent {
        event_type,
        code,
        value,
        ..Default::default()
    }
}
