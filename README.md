# hid-procon2

Linux userspace HID driver for the Nintendo Switch 2 Pro Controller (`057e:2069`), written in Rust.

## Features

- USB and Bluetooth Low Energy (BLE) transport via Linux `usbfs`/`hidraw` and BlueZ D-Bus (`org.bluez`)
- All 21 controller buttons including GL, GR back paddles, Capture, Home, and Chat/C
- 12-bit stick unpacking with SPI factory calibration, TOML user overrides, and radial deadzone
- 6-axis IMU (accelerometer and gyroscope) exposed through a paired `INPUT_PROP_ACCELEROMETER` device or UHID report descriptor
- 40-bit HD Rumble 2 encoding driven from kernel `EV_FF` (`FF_RUMBLE`) or UHID output reports
- Up to 4 simultaneous controllers with player LED assignment and USB netlink hotplug
- Choice of virtual output backend (`uinput` or `uhid`) and face button layout (`nintendo` or `xbox`)

## Build

```sh
cargo build --release --workspace --offline
```

The compiled binary is written to `target/release/hid-procon2`.

## Permissions and Service Setup

Install the udev rules so your user session can access the controller, `/dev/uinput`, and `/dev/uhid` without running as root:

```sh
sudo cp udev/99-hid-procon2.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules
sudo udevadm trigger
```

To run at boot via systemd:

```sh
sudo cp target/release/hid-procon2 /usr/bin/hid-procon2
sudo cp systemd/hid-procon2.service /etc/systemd/system/
sudo systemctl enable --now hid-procon2
```

## Usage

Run the daemon (defaults to `--backend uinput --layout nintendo` with BLE and IMU enabled):

```sh
hid-procon2 run
hid-procon2 run --backend uhid
hid-procon2 run --layout xbox --no-ble
hid-procon2 run --no-imu --calibration ~/.config/hid-procon2/calibration.toml
```

Calibrate stick center, full travel range, and stationary gyro bias:

```sh
hid-procon2 calibrate
hid-procon2 calibrate --deadzone 0.04
```

Calibration profiles are stored in `~/.config/hid-procon2/calibration.toml`, keyed by `vid:pid:serial` (or Bluetooth address for BLE). When no user entry exists for a USB controller, factory calibration read from SPI flash (`0x130a8`, `0x130e8`, `0x13040`) is used automatically.

Inspect live buttons, sticks, IMU, and battery level:

```sh
hid-procon2 monitor
```

Send a short two-band HD Rumble 2 test pulse:

```sh
hid-procon2 rumble-test
```

## Bluetooth Low Energy Notes

Switch 2 controllers expose a proprietary GATT service (`ab7de9be-89fe-49ad-828f-118f09df7fd0`) and drop connections if the host attempts standard Bluetooth SMP pairing. `hid-procon2` discovers devices advertising that service UUID or Nintendo company ID `0x0553` and calls BlueZ `Connect()` directly without `Pair()`.

During BLE initialization, only runtime feature selection (`0x0c`), haptics enable (`0x0a`), and player LED (`0x09`) commands are sent. Pairing and NVRAM commit commands (`0x15`) are intentionally skipped so the controller stays paired with your Switch 2 console.

Note that standard desktop Bluetooth stacks enforce connection intervals larger than the console's custom 5 ms link, so USB gives the lowest latency and highest polling consistency.

## Button Mapping

In the `uinput` backend, D-pad directions are emitted exclusively via `ABS_HAT0X` and `ABS_HAT0Y` to match `hid-nintendo` and avoid duplicate events in games. Extra buttons map to:

- Capture: `BTN_Z`
- GL (left back paddle): `BTN_TRIGGER_HAPPY1`
- GR (right back paddle): `BTN_TRIGGER_HAPPY2`
- Chat/C: `BTN_TRIGGER_HAPPY3`

## License

MIT
