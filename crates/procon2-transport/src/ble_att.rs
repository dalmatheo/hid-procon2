use procon2_protocol::{
    BLE_CMD_NOTIFY_UUID, BLE_CMD_WRITE_UUID, BLE_INPUT_NOTIFY_UUID, BLE_PROCON2_INPUT_UUID,
    BLE_PROCON2_OUTPUT_UUID, BLE_RUMBLE_CMD_UUID, BLE_RUMBLE_WRITE_UUID,
};

pub const ATT_OP_ERROR: u8 = 0x01;
pub const ATT_OP_MTU_REQ: u8 = 0x02;
pub const ATT_OP_MTU_RSP: u8 = 0x03;
pub const ATT_OP_FIND_INFO_REQ: u8 = 0x04;
pub const ATT_OP_FIND_INFO_RSP: u8 = 0x05;
pub const ATT_OP_READ_BY_TYPE_REQ: u8 = 0x08;
pub const ATT_OP_READ_BY_TYPE_RSP: u8 = 0x09;
pub const ATT_OP_WRITE_REQ: u8 = 0x12;
pub const ATT_OP_WRITE_RSP: u8 = 0x13;
pub const ATT_OP_NOTIFY: u8 = 0x1b;
pub const ATT_OP_WRITE_CMD: u8 = 0x52;

