pub mod buttons;
pub mod calibration;
pub mod commands;
pub mod imu;
pub mod remap;
pub mod report;
pub mod rumble;
pub mod stick;

pub use buttons::Buttons;
pub use calibration::{
    default_config_path, load_calibration_store, save_calibration_store, CalibrationError,
    CalibrationStore, CenterAccumulator, ControllerCalibration, GyroBiasAccumulator,
    RangeAccumulator,
};
pub use commands::{
    ble_init_packets, build_command, enable_features, enable_haptics, parse_spi_response,
    player_led_mask, set_feature_mask, set_input_report_mode, set_player_leds, spi_read_command,
    usb_init_packets, Transport, FEATURE_MASK_FULL, SPI_ADDR_GYRO_BIAS, SPI_ADDR_LEFT_STICK,
    SPI_ADDR_RIGHT_STICK, SPI_ADDR_USER_LEFT_STICK, SPI_ADDR_USER_RIGHT_STICK, SPI_ADDR_USER_STICK,
};
pub use imu::{
    parse_imu_block, parse_spi_gyro_bias, FrameTimestamp, GyroDriftTracker, ImuCalibration,
    ImuSample, ScaledImu, ACCEL_RES_PER_G, FRAME_PERIOD_US, GYRO_PREC_SCALE, GYRO_RES_PER_DPS,
};
pub use remap::{ButtonName, RemapAction, RemapProfile, RemapState};
pub use report::{
    parse_ble_report, parse_usb_report, BatterySmoother, InputReport, REPORT_ID_BLE_PROCON2,
    REPORT_ID_EXTENDED, REPORT_ID_STANDARD,
};
pub use rumble::{
    build_ble_rumble_report, build_ble_stop_report, build_usb_rumble_report, build_usb_stop_report,
    encode_frame_40bit, RumbleBand, RumbleFrame, RumblePair,
};
pub use stick::{
    parse_spi_stick_cal, parse_spi_user_stick_cal, unpack_stick, RawStick, StickAxisCal,
    StickCalibration, StickValues, NS2_USER_CAL_MAGIC,
};

pub const NINTENDO_VID: u16 = 0x057e;
pub const PROCON2_PID: u16 = 0x2069;
pub const PROCON2_ALT_PID: u16 = 0x2019;
pub const NS2_BLE_COMPANY_ID: u16 = 0x0553;

pub const BLE_SERVICE_UUID: &str = "ab7de9be-89fe-49ad-828f-118f09df7fd0";
pub const BLE_INPUT_NOTIFY_UUID: &str = "ab7de9be-89fe-49ad-828f-118f09df7fd2";
pub const BLE_PROCON2_INPUT_UUID: &str = "7492866c-ec3e-4619-8258-32755ffcc0f8";
pub const BLE_PROCON2_OUTPUT_UUID: &str = "cc483f51-9258-427d-a939-630c31f72b05";
pub const BLE_RUMBLE_WRITE_UUID: &str = "ab7de9be-89fe-49ad-828f-118f09df7fdf";
pub const BLE_RUMBLE_CMD_UUID: &str = "ce49a830-dced-48ae-931e-c8cf88aadbea";
pub const BLE_CMD_WRITE_UUID: &str = "649d4ac9-8eb7-4e6c-af44-1ea54fe5f005";
pub const BLE_CMD_NOTIFY_UUID: &str = "c765a961-d9d8-4d36-a20a-5315b111836a";

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_extra;
