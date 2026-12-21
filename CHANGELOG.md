## v0.1.5 - 2026-12-21

- Fix L2CAP ATT disconnect busy-loop by checking `is_read_closed()` and `POLLERR | POLLHUP | POLLRDHUP | POLLNVAL` plus `SO_ERROR` on `WouldBlock` reads
- Add a 5 s BLE input idle timeout so silently dropped links tear down cleanly and allow reconnection without restarting the daemon
- Classify Bluetooth disconnect errnos (`ETIMEDOUT`, `ECONNABORTED`, `EHOSTDOWN`, `EHOSTUNREACH`) as `TransportError::Disconnected`
- Skip waiting for ATT write responses in `write_cccd` when writing to an already-disconnected socket

___

## v0.1.4 - 2026-12-19

- Fix Switch 2 IMU parsing offsets (`48..60` on 63-byte BLE frames, `0x31..0x3d` on USB `0x09`/`0x05`), update gyro scale to ICM-42670-P (`16434`), and use hardware microsecond motion timestamps
- Reorder controller init so report mode `0x09` is set before feature mask `0x0c/0x02` and enable features `0x0c/0x04` after SPI calibration reads complete
- Fix double-subtraction of gyro bias when `GyroDriftTracker` is enabled and reset drift state on calibration reload
- Add `uaccess` udev rules for virtual Switch 2 `ID_INPUT_ACCELEROMETER` evdev nodes so desktop apps can read IMU events without root
- Retry transient BLE L2CAP `ENOSYS` errors when unprivileged and clear stale BlueZ cache entries while retrying in `monitor`, `calibrate`, `rumble-test`, and `inspect`
- Align `uinput` `X`/`Y` face button mapping with Linux `input-event-codes.h` aliases (`BTN_NORTH`/`BTN_WEST`) so games like Rocket League match physical positions

___

## v0.1.3 - 2026-12-12

- Add direct Linux raw L2CAP ATT BLE transport (`BT_SECURITY_LOW`, CID `4`) bypassing BlueZ SMP authentication failures (`device_confirm_passkey`) while keeping passive BlueZ LE discovery and friendly `Device1.Alias` updates
- Fix 63-byte BLE framing so rolling frame counters `0x05`, `0x09`, and `0x0e` are no longer misinterpreted as Report IDs (eliminating phantom button presses)
- Fix Switch 2 SPI stick calibration parsing (`0x130a8`/`0x130e8` center-first ordering and `0x1fc040`/`0x1fc080` user blocks validated by `0xa1b2` magic)
- Unlock low-latency BLE polling with safe per-adapter `debugfs` interval fallback (`6..9` to `24..40`), post-connect `HCI_LE_Connection_Update` (`7.5..10.0 ms`, ~100-133 Hz), and systemd `ReadWritePaths=-/sys/kernel/debug/bluetooth`
- Eliminate per-frame heap allocations on L2CAP BLE input parsing and rumble writes
- Make `calibrate`, `monitor`, and `rumble-test` wait automatically for advertising BLE controllers, use L2CAP in `inspect`, and display live polling rate (Hz) in `monitor`

___

## v0.1.2 - 2026-11-28

- Fix BLE advertisement detection by unwrapping nested `zvariant` `Value::Value` wrappers in BlueZ `ManufacturerData`
- Add Pro Controller 2 BLE GATT UUIDs (`7492866c-ec3e-4619-8258-32755ffcc0f8` input, `cc483f51-9258-427d-a939-630c31f72b05` output) and Report ID `0x0e` parsing
- Subscribe to BLE command and input notifications before sending init/report-mode/Player LED commands so the controller locks onto its assigned player LED instead of continuing to search
- Add bounded D-Bus timeouts across BlueZ calls, switch to `StartNotify`-first streaming with `AcquireNotify` fallback, and harden disconnect teardown (`StopNotify`, stream drop, `InterfacesRemoved` handling)
- Restart LE discovery when powered off/stopped externally, set a friendly BlueZ `Device1.Alias` for desktop UIs like Blueman, log BLE connect attempts/failures, and purge stale unbonded BlueZ cache entries

___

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
