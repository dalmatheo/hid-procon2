## v0.1.1 - 2026-11-16

- Trigger release and AUR publishing automatically when a GitHub Release is published as well as on `vX.Y.Z` tag pushes
- Fix OpenSSH host-key and key path resolution inside the Arch container in `.github/workflows/aur.yml` using explicit `/tmp` paths and `GIT_SSH_COMMAND`
- Restore root ownership and mark `/tmp/aur-repo` as a safe directory after generating `.SRCINFO` as `builder`

___

## v0.1.0 - 2026-11-12

- Initial Rust Linux userspace HID driver for the Nintendo Switch 2 Pro Controller (`057e:2069`)
- USB (`usbfs` + `hidraw` + netlink hotplug) and Bluetooth Low Energy (BlueZ D-Bus direct GATT connect without breaking console pairing)
- All 21 buttons including GL/GR back paddles, Capture, Home, and Chat/C, plus optional per-controller remapping and gyro ratchet/toggle bindings
- 12-bit calibrated sticks (SPI user/factory calibration + TOML overrides + radial deadzone, zero kernel fuzz)
- 6-axis IMU with hardware frame-counter timestamps, stationary gyro drift tracking, and paired `INPUT_PROP_ACCELEROMETER` device
- 40-bit dual-band HD Rumble 2 force feedback with `FF_RUMBLE`/`FF_PERIODIC` replay duration, delay, and multi-effect mixing
- Companion UHID battery reporting for desktop power indicators, `uinput`/`uhid` output backends, and `SIGHUP` live calibration reload
- CLI subcommands: `run`, `calibrate`, `monitor`, `rumble-test`, and `inspect`
- Arch Linux `PKGBUILD`s (`hid-procon2`, `hid-procon2-bin`) and automated GitHub Release / AUR workflows
