mod calibrate;
mod daemon;
mod inspect;
mod monitor;
mod session;
mod spawn;

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use procon2_virtual::{ButtonLayout, VirtualBackendKind};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum BackendArg {
    Uinput,
    Uhid,
}

impl From<BackendArg> for VirtualBackendKind {
    fn from(value: BackendArg) -> Self {
        match value {
            BackendArg::Uinput => Self::Uinput,
            BackendArg::Uhid => Self::Uhid,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum LayoutArg {
    Nintendo,
    Xbox,
}

impl From<LayoutArg> for ButtonLayout {
    fn from(value: LayoutArg) -> Self {
        match value {
            LayoutArg::Nintendo => Self::Nintendo,
            LayoutArg::Xbox => Self::Xbox,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "hid-procon2",
    version,
    about = "Nintendo Switch 2 Pro Controller Linux driver"
)]
struct Cli {
    #[arg(long, default_value = "info", help = "Log level filter")]
    log_level: String,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    #[command(about = "Run the controller driver daemon")]
    Run {
        #[arg(long, value_enum, default_value_t = BackendArg::Uinput, help = "Virtual device backend")]
        backend: BackendArg,
        #[arg(long, value_enum, default_value_t = LayoutArg::Nintendo, help = "Face button layout")]
        layout: LayoutArg,
        #[arg(long, help = "Disable BLE discovery")]
        no_ble: bool,
        #[arg(long, help = "Disable virtual IMU sensor device")]
        no_imu: bool,
        #[arg(long, help = "Disable automatic stationary gyro drift tracking")]
        no_auto_gyro: bool,
        #[arg(long, help = "Path to calibration TOML file")]
        calibration: Option<PathBuf>,
    },
    #[command(about = "Run interactive stick and gyro calibration")]
    Calibrate {
        #[arg(long, help = "Disable BLE discovery")]
        no_ble: bool,
        #[arg(long, default_value_t = 0.04, help = "Radial deadzone (0.0 to 0.3)")]
        deadzone: f32,
        #[arg(long, help = "Path to calibration TOML file")]
        calibration: Option<PathBuf>,
    },
    #[command(about = "Display live buttons, sticks, IMU, and battery")]
    Monitor {
        #[arg(long, help = "Disable BLE discovery")]
        no_ble: bool,
    },
    #[command(about = "Run a short HD Rumble 2 actuator test")]
    RumbleTest {
        #[arg(long, help = "Disable BLE discovery")]
        no_ble: bool,
    },
    #[command(about = "Inspect connected controllers, SPI flash, GATT, and raw reports")]
    Inspect {
        #[arg(
            long,
            default_value_t = 4,
            help = "Number of raw input frames to print"
        )]
        frames: usize,
        #[arg(long, help = "Disable BLE discovery")]
        no_ble: bool,
    },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let filter = EnvFilter::try_new(&cli.log_level).unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let cmd = cli.command.unwrap_or(Command::Run {
        backend: BackendArg::Uinput,
        layout: LayoutArg::Nintendo,
        no_ble: false,
        no_imu: false,
        no_auto_gyro: false,
        calibration: None,
    });
    if let Err(err) = dispatch(cmd).await {
        tracing::error!("{err}");
        std::process::exit(1);
    }
}

async fn dispatch(cmd: Command) -> Result<(), Box<dyn std::error::Error>> {
    match cmd {
        Command::Run { .. } => run_from_cmd(cmd).await,
        Command::Calibrate {
            no_ble,
            deadzone,
            calibration,
        } => {
            let path = calibration.unwrap_or_else(procon2_protocol::default_config_path);
            calibrate::run_calibrate(!no_ble, path, deadzone).await
        }
        Command::Monitor { no_ble } => monitor::run_monitor(!no_ble).await,
        Command::RumbleTest { no_ble } => monitor::run_rumble_test(!no_ble).await,
        Command::Inspect { frames, no_ble } => inspect::run_inspect(frames, !no_ble).await,
    }
}

async fn run_from_cmd(cmd: Command) -> Result<(), Box<dyn std::error::Error>> {
    let Command::Run {
        backend,
        layout,
        no_ble,
        no_imu,
        no_auto_gyro,
        calibration,
    } = cmd
    else {
        return Ok(());
    };
    let cfg = daemon::DaemonConfig {
        backend: backend.into(),
        layout: layout.into(),
        enable_ble: !no_ble,
        enable_imu: !no_imu,
        auto_gyro: !no_auto_gyro,
        cal_path: calibration.unwrap_or_else(procon2_protocol::default_config_path),
    };
    daemon::run(cfg).await
}
