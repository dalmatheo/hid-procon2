pub const SPI_ADDR_GYRO_BIAS: u32 = 0x13040;
pub const SPI_ADDR_LEFT_STICK: u32 = 0x130a8;
pub const SPI_ADDR_RIGHT_STICK: u32 = 0x130e8;
pub const SPI_ADDR_USER_LEFT_STICK: u32 = 0x1fc040;
pub const SPI_ADDR_USER_RIGHT_STICK: u32 = 0x1fc080;
pub const SPI_ADDR_USER_STICK: u32 = SPI_ADDR_USER_LEFT_STICK;

pub const FEATURE_MASK_FULL: u8 = 0x27;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Usb = 0x00,
    Ble = 0x01,
}

pub fn build_command(cmd: u8, transport: Transport, subcmd: u8, payload: &[u8]) -> Vec<u8> {
    let len = (payload.len() as u16).to_le_bytes();
    let mut buf = Vec::with_capacity(8 + payload.len());
    buf.extend_from_slice(&[
        cmd,
        0x91,
        transport as u8,
        subcmd,
        0x00,
        len[0],
        len[1],
        0x00,
    ]);
    buf.extend_from_slice(payload);
    buf
}

pub fn usb_init_packets() -> Vec<Vec<u8>> {
    vec![
        build_command(
            0x03,
            Transport::Usb,
            0x0d,
            &[0x01, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
        ),
        build_command(0x07, Transport::Usb, 0x01, &[]),
        build_command(0x16, Transport::Usb, 0x01, &[]),
        build_command(0x15, Transport::Usb, 0x01, &usb_pairing_mask()),
        build_command(0x15, Transport::Usb, 0x02, &[0x00; 17]),
        build_command(0x15, Transport::Usb, 0x03, &[0x00]),
        set_input_report_mode(Transport::Usb, 0x09),
        set_feature_mask(Transport::Usb, FEATURE_MASK_FULL),
        enable_features(Transport::Usb, FEATURE_MASK_FULL),
        enable_haptics(Transport::Usb),
    ]
}

// Skip 0x15 pairing commits on BLE to keep console pairing intact.
pub fn ble_init_packets(player: u8) -> Vec<Vec<u8>> {
    vec![
        set_input_report_mode(Transport::Ble, 0x09),
        set_feature_mask(Transport::Ble, FEATURE_MASK_FULL),
        enable_haptics(Transport::Ble),
        set_player_leds(Transport::Ble, player),
        enable_features(Transport::Ble, FEATURE_MASK_FULL),
    ]
}

pub fn set_feature_mask(transport: Transport, mask: u8) -> Vec<u8> {
    build_command(0x0c, transport, 0x02, &[mask, 0, 0, 0])
}

pub fn enable_features(transport: Transport, mask: u8) -> Vec<u8> {
    build_command(0x0c, transport, 0x04, &[mask, 0, 0, 0])
}

pub fn set_input_report_mode(transport: Transport, report_id: u8) -> Vec<u8> {
    build_command(0x03, transport, 0x0a, &[report_id, 0x00, 0x00, 0x00])
}

pub fn enable_haptics(transport: Transport) -> Vec<u8> {
    build_command(0x0a, transport, 0x02, &[0x03, 0x00, 0x00, 0x00])
}

pub fn player_led_mask(player: u8) -> u8 {
    match player {
        1 => 0x01,
        2 => 0x02,
        3 => 0x04,
        4 => 0x08,
        _ => 0x01,
    }
}

pub fn set_player_leds(transport: Transport, player: u8) -> Vec<u8> {
    let payload = [player_led_mask(player), 0, 0, 0, 0, 0, 0, 0];
    build_command(0x09, transport, 0x07, &payload)
}

pub fn spi_read_command(transport: Transport, addr: u32, size: u8) -> Vec<u8> {
    let a = addr.to_le_bytes();
    let payload = [size, 0x7e, 0x00, 0x00, a[0], a[1], a[2], a[3]];
    build_command(0x02, transport, 0x04, &payload)
}

pub fn parse_spi_response(resp: &[u8], expected_size: usize) -> Option<&[u8]> {
    if resp.len() < 8 + expected_size {
        return None;
    }
    if resp[0] != 0x02 || resp[1] != 0x01 || resp[3] != 0x04 {
        return None;
    }
    let payload = &resp[8..];
    if payload.len() >= 8 + expected_size {
        return Some(&payload[8..8 + expected_size]);
    }
    payload.get(..expected_size)
}

fn usb_pairing_mask() -> [u8; 14] {
    let mut out = [0xff; 14];
    out[0] = 0x00;
    out[1] = 0x02;
    out
}
