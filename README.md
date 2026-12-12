# hid-procon2

Linux userspace HID driver for the Nintendo Switch 2 Pro Controller (`057e:2069`), written in Rust.

## Features

- USB and Bluetooth Low Energy (BLE) transport via Linux `usbfs`/`hidraw`, passive BlueZ discovery, and direct L2CAP ATT (`BT_SECURITY_LOW`)
- Event-driven USB netlink hotplug and BLE `InterfacesAdded` discovery with retry backoff
- All 21 controller buttons including GL, GR back paddles, Capture, Home, and Chat/C
- Optional per-controller button remapping and gyro ratchet/toggle bindings in `calibration.toml`
- 12-bit stick unpacking with SPI user/factory calibration, zero kernel fuzz, and radial deadzone
- 6-axis IMU with frame-counter timestamps and optional stationary gyro drift tracking
- 40-bit HD Rumble 2 encoding driven from `FF_RUMBLE`/`FF_PERIODIC` (with replay duration, delay, and multi-effect mixing) or UHID output reports
- Desktop battery reporting via a standalone UHID battery descriptor in `uinput` mode (or native HID battery in `uhid` mode)
- Up to 4 simultaneous controllers with player LED assignment, `SIGHUP` live calibration reload, and graceful `SIGTERM` shutdown

## Installation

### Arch Linux (AUR)

```sh
yay -S hid-procon2      # build from source
yay -S hid-procon2-bin  # prebuilt x86_64 binary
```

### Build from source

```sh
cargo build --release --workspace --locked
```

Install udev rules so your user session can access the controller, `/dev/uinput`, and `/dev/uhid` without root:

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

Run the daemon (defaults to `--backend uinput --layout nintendo` with BLE, IMU, and auto gyro drift enabled):

```sh
hid-procon2 run
hid-procon2 run --backend uhid
hid-procon2 run --layout xbox --no-ble
hid-procon2 run --no-imu --no-auto-gyro --calibration ~/.config/hid-procon2/calibration.toml
```

Calibrate stick center, full travel range, and stationary gyro bias (automatically sends `SIGHUP` to any running `hid-procon2` instance to reload live):

```sh
hid-procon2 calibrate
hid-procon2 calibrate --deadzone 0.04
```

Calibration profiles live in `~/.config/hid-procon2/calibration.toml`, keyed by `vid:pid:serial` (or Bluetooth address for BLE). `calibrate`, `monitor`, and `rumble-test` wait automatically for a BLE controller advertising after pressing SYNC. When no user entry exists, user SPI flash calibration (`0x1fc040` left, `0x1fc080` right with `0xa1b2` magic) is read first, falling back to factory blocks (`0x130a8`, `0x130e8`, `0x13040`).

### Button Remapping and Gyro Ratchet

You can add a `[controllers."<key>".remap.bindings]` table in `calibration.toml` to remap extra buttons or control gyro aiming:

```toml
[controllers."057e:2069:SERIAL".remap.bindings]
gl = { type = "button", target = "l_stick" }
gr = { type = "gyro_suppress" }
chat = { type = "gyro_toggle" }
```

Available action types: `button` (with `target`), `gyro_enable` (hold to enable gyro), `gyro_suppress` (hold to pause gyro), `gyro_toggle`, and `disabled`. Reload live with `systemctl reload hid-procon2` or `kill -HUP $(pidof hid-procon2)`.

### Diagnostics

```sh
hid-procon2 monitor
hid-procon2 rumble-test
hid-procon2 inspect --frames 4
```

## Bluetooth Low Energy Notes

Switch 2 controllers expose a proprietary GATT service (`ab7de9be-89fe-49ad-828f-118f09df7fd0`) and drop connections if the host attempts standard Bluetooth SMP pairing. Do **not** pair or connect the controller in Blueman or `bluetoothctl`; just hold SYNC until the LEDs chase.

`hid-procon2` uses BlueZ only for passive LE discovery (service UUID or Nintendo company ID `0x0553`) and setting a readable `Device1.Alias`, then connects directly over a raw L2CAP ATT socket (`CID 4`, `BT_SECURITY_LOW`) to bypass BlueZ SMP authentication. It subscribes to command and input notifications before sending runtime feature selection (`0x0c`), input report mode (`0x03`), haptics enable (`0x0a`), and player LED (`0x09`) commands. Pairing and NVRAM commit commands (`0x15`) are intentionally skipped so the controller stays paired with your Switch 2 console.

When running via `hid-procon2.service` (or as root), the driver tunes `/sys/kernel/debug/bluetooth/<hciN>/conn_{min_interval,max_interval,latency}` (falling back from `6..9` to wider windows if required by the adapter) and sends `HCI_LE_Connection_Update` (`7.5..10.0 ms`, ~100-133 Hz). USB remains the lowest-latency option overall.

## Button Mapping

In the `uinput` backend, D-pad directions are emitted exclusively via `ABS_HAT0X` and `ABS_HAT0Y` to match `hid-nintendo` and avoid duplicate events in games. Extra buttons map to:

- Capture: `BTN_Z`
- GL (left back paddle): `BTN_TRIGGER_HAPPY1`
- GR (right back paddle): `BTN_TRIGGER_HAPPY2`
- Chat/C: `BTN_TRIGGER_HAPPY3`

## License

MIT