pub const DEFAULT_INPUT_HANDLE: u16 = 0x000e;
pub const DEFAULT_RUMBLE_HANDLE: u16 = 0x0012;
pub const DEFAULT_CMD_WRITE_HANDLE: u16 = 0x0014;
pub const DEFAULT_CMD_NOTIFY_HANDLE: u16 = 0x001a;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttChar {
    pub decl_handle: u16,
    pub value_handle: u16,
    pub props: u8,
    pub uuid: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttHandles {
    pub input: u16,
    pub cmd_write: u16,
    pub cmd_notify: u16,
    pub rumble: u16,
}

impl Default for AttHandles {
    fn default() -> Self {
        Self {
            input: DEFAULT_INPUT_HANDLE,
            cmd_write: DEFAULT_CMD_WRITE_HANDLE,
            cmd_notify: DEFAULT_CMD_NOTIFY_HANDLE,
            rumble: DEFAULT_RUMBLE_HANDLE,
        }
    }
}

pub fn parse_mac_le(addr: &str) -> Option<[u8; 6]> {
    let mut parts = addr.trim().split([':', '-']);
    let mut out = [0u8; 6];
    for idx in (0..6).rev() {
        out[idx] = u8::from_str_radix(parts.next()?, 16).ok()?;
    }
    parts.next().is_none().then_some(out)
}

pub fn encode_mtu_req(mtu: u16) -> [u8; 3] {
    let b = mtu.to_le_bytes();
    [ATT_OP_MTU_REQ, b[0], b[1]]
}

pub fn encode_read_by_type(start: u16, end: u16, uuid16: u16) -> [u8; 7] {
    let s = start.to_le_bytes();
    let e = end.to_le_bytes();
    let u = uuid16.to_le_bytes();
    [ATT_OP_READ_BY_TYPE_REQ, s[0], s[1], e[0], e[1], u[0], u[1]]
}

pub fn encode_find_info(start: u16, end: u16) -> [u8; 5] {
    let s = start.to_le_bytes();
    let e = end.to_le_bytes();
    [ATT_OP_FIND_INFO_REQ, s[0], s[1], e[0], e[1]]
}

pub fn encode_write_req(handle: u16, value: &[u8]) -> Vec<u8> {
    encode_write(ATT_OP_WRITE_REQ, handle, value)
}

pub fn encode_write_cmd(handle: u16, value: &[u8]) -> Vec<u8> {
    encode_write(ATT_OP_WRITE_CMD, handle, value)
}

pub fn encode_write_cmd_into(handle: u16, value: &[u8], out: &mut [u8]) -> Option<usize> {
    let total = 3 + value.len();
    if out.len() < total {
        return None;
    }
    let h = handle.to_le_bytes();
    out[0] = ATT_OP_WRITE_CMD;
    out[1] = h[0];
    out[2] = h[1];
    out[3..total].copy_from_slice(value);
    Some(total)
}

fn encode_write(op: u8, handle: u16, value: &[u8]) -> Vec<u8> {
    let h = handle.to_le_bytes();
    let mut out = Vec::with_capacity(3 + value.len());
    out.extend_from_slice(&[op, h[0], h[1]]);
    out.extend_from_slice(value);
    out
}

pub fn parse_read_by_type_chars(pdu: &[u8]) -> Vec<AttChar> {
    if pdu.len() < 2 || pdu[0] != ATT_OP_READ_BY_TYPE_RSP {
        return Vec::new();
    }
    let entry_len = usize::from(pdu[1]);
    if entry_len != 7 && entry_len != 21 {
        return Vec::new();
    }
    pdu[2..]
        .chunks_exact(entry_len)
        .map(|chunk| {
            let uuid = if entry_len == 7 {
                let u = u16::from_le_bytes([chunk[5], chunk[6]]);
                format!("0000{u:04x}-0000-1000-8000-00805f9b34fb")
            } else {
                format_uuid128_le(&chunk[5..21])
            };
            AttChar {
                decl_handle: u16::from_le_bytes([chunk[0], chunk[1]]),
                props: chunk[2],
                value_handle: u16::from_le_bytes([chunk[3], chunk[4]]),
                uuid,
            }
        })
        .collect()
}

pub fn format_uuid128_le(le: &[u8]) -> String {
    let mut be = [0u8; 16];
    for (i, b) in le.iter().take(16).enumerate() {
        be[15 - i] = *b;
    }
    let h: String = be.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

pub fn parse_find_info_cccd(pdu: &[u8]) -> Option<u16> {
    if pdu.len() < 6 || pdu[0] != ATT_OP_FIND_INFO_RSP || pdu[1] != 0x01 {
        return None;
    }
    pdu[2..].as_chunks::<4>().0.iter().find_map(|e| {
        let uuid = u16::from_le_bytes([e[2], e[3]]);
        (uuid == 0x2902).then(|| u16::from_le_bytes([e[0], e[1]]))
    })
}

pub fn parse_notification(pdu: &[u8]) -> Option<(u16, &[u8])> {
    if pdu.len() < 3 || pdu[0] != ATT_OP_NOTIFY {
        return None;
    }
    Some((u16::from_le_bytes([pdu[1], pdu[2]]), &pdu[3..]))
}

pub fn select_att_handles(chars: &[AttChar]) -> AttHandles {
    let input = select_input_handle(chars).unwrap_or(DEFAULT_INPUT_HANDLE);
    let cmd_write = find_handle(chars, BLE_CMD_WRITE_UUID).unwrap_or(DEFAULT_CMD_WRITE_HANDLE);
    let cmd_notify = find_handle(chars, BLE_CMD_NOTIFY_UUID).unwrap_or(DEFAULT_CMD_NOTIFY_HANDLE);
    let rumble = [
        BLE_PROCON2_OUTPUT_UUID,
        BLE_RUMBLE_CMD_UUID,
        BLE_RUMBLE_WRITE_UUID,
    ]
    .iter()
    .find_map(|u| find_handle(chars, u))
    .unwrap_or(DEFAULT_RUMBLE_HANDLE);
    AttHandles {
        input,
        cmd_write,
        cmd_notify,
        rumble,
    }
}

fn find_handle(chars: &[AttChar], uuid: &str) -> Option<u16> {
    chars
        .iter()
        .find(|c| c.uuid.eq_ignore_ascii_case(uuid))
        .map(|c| c.value_handle)
}

fn select_input_handle(chars: &[AttChar]) -> Option<u16> {
    let excluded = [
        BLE_CMD_NOTIFY_UUID,
        BLE_INPUT_NOTIFY_UUID,
        BLE_RUMBLE_WRITE_UUID,
        BLE_RUMBLE_CMD_UUID,
    ];
    let is_notify = |c: &&AttChar| c.props & 0x10 != 0;
    chars
        .iter()
        .find(|c| c.uuid.eq_ignore_ascii_case(BLE_PROCON2_INPUT_UUID) && is_notify(c))
        .or_else(|| {
            chars.iter().find(|c| {
                is_notify(c)
                    && c.uuid.starts_with("ab7de9be-")
                    && !excluded.iter().any(|e| c.uuid.eq_ignore_ascii_case(e))
            })
        })
        .or_else(|| {
            chars
                .iter()
                .find(|c| c.uuid.eq_ignore_ascii_case(BLE_INPUT_NOTIFY_UUID))
        })
        .map(|c| c.value_handle)
}
