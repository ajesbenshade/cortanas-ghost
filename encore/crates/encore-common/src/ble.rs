//! Host-testable BLE provisioning v1 framing and ATT/GATT server.
//!
//! UUIDs are `C047A4A0-0001-4C7A-9B1E-5E6D7C8F9A01` (service), and
//! `...0002...` STATUS, `...0003...` WIFI_SCAN, `...0004...` WIFI_PROVISION,
//! `...0005...` PROVISION_RESULT characteristics. STATUS, WIFI_SCAN, and
//! PROVISION_RESULT each have their own CCCD.
//!
//! Each frame is `[0xC7, message_id, flags_and_sequence, payload...]`.
//! Bit 7 of the third byte is MORE; bits 0-6 are the sequence number, starting
//! at zero and limited to the seven-bit range. MORE is set on every non-final
//! frame; thus at MTU 23 the largest payload is 128 * (20 - 3) = 2176 bytes.
//! frame length is at most ATT MTU minus 3, and complete messages are capped at
//! 4096 bytes. The seven-bit sequence bounds any outgoing message to 128
//! fragments at the negotiated MTU (2176 payload bytes at MTU 23). Input frame
//! streams are ordered and partial assemblies expire 10 seconds after frame 0.
//!
//! `AttServer::handle_pdu` handles ATT requests/commands and returns response
//! PDUs synchronously. Completed writes and CCCD changes are collected by
//! `take_events`; this keeps the module usable on hosts without a BLE stack.
//! Configure readable values with `set_read_value`, and use `notify` to build
//! framed notification PDUs.

use std::fmt;
use std::time::{Duration, Instant};

pub const SERVICE_UUID: [u8; 16] = [
    0xc0, 0x47, 0xa4, 0xa0, 0x00, 0x01, 0x4c, 0x7a, 0x9b, 0x1e, 0x5e, 0x6d, 0x7c, 0x8f, 0x9a, 0x01,
];
pub const STATUS_UUID: [u8; 16] = [
    0xc0, 0x47, 0xa4, 0xa0, 0x00, 0x02, 0x4c, 0x7a, 0x9b, 0x1e, 0x5e, 0x6d, 0x7c, 0x8f, 0x9a, 0x01,
];
pub const WIFI_SCAN_UUID: [u8; 16] = [
    0xc0, 0x47, 0xa4, 0xa0, 0x00, 0x03, 0x4c, 0x7a, 0x9b, 0x1e, 0x5e, 0x6d, 0x7c, 0x8f, 0x9a, 0x01,
];
pub const WIFI_PROVISION_UUID: [u8; 16] = [
    0xc0, 0x47, 0xa4, 0xa0, 0x00, 0x04, 0x4c, 0x7a, 0x9b, 0x1e, 0x5e, 0x6d, 0x7c, 0x8f, 0x9a, 0x01,
];
pub const PROVISION_RESULT_UUID: [u8; 16] = [
    0xc0, 0x47, 0xa4, 0xa0, 0x00, 0x05, 0x4c, 0x7a, 0x9b, 0x1e, 0x5e, 0x6d, 0x7c, 0x8f, 0x9a, 0x01,
];

pub const HANDLE_SERVICE: u16 = 1;
pub const HANDLE_STATUS_DECLARATION: u16 = 2;
pub const HANDLE_STATUS_VALUE: u16 = 3;
pub const HANDLE_STATUS_CCCD: u16 = 4;
pub const HANDLE_WIFI_SCAN_DECLARATION: u16 = 5;
pub const HANDLE_WIFI_SCAN_VALUE: u16 = 6;
pub const HANDLE_WIFI_SCAN_CCCD: u16 = 7;
pub const HANDLE_WIFI_PROVISION_DECLARATION: u16 = 8;
pub const HANDLE_WIFI_PROVISION_VALUE: u16 = 9;
pub const HANDLE_PROVISION_RESULT_DECLARATION: u16 = 10;
pub const HANDLE_PROVISION_RESULT_VALUE: u16 = 11;
pub const HANDLE_PROVISION_RESULT_CCCD: u16 = 12;

pub const FRAME_HEADER_LEN: usize = 3;
pub const MAX_MESSAGE_LEN: usize = 4096;
pub const REASSEMBLY_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_MTU: usize = 517;
const DEFAULT_MTU: usize = 23;
const MAX_READ_VALUE_LEN: usize = MAX_MESSAGE_LEN;
const MAX_PREPARED_WRITE_LEN: usize = MAX_MESSAGE_LEN;
const FRAME_MAGIC: u8 = 0xc7;
const MORE_FLAG: u8 = 0x80;
const SEQUENCE_MASK: u8 = 0x7f;
const PROPERTY_READ: u8 = 0x02;
const PROPERTY_WRITE_WITHOUT_RESPONSE: u8 = 0x04;
const PROPERTY_WRITE: u8 = 0x08;
const PROPERTY_NOTIFY: u8 = 0x10;

pub mod att {
    pub const ERROR_RSP: u8 = 0x01;
    pub const EXCHANGE_MTU_REQ: u8 = 0x02;
    pub const EXCHANGE_MTU_RSP: u8 = 0x03;
    pub const FIND_INFORMATION_REQ: u8 = 0x04;
    pub const FIND_INFORMATION_RSP: u8 = 0x05;
    pub const FIND_BY_TYPE_VALUE_REQ: u8 = 0x06;
    pub const FIND_BY_TYPE_VALUE_RSP: u8 = 0x07;
    pub const READ_BY_TYPE_REQ: u8 = 0x08;
    pub const READ_BY_TYPE_RSP: u8 = 0x09;
    pub const READ_REQ: u8 = 0x0a;
    pub const READ_RSP: u8 = 0x0b;
    pub const READ_BLOB_REQ: u8 = 0x0c;
    pub const READ_BLOB_RSP: u8 = 0x0d;
    pub const READ_BY_GROUP_TYPE_REQ: u8 = 0x10;
    pub const READ_BY_GROUP_TYPE_RSP: u8 = 0x11;
    pub const WRITE_REQ: u8 = 0x12;
    pub const WRITE_RSP: u8 = 0x13;
    pub const PREPARE_WRITE_REQ: u8 = 0x16;
    pub const PREPARE_WRITE_RSP: u8 = 0x17;
    pub const EXECUTE_WRITE_REQ: u8 = 0x18;
    pub const EXECUTE_WRITE_RSP: u8 = 0x19;
    pub const HANDLE_VALUE_NOTIFICATION: u8 = 0x1b;
    pub const HANDLE_VALUE_CONFIRMATION: u8 = 0x1e;
    pub const WRITE_COMMAND: u8 = 0x52;

    pub const INVALID_HANDLE: u8 = 0x01;
    pub const READ_NOT_PERMITTED: u8 = 0x02;
    pub const WRITE_NOT_PERMITTED: u8 = 0x03;
    pub const INVALID_PDU: u8 = 0x04;
    pub const REQUEST_NOT_SUPPORTED: u8 = 0x06;
    pub const INVALID_OFFSET: u8 = 0x07;
    pub const PREPARE_QUEUE_FULL: u8 = 0x09;
    pub const ATTRIBUTE_NOT_FOUND: u8 = 0x0a;
    pub const ATTRIBUTE_NOT_LONG: u8 = 0x0b;
    pub const INVALID_VALUE_LENGTH: u8 = 0x0d;
    pub const UNLIKELY_ERROR: u8 = 0x0e;
    pub const INSUFFICIENT_RESOURCES: u8 = 0x11;
    pub const UNSUPPORTED_GROUP_TYPE: u8 = 0x10;

    pub const PRIMARY_SERVICE: u16 = 0x2800;
    pub const CHARACTERISTIC: u16 = 0x2803;
    pub const CCCD: u16 = 0x2902;
}

const UUID_PRIMARY_SERVICE: [u8; 2] = [0x00, 0x28];
const UUID_CHARACTERISTIC: [u8; 2] = [0x03, 0x28];
const UUID_CCCD: [u8; 2] = [0x02, 0x29];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Characteristic {
    Status,
    WifiScan,
    WifiProvision,
    ProvisionResult,
}

impl Characteristic {
    pub const fn uuid(self) -> &'static [u8; 16] {
        match self {
            Self::Status => &STATUS_UUID,
            Self::WifiScan => &WIFI_SCAN_UUID,
            Self::WifiProvision => &WIFI_PROVISION_UUID,
            Self::ProvisionResult => &PROVISION_RESULT_UUID,
        }
    }

    pub const fn value_handle(self) -> u16 {
        match self {
            Self::Status => HANDLE_STATUS_VALUE,
            Self::WifiScan => HANDLE_WIFI_SCAN_VALUE,
            Self::WifiProvision => HANDLE_WIFI_PROVISION_VALUE,
            Self::ProvisionResult => HANDLE_PROVISION_RESULT_VALUE,
        }
    }

    const fn cccd_handle(self) -> Option<u16> {
        match self {
            Self::Status => Some(HANDLE_STATUS_CCCD),
            Self::WifiScan => Some(HANDLE_WIFI_SCAN_CCCD),
            Self::WifiProvision => None,
            Self::ProvisionResult => Some(HANDLE_PROVISION_RESULT_CCCD),
        }
    }

    const fn read_index(self) -> usize {
        match self {
            Self::Status => 0,
            Self::WifiScan => 1,
            Self::ProvisionResult => 2,
            Self::WifiProvision => 3,
        }
    }

    const fn notification_index(self) -> usize {
        self.read_index()
    }

    fn from_value_handle(handle: u16) -> Option<Self> {
        match handle {
            HANDLE_STATUS_VALUE => Some(Self::Status),
            HANDLE_WIFI_SCAN_VALUE => Some(Self::WifiScan),
            HANDLE_WIFI_PROVISION_VALUE => Some(Self::WifiProvision),
            HANDLE_PROVISION_RESULT_VALUE => Some(Self::ProvisionResult),
            _ => None,
        }
    }

    fn from_cccd_handle(handle: u16) -> Option<Self> {
        match handle {
            HANDLE_STATUS_CCCD => Some(Self::Status),
            HANDLE_WIFI_SCAN_CCCD => Some(Self::WifiScan),
            HANDLE_PROVISION_RESULT_CCCD => Some(Self::ProvisionResult),
            _ => None,
        }
    }

    const fn properties(self) -> u8 {
        match self {
            Self::Status | Self::ProvisionResult => PROPERTY_READ | PROPERTY_NOTIFY,
            Self::WifiScan => {
                PROPERTY_READ | PROPERTY_WRITE | PROPERTY_WRITE_WITHOUT_RESPONSE | PROPERTY_NOTIFY
            }
            Self::WifiProvision => PROPERTY_WRITE | PROPERTY_WRITE_WITHOUT_RESPONSE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    TooShort,
    BadMagic,
    MessageTooLarge,
    FragmentTooLarge,
    InvalidSequence { expected: u8, got: u8 },
    UnexpectedMessage { expected: u8, got: u8 },
    ReassemblyTimedOut,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for FrameError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub message_id: u8,
    pub more: bool,
    pub sequence: u8,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn encode(&self) -> Result<Vec<u8>, FrameError> {
        if self.sequence > SEQUENCE_MASK {
            return Err(FrameError::InvalidSequence {
                expected: SEQUENCE_MASK,
                got: self.sequence,
            });
        }
        let mut bytes = Vec::with_capacity(FRAME_HEADER_LEN + self.payload.len());
        bytes.push(FRAME_MAGIC);
        bytes.push(self.message_id);
        bytes.push(self.sequence | if self.more { MORE_FLAG } else { 0 });
        bytes.extend_from_slice(&self.payload);
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, FrameError> {
        if bytes.len() < FRAME_HEADER_LEN {
            return Err(FrameError::TooShort);
        }
        if bytes[0] != FRAME_MAGIC {
            return Err(FrameError::BadMagic);
        }
        Ok(Self {
            message_id: bytes[1],
            more: bytes[2] & MORE_FLAG != 0,
            sequence: bytes[2] & SEQUENCE_MASK,
            payload: bytes[FRAME_HEADER_LEN..].to_vec(),
        })
    }
}

/// Split a message into frames. `max_frame_len` includes the 3-byte header.
pub fn encode_message(
    message_id: u8,
    payload: &[u8],
    max_frame_len: usize,
) -> Result<Vec<Vec<u8>>, FrameError> {
    if payload.len() > MAX_MESSAGE_LEN {
        return Err(FrameError::MessageTooLarge);
    }
    if max_frame_len < FRAME_HEADER_LEN {
        return Err(FrameError::FragmentTooLarge);
    }
    let payload_per_frame = max_frame_len - FRAME_HEADER_LEN;
    if payload_per_frame == 0 && !payload.is_empty() {
        return Err(FrameError::FragmentTooLarge);
    }
    let fragments: Vec<&[u8]> = if payload.is_empty() {
        vec![&[]]
    } else {
        payload.chunks(payload_per_frame).collect()
    };
    if fragments.len() > (SEQUENCE_MASK as usize + 1) {
        return Err(FrameError::MessageTooLarge);
    }
    fragments
        .iter()
        .enumerate()
        .map(|(index, fragment)| {
            Frame {
                message_id,
                more: index + 1 < fragments.len(),
                sequence: index as u8,
                payload: fragment.to_vec(),
            }
            .encode()
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReassembledMessage {
    pub message_id: u8,
    pub payload: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct Reassembler {
    assembly: Option<Assembly>,
}

#[derive(Debug)]
struct Assembly {
    message_id: u8,
    next_sequence: u8,
    payload: Vec<u8>,
    started_at: Instant,
}

impl Reassembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<Option<ReassembledMessage>, FrameError> {
        self.push_at(bytes, Instant::now())
    }

    /// Injectable clock variant for deterministic timeout tests and host callers.
    pub fn push_at(
        &mut self,
        bytes: &[u8],
        now: Instant,
    ) -> Result<Option<ReassembledMessage>, FrameError> {
        let frame = Frame::decode(bytes)?;
        if let Some(assembly) = self.assembly.as_ref() {
            if now.saturating_duration_since(assembly.started_at) >= REASSEMBLY_TIMEOUT {
                self.assembly = None;
                if frame.sequence != 0 {
                    return Err(FrameError::ReassemblyTimedOut);
                }
            }
        }
        if frame.sequence == 0 && self.assembly.is_some() {
            self.assembly = None;
        }
        if self.assembly.is_none() {
            if frame.sequence != 0 {
                return Err(FrameError::InvalidSequence {
                    expected: 0,
                    got: frame.sequence,
                });
            }
            if frame.payload.len() > MAX_MESSAGE_LEN {
                return Err(FrameError::MessageTooLarge);
            }
            if !frame.more {
                return Ok(Some(ReassembledMessage {
                    message_id: frame.message_id,
                    payload: frame.payload,
                }));
            }
            self.assembly = Some(Assembly {
                message_id: frame.message_id,
                next_sequence: 1,
                payload: frame.payload,
                started_at: now,
            });
            return Ok(None);
        }

        let assembly = self.assembly.as_mut().expect("assembly checked above");
        if frame.message_id != assembly.message_id {
            let expected = assembly.message_id;
            self.assembly = None;
            return Err(FrameError::UnexpectedMessage {
                expected,
                got: frame.message_id,
            });
        }
        if frame.sequence != assembly.next_sequence {
            let expected = assembly.next_sequence;
            self.assembly = None;
            return Err(FrameError::InvalidSequence {
                expected,
                got: frame.sequence,
            });
        }
        if assembly.payload.len().saturating_add(frame.payload.len()) > MAX_MESSAGE_LEN {
            self.assembly = None;
            return Err(FrameError::MessageTooLarge);
        }
        if assembly.next_sequence == SEQUENCE_MASK && frame.more {
            self.assembly = None;
            return Err(FrameError::MessageTooLarge);
        }
        assembly.payload.extend_from_slice(&frame.payload);
        assembly.next_sequence += 1;
        if frame.more {
            return Ok(None);
        }
        let assembly = self.assembly.take().expect("assembly remains present");
        Ok(Some(ReassembledMessage {
            message_id: assembly.message_id,
            payload: assembly.payload,
        }))
    }

    pub fn reset(&mut self) {
        self.assembly = None;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttEvent {
    Write {
        characteristic: Characteristic,
        message_id: u8,
        payload: Vec<u8>,
    },
    NotificationsEnabled {
        characteristic: Characteristic,
        enabled: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttError {
    NotReadable,
    ValueTooLong,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyError {
    NotificationsDisabled,
    NotNotifiable,
    Frame(FrameError),
}

#[derive(Debug)]
pub struct AttServer {
    mtu: usize,
    read_values: [Vec<u8>; 3],
    read_message_ids: [u8; 3],
    read_cursors: [usize; 3],
    last_read_frame: Option<(u16, Vec<u8>)>,
    notifications_enabled: [bool; 3],
    reassemblers: [Reassembler; 2],
    events: Vec<AttEvent>,
    prepared: Option<(u16, Vec<u8>)>,
}

impl Default for AttServer {
    fn default() -> Self {
        Self::new()
    }
}

impl AttServer {
    pub fn new() -> Self {
        Self {
            mtu: DEFAULT_MTU,
            read_values: [Vec::new(), Vec::new(), Vec::new()],
            read_message_ids: [0; 3],
            read_cursors: [0; 3],
            last_read_frame: None,
            notifications_enabled: [false; 3],
            reassemblers: [Reassembler::new(), Reassembler::new()],
            events: Vec::new(),
            prepared: None,
        }
    }

    pub fn mtu(&self) -> usize {
        self.mtu
    }

    pub fn notifications_enabled(&self, characteristic: Characteristic) -> bool {
        self.notifications_enabled[characteristic.notification_index()]
    }

    pub fn set_read_value(
        &mut self,
        characteristic: Characteristic,
        value: impl AsRef<[u8]>,
    ) -> Result<(), AttError> {
        self.set_read_message(characteristic, 0, value)
    }

    /// Configure an opaque readable payload and its framed message id.
    pub fn set_read_message(
        &mut self,
        characteristic: Characteristic,
        message_id: u8,
        value: impl AsRef<[u8]>,
    ) -> Result<(), AttError> {
        let Some(index) = (match characteristic {
            Characteristic::Status => Some(0),
            Characteristic::WifiScan => Some(1),
            Characteristic::ProvisionResult => Some(2),
            Characteristic::WifiProvision => None,
        }) else {
            return Err(AttError::NotReadable);
        };
        let value = value.as_ref();
        if value.len() > MAX_READ_VALUE_LEN {
            return Err(AttError::ValueTooLong);
        }
        self.read_values[index].clear();
        self.read_values[index].extend_from_slice(value);
        self.read_message_ids[index] = message_id;
        self.read_cursors[index] = 0;
        self.last_read_frame = None;
        Ok(())
    }

    pub fn take_events(&mut self) -> Vec<AttEvent> {
        std::mem::take(&mut self.events)
    }

    /// Frame one outbound message and return one ATT notification PDU per frame.
    pub fn notify(
        &mut self,
        characteristic: Characteristic,
        message_id: u8,
        payload: &[u8],
    ) -> Result<Vec<Vec<u8>>, NotifyError> {
        if characteristic.cccd_handle().is_none() {
            return Err(NotifyError::NotNotifiable);
        }
        if !self.notifications_enabled(characteristic) {
            return Err(NotifyError::NotificationsDisabled);
        }
        let frames =
            encode_message(message_id, payload, self.mtu - 3).map_err(NotifyError::Frame)?;
        Ok(frames
            .into_iter()
            .map(|frame| {
                let mut pdu = Vec::with_capacity(frame.len() + 3);
                pdu.push(att::HANDLE_VALUE_NOTIFICATION);
                pdu.extend_from_slice(&characteristic.value_handle().to_le_bytes());
                pdu.extend_from_slice(&frame);
                pdu
            })
            .collect())
    }

    /// Process an inbound ATT PDU. Returns a response, or `None` for commands.
    pub fn handle_pdu(&mut self, pdu: &[u8]) -> Option<Vec<u8>> {
        let opcode = *pdu.first()?;
        if pdu.len() > self.mtu {
            if opcode == att::WRITE_COMMAND {
                return None;
            }
            return Some(error_response(opcode, 0, att::INVALID_PDU));
        }
        let response = match opcode {
            att::EXCHANGE_MTU_REQ => self.exchange_mtu(pdu),
            att::FIND_INFORMATION_REQ => self.find_information(pdu),
            att::FIND_BY_TYPE_VALUE_REQ => self.find_by_type_value(pdu),
            att::READ_BY_TYPE_REQ => self.read_by_type(pdu),
            att::READ_REQ => self.read(pdu, false),
            att::READ_BLOB_REQ => self.read(pdu, true),
            att::READ_BY_GROUP_TYPE_REQ => self.read_by_group_type(pdu),
            att::WRITE_REQ => self.write_request(pdu),
            att::WRITE_COMMAND => {
                self.write_command(pdu);
                return None;
            }
            att::PREPARE_WRITE_REQ => self.prepare_write(pdu),
            att::EXECUTE_WRITE_REQ => self.execute_write(pdu),
            att::HANDLE_VALUE_CONFIRMATION => return None,
            _ => Some(error_response(opcode, 0, att::REQUEST_NOT_SUPPORTED)),
        };
        response.map(|bytes| truncate_to_mtu(bytes, self.mtu))
    }

    fn exchange_mtu(&mut self, pdu: &[u8]) -> Option<Vec<u8>> {
        if pdu.len() != 3 {
            return Some(error_response(att::EXCHANGE_MTU_REQ, 0, att::INVALID_PDU));
        }
        let peer_mtu = read_u16(&pdu[1..3]) as usize;
        if peer_mtu < DEFAULT_MTU {
            return Some(error_response(att::EXCHANGE_MTU_REQ, 0, att::INVALID_PDU));
        }
        self.mtu = peer_mtu.min(MAX_MTU);
        let mut rsp = vec![att::EXCHANGE_MTU_RSP];
        rsp.extend_from_slice(&(MAX_MTU as u16).to_le_bytes());
        Some(rsp)
    }

    fn find_information(&self, pdu: &[u8]) -> Option<Vec<u8>> {
        if pdu.len() != 5 {
            return Some(error_response(
                att::FIND_INFORMATION_REQ,
                0,
                att::INVALID_PDU,
            ));
        }
        let (start, end) = match handle_range(pdu, att::FIND_INFORMATION_REQ) {
            Ok(range) => range,
            Err(error) => return Some(error),
        };
        let mut entries = Vec::new();
        let mut width = 0;
        for handle in start..=end {
            let Some(uuid) = attribute_uuid(handle) else {
                continue;
            };
            let this_width = uuid.len();
            if width == 0 {
                width = this_width;
            } else if width != this_width {
                break;
            }
            entries.extend_from_slice(&handle.to_le_bytes());
            if this_width == 2 {
                entries.extend_from_slice(uuid);
            } else {
                entries.extend(uuid.iter().rev());
            }
            if entries.len() + 2 + 1 > self.mtu {
                entries.truncate(entries.len() - 2 - this_width);
                break;
            }
        }
        if entries.is_empty() {
            return Some(error_response(
                att::FIND_INFORMATION_REQ,
                start,
                att::ATTRIBUTE_NOT_FOUND,
            ));
        }
        let mut rsp = vec![
            att::FIND_INFORMATION_RSP,
            if width == 2 { 0x01 } else { 0x02 },
        ];
        rsp.extend(entries);
        Some(rsp)
    }

    fn find_by_type_value(&self, pdu: &[u8]) -> Option<Vec<u8>> {
        if pdu.len() < 7 {
            return Some(error_response(
                att::FIND_BY_TYPE_VALUE_REQ,
                0,
                att::INVALID_PDU,
            ));
        }
        let (start, end) = match handle_range(pdu, att::FIND_BY_TYPE_VALUE_REQ) {
            Ok(range) => range,
            Err(error) => return Some(error),
        };
        let matches_service = read_u16(&pdu[5..7]) == att::PRIMARY_SERVICE
            && pdu[7..] == SERVICE_UUID.iter().rev().copied().collect::<Vec<_>>();
        if matches_service && start <= HANDLE_SERVICE && end >= HANDLE_SERVICE {
            let mut rsp = vec![att::FIND_BY_TYPE_VALUE_RSP];
            rsp.extend_from_slice(&HANDLE_SERVICE.to_le_bytes());
            rsp.extend_from_slice(&HANDLE_PROVISION_RESULT_CCCD.to_le_bytes());
            return Some(rsp);
        }
        Some(error_response(
            att::FIND_BY_TYPE_VALUE_REQ,
            start,
            att::ATTRIBUTE_NOT_FOUND,
        ))
    }

    fn read_by_type(&self, pdu: &[u8]) -> Option<Vec<u8>> {
        if pdu.len() != 7 && pdu.len() != 21 {
            return Some(error_response(att::READ_BY_TYPE_REQ, 0, att::INVALID_PDU));
        }
        let (start, end) = match handle_range(pdu, att::READ_BY_TYPE_REQ) {
            Ok(range) => range,
            Err(error) => return Some(error),
        };
        let requested_uuid = if pdu.len() == 7 {
            read_u16(&pdu[5..7]).to_le_bytes().to_vec()
        } else {
            pdu[5..21].iter().rev().copied().collect()
        };
        let mut entries = Vec::new();
        let mut entry_size = None;
        for handle in start..=end {
            let Some(uuid) = attribute_uuid(handle) else {
                continue;
            };
            if uuid != requested_uuid.as_slice() {
                continue;
            }
            let Some(value) = self.static_attribute_value(handle) else {
                continue;
            };
            let mut entry = handle.to_le_bytes().to_vec();
            entry.extend(value);
            if entry_size.is_some_and(|size| size != entry.len()) {
                break;
            }
            entry_size = Some(entry.len());
            if entries.len() + entry.len() + 2 > self.mtu {
                break;
            }
            entries.extend(entry);
        }
        if entries.is_empty() {
            return Some(error_response(
                att::READ_BY_TYPE_REQ,
                start,
                att::ATTRIBUTE_NOT_FOUND,
            ));
        }
        let mut rsp = vec![att::READ_BY_TYPE_RSP, entry_size.unwrap() as u8];
        rsp.extend(entries);
        Some(rsp)
    }

    fn read_by_group_type(&self, pdu: &[u8]) -> Option<Vec<u8>> {
        if pdu.len() != 7 && pdu.len() != 21 {
            return Some(error_response(
                att::READ_BY_GROUP_TYPE_REQ,
                0,
                att::INVALID_PDU,
            ));
        }
        let (start, end) = match handle_range(pdu, att::READ_BY_GROUP_TYPE_REQ) {
            Ok(range) => range,
            Err(error) => return Some(error),
        };
        if pdu.len() != 7 || read_u16(&pdu[5..7]) != att::PRIMARY_SERVICE {
            return Some(error_response(
                att::READ_BY_GROUP_TYPE_REQ,
                start,
                att::UNSUPPORTED_GROUP_TYPE,
            ));
        }
        if start > HANDLE_SERVICE || end < HANDLE_SERVICE {
            return Some(error_response(
                att::READ_BY_GROUP_TYPE_REQ,
                start,
                att::ATTRIBUTE_NOT_FOUND,
            ));
        }
        let mut rsp = vec![att::READ_BY_GROUP_TYPE_RSP, 20];
        rsp.extend_from_slice(&HANDLE_SERVICE.to_le_bytes());
        rsp.extend_from_slice(&HANDLE_PROVISION_RESULT_CCCD.to_le_bytes());
        rsp.extend(SERVICE_UUID.iter().rev());
        Some(rsp)
    }

    fn read(&mut self, pdu: &[u8], blob: bool) -> Option<Vec<u8>> {
        let request_opcode = if blob {
            att::READ_BLOB_REQ
        } else {
            att::READ_REQ
        };
        if pdu.len() != if blob { 5 } else { 3 } {
            return Some(error_response(request_opcode, 0, att::INVALID_PDU));
        }
        let handle = read_u16(&pdu[1..3]);
        let offset = if blob {
            read_u16(&pdu[3..5]) as usize
        } else {
            0
        };
        let value = if blob {
            self.last_read_frame
                .as_ref()
                .filter(|(last_handle, _)| *last_handle == handle)
                .map(|(_, frame)| frame.clone())
                .or_else(|| self.readable_raw_value(handle))
        } else {
            match self.read_value_for_request(handle) {
                Ok(value) => value.or_else(|| self.readable_raw_value(handle)),
                Err(code) => return Some(error_response(request_opcode, handle, code)),
            }
        };
        let Some(value) = value else {
            let code = if attribute_uuid(handle).is_none() {
                att::INVALID_HANDLE
            } else {
                att::READ_NOT_PERMITTED
            };
            return Some(error_response(request_opcode, handle, code));
        };
        if offset > value.len() {
            return Some(error_response(request_opcode, handle, att::INVALID_OFFSET));
        }
        if !blob && value.len() > self.mtu - 1 {
            return Some(error_response(
                request_opcode,
                handle,
                att::ATTRIBUTE_NOT_LONG,
            ));
        }
        let mut rsp = vec![if blob {
            att::READ_BLOB_RSP
        } else {
            att::READ_RSP
        }];
        rsp.extend_from_slice(&value[offset..value.len().min(offset + self.mtu - 1)]);
        Some(rsp)
    }

    fn read_value_for_request(&mut self, handle: u16) -> Result<Option<Vec<u8>>, u8> {
        let Some(characteristic) = Characteristic::from_value_handle(handle) else {
            return Ok(None);
        };
        if characteristic == Characteristic::WifiProvision {
            return Ok(None);
        }
        let index = characteristic.read_index();
        let frames = encode_message(
            self.read_message_ids[index],
            &self.read_values[index],
            self.mtu - 3,
        )
        .map_err(|_| att::INSUFFICIENT_RESOURCES)?;
        let frame_index = self.read_cursors[index] % frames.len();
        let frame = frames[frame_index].clone();
        self.read_cursors[index] = (frame_index + 1) % frames.len();
        self.last_read_frame = Some((handle, frame.clone()));
        Ok(Some(frame))
    }

    fn readable_raw_value(&self, handle: u16) -> Option<Vec<u8>> {
        if let Some(characteristic) = Characteristic::from_cccd_handle(handle) {
            return Some(
                (self.notifications_enabled[characteristic.notification_index()] as u16)
                    .to_le_bytes()
                    .to_vec(),
            );
        }
        match handle {
            HANDLE_SERVICE => Some(SERVICE_UUID.iter().rev().copied().collect()),
            HANDLE_STATUS_DECLARATION
            | HANDLE_WIFI_SCAN_DECLARATION
            | HANDLE_WIFI_PROVISION_DECLARATION
            | HANDLE_PROVISION_RESULT_DECLARATION => {
                let characteristic = characteristic_from_declaration(handle)?;
                Some(characteristic_declaration(characteristic))
            }
            _ => None,
        }
    }

    fn write_request(&mut self, pdu: &[u8]) -> Option<Vec<u8>> {
        if pdu.len() < 3 {
            return Some(error_response(att::WRITE_REQ, 0, att::INVALID_PDU));
        }
        let handle = read_u16(&pdu[1..3]);
        match self.apply_write(handle, &pdu[3..]) {
            Ok(()) => Some(vec![att::WRITE_RSP]),
            Err(code) => Some(error_response(att::WRITE_REQ, handle, code)),
        }
    }

    fn write_command(&mut self, pdu: &[u8]) {
        if pdu.len() >= 3 {
            let handle = read_u16(&pdu[1..3]);
            let _ = self.apply_write(handle, &pdu[3..]);
        }
    }

    fn apply_write(&mut self, handle: u16, value: &[u8]) -> Result<(), u8> {
        if let Some(characteristic) = Characteristic::from_cccd_handle(handle) {
            if value.len() != 2 {
                return Err(att::INVALID_VALUE_LENGTH);
            }
            let configuration = read_u16(value);
            if configuration & !1 != 0 {
                return Err(att::INVALID_VALUE_LENGTH);
            }
            let enabled = configuration == 1;
            let index = characteristic.notification_index();
            if self.notifications_enabled[index] != enabled {
                self.notifications_enabled[index] = enabled;
                self.events.push(AttEvent::NotificationsEnabled {
                    characteristic,
                    enabled,
                });
            }
            return Ok(());
        }
        let Some(characteristic) = Characteristic::from_value_handle(handle) else {
            return Err(if attribute_uuid(handle).is_none() {
                att::INVALID_HANDLE
            } else {
                att::WRITE_NOT_PERMITTED
            });
        };
        let reassembler_index = match characteristic {
            Characteristic::WifiScan => 0,
            Characteristic::WifiProvision => 1,
            _ => return Err(att::WRITE_NOT_PERMITTED),
        };
        let message = self.reassemblers[reassembler_index]
            .push(value)
            .map_err(|_| att::INVALID_VALUE_LENGTH)?;
        if let Some(message) = message {
            self.events.push(AttEvent::Write {
                characteristic,
                message_id: message.message_id,
                payload: message.payload,
            });
        }
        Ok(())
    }

    fn prepare_write(&mut self, pdu: &[u8]) -> Option<Vec<u8>> {
        if pdu.len() < 5 {
            return Some(error_response(att::PREPARE_WRITE_REQ, 0, att::INVALID_PDU));
        }
        let handle = read_u16(&pdu[1..3]);
        let offset = read_u16(&pdu[3..5]) as usize;
        let chunk = &pdu[5..];
        let writable = Characteristic::from_value_handle(handle)
            .is_some_and(|c| matches!(c, Characteristic::WifiScan | Characteristic::WifiProvision))
            || Characteristic::from_cccd_handle(handle).is_some();
        if !writable {
            return Some(error_response(
                att::PREPARE_WRITE_REQ,
                handle,
                if attribute_uuid(handle).is_none() {
                    att::INVALID_HANDLE
                } else {
                    att::WRITE_NOT_PERMITTED
                },
            ));
        }
        if let Some(characteristic) = Characteristic::from_cccd_handle(handle) {
            if offset != 0 || chunk.len() > 2 || characteristic.cccd_handle() != Some(handle) {
                return Some(error_response(
                    att::PREPARE_WRITE_REQ,
                    handle,
                    att::INVALID_OFFSET,
                ));
            }
        }
        let existing_len = match self.prepared.as_ref() {
            Some((other_handle, _)) if *other_handle != handle => {
                return Some(error_response(
                    att::PREPARE_WRITE_REQ,
                    handle,
                    att::PREPARE_QUEUE_FULL,
                ));
            }
            Some((_, value)) => value.len(),
            None => 0,
        };
        if offset != existing_len {
            return Some(error_response(
                att::PREPARE_WRITE_REQ,
                handle,
                att::INVALID_OFFSET,
            ));
        }
        if existing_len + chunk.len() > MAX_PREPARED_WRITE_LEN {
            return Some(error_response(
                att::PREPARE_WRITE_REQ,
                handle,
                att::PREPARE_QUEUE_FULL,
            ));
        }
        self.prepared
            .get_or_insert((handle, Vec::new()))
            .1
            .extend_from_slice(chunk);
        let mut rsp = vec![att::PREPARE_WRITE_RSP];
        rsp.extend_from_slice(&pdu[1..]);
        Some(truncate_to_mtu(rsp, self.mtu))
    }

    fn execute_write(&mut self, pdu: &[u8]) -> Option<Vec<u8>> {
        if pdu.len() != 2 || pdu[1] > 1 {
            return Some(error_response(att::EXECUTE_WRITE_REQ, 0, att::INVALID_PDU));
        }
        if pdu[1] == 0 {
            self.prepared = None;
            return Some(vec![att::EXECUTE_WRITE_RSP]);
        }
        let Some((handle, value)) = self.prepared.take() else {
            return Some(vec![att::EXECUTE_WRITE_RSP]);
        };
        match self.apply_write(handle, &value) {
            Ok(()) => Some(vec![att::EXECUTE_WRITE_RSP]),
            Err(code) => Some(error_response(att::EXECUTE_WRITE_REQ, handle, code)),
        }
    }

    fn static_attribute_value(&self, handle: u16) -> Option<Vec<u8>> {
        if let Some(characteristic) = Characteristic::from_cccd_handle(handle) {
            return Some(
                (self.notifications_enabled[characteristic.notification_index()] as u16)
                    .to_le_bytes()
                    .to_vec(),
            );
        }
        match handle {
            HANDLE_SERVICE => Some(SERVICE_UUID.iter().rev().copied().collect()),
            HANDLE_STATUS_DECLARATION
            | HANDLE_WIFI_SCAN_DECLARATION
            | HANDLE_WIFI_PROVISION_DECLARATION
            | HANDLE_PROVISION_RESULT_DECLARATION => Some(characteristic_declaration(
                characteristic_from_declaration(handle)?,
            )),
            _ => None,
        }
    }
}

fn characteristic_from_declaration(handle: u16) -> Option<Characteristic> {
    match handle {
        HANDLE_STATUS_DECLARATION => Some(Characteristic::Status),
        HANDLE_WIFI_SCAN_DECLARATION => Some(Characteristic::WifiScan),
        HANDLE_WIFI_PROVISION_DECLARATION => Some(Characteristic::WifiProvision),
        HANDLE_PROVISION_RESULT_DECLARATION => Some(Characteristic::ProvisionResult),
        _ => None,
    }
}

fn characteristic_declaration(characteristic: Characteristic) -> Vec<u8> {
    let mut value = vec![characteristic.properties()];
    value.extend_from_slice(&characteristic.value_handle().to_le_bytes());
    value.extend(characteristic.uuid().iter().rev());
    value
}

fn attribute_uuid(handle: u16) -> Option<&'static [u8]> {
    match handle {
        HANDLE_SERVICE => Some(&UUID_PRIMARY_SERVICE),
        HANDLE_STATUS_DECLARATION
        | HANDLE_WIFI_SCAN_DECLARATION
        | HANDLE_WIFI_PROVISION_DECLARATION
        | HANDLE_PROVISION_RESULT_DECLARATION => Some(&UUID_CHARACTERISTIC),
        HANDLE_STATUS_VALUE => Some(&STATUS_UUID),
        HANDLE_WIFI_SCAN_VALUE => Some(&WIFI_SCAN_UUID),
        HANDLE_WIFI_PROVISION_VALUE => Some(&WIFI_PROVISION_UUID),
        HANDLE_PROVISION_RESULT_VALUE => Some(&PROVISION_RESULT_UUID),
        HANDLE_STATUS_CCCD | HANDLE_WIFI_SCAN_CCCD | HANDLE_PROVISION_RESULT_CCCD => {
            Some(&UUID_CCCD)
        }
        _ => None,
    }
}

fn handle_range(pdu: &[u8], opcode: u8) -> Result<(u16, u16), Vec<u8>> {
    let start = read_u16(&pdu[1..3]);
    let end = read_u16(&pdu[3..5]);
    if start == 0 || end < start {
        return Err(error_response(opcode, start, att::INVALID_HANDLE));
    }
    Ok((start, end))
}

fn read_u16(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn error_response(request_opcode: u8, handle: u16, error_code: u8) -> Vec<u8> {
    let mut response = vec![att::ERROR_RSP, request_opcode];
    response.extend_from_slice(&handle.to_le_bytes());
    response.push(error_code);
    response
}

fn truncate_to_mtu(mut pdu: Vec<u8>, mtu: usize) -> Vec<u8> {
    pdu.truncate(mtu);
    pdu
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handle_pdu(opcode: u8, handle: u16) -> Vec<u8> {
        let mut pdu = vec![opcode];
        pdu.extend_from_slice(&handle.to_le_bytes());
        pdu
    }

    fn range_pdu(opcode: u8, start: u16, end: u16) -> Vec<u8> {
        let mut pdu = vec![opcode];
        pdu.extend_from_slice(&start.to_le_bytes());
        pdu.extend_from_slice(&end.to_le_bytes());
        pdu
    }

    fn cccd_write(server: &mut AttServer, handle: u16, enabled: bool) {
        let mut request = handle_pdu(att::WRITE_REQ, handle);
        request.extend_from_slice(&(enabled as u16).to_le_bytes());
        assert_eq!(server.handle_pdu(&request), Some(vec![att::WRITE_RSP]));
    }

    #[test]
    fn framing_uses_three_byte_header_and_more_sequence_bits() {
        let frame = Frame {
            message_id: 0x42,
            more: true,
            sequence: 7,
            payload: vec![1, 2],
        };
        let encoded = frame.encode().unwrap();
        assert_eq!(encoded, [0xc7, 0x42, 0x87, 1, 2]);
        assert_eq!(Frame::decode(&encoded).unwrap(), frame);
        assert_eq!(Frame::decode(&[0xc7, 0, 0x80]).unwrap().more, true);
    }

    #[test]
    fn splits_at_frame_limit_and_reassembles_strictly_in_order() {
        let payload = (0..100).collect::<Vec<u8>>();
        let frames = encode_message(9, &payload, 13).unwrap();
        assert!(frames.iter().all(|frame| frame.len() <= 13));
        let mut reassembler = Reassembler::new();
        assert_eq!(reassembler.push(&frames[0]).unwrap(), None);
        let mut out = None;
        for frame in &frames[1..] {
            out = reassembler.push(frame).unwrap();
        }
        assert_eq!(
            out,
            Some(ReassembledMessage {
                message_id: 9,
                payload
            })
        );

        let frames = encode_message(10, &[1, 2, 3, 4, 5, 6], 5).unwrap();
        let mut reassembler = Reassembler::new();
        reassembler.push(&frames[0]).unwrap();
        assert_eq!(
            reassembler.push(&frames[2]),
            Err(FrameError::InvalidSequence {
                expected: 1,
                got: 2
            })
        );
    }

    #[test]
    fn sequence_is_limited_to_128_frames_and_partial_assembly_times_out() {
        let payload = vec![4; 128];
        let frames = encode_message(1, &payload, 4).unwrap();
        assert_eq!(Frame::decode(&frames[127]).unwrap().sequence, 127);
        assert_eq!(
            encode_message(1, &vec![4; 129], 4),
            Err(FrameError::MessageTooLarge)
        );
        let mut reassembler = Reassembler::new();
        let start = Instant::now();
        for frame in &frames[..127] {
            reassembler.push_at(frame, start).unwrap();
        }
        assert_eq!(
            reassembler.push_at(&frames[127], start + REASSEMBLY_TIMEOUT),
            Err(FrameError::ReassemblyTimedOut)
        );
        assert_eq!(
            reassembler.push_at(&frames[0], start + REASSEMBLY_TIMEOUT),
            Ok(None)
        );

        let timed_frames = encode_message(8, &[1, 2, 3, 4], 4).unwrap();
        let mut reassembler = Reassembler::new();
        let second_start = start + REASSEMBLY_TIMEOUT + Duration::from_secs(1);
        reassembler.push_at(&timed_frames[0], second_start).unwrap();
        reassembler
            .push_at(&timed_frames[1], second_start + Duration::from_secs(9))
            .unwrap();
        assert_eq!(
            reassembler.push_at(&timed_frames[2], second_start + REASSEMBLY_TIMEOUT),
            Err(FrameError::ReassemblyTimedOut)
        );
    }

    #[test]
    fn sequence_zero_restarts_partial_and_gap_or_new_id_resets_and_rejects() {
        let first = encode_message(1, b"old message", 6).unwrap();
        let replacement = encode_message(2, b"new", 8).unwrap();
        let mut reassembler = Reassembler::new();
        assert_eq!(reassembler.push(&first[0]), Ok(None));
        assert_eq!(
            reassembler.push(&replacement[0]),
            Ok(Some(ReassembledMessage {
                message_id: 2,
                payload: b"new".to_vec()
            }))
        );

        assert_eq!(reassembler.push(&first[0]), Ok(None));
        let other_id = Frame {
            message_id: 2,
            more: true,
            sequence: 1,
            payload: vec![1],
        }
        .encode()
        .unwrap();
        assert!(matches!(
            reassembler.push(&other_id),
            Err(FrameError::UnexpectedMessage { .. })
        ));
        let gap = Frame {
            message_id: 1,
            more: false,
            sequence: 3,
            payload: vec![1],
        }
        .encode()
        .unwrap();
        assert!(matches!(
            reassembler.push(&gap),
            Err(FrameError::InvalidSequence { .. })
        ));
    }

    #[test]
    fn enforces_payload_limit_and_rejects_bad_frames() {
        assert_eq!(Frame::decode(&[0xc7, 0]), Err(FrameError::TooShort));
        assert_eq!(Frame::decode(&[0, 0, 0]), Err(FrameError::BadMagic));
        assert_eq!(
            encode_message(0, &vec![0; MAX_MESSAGE_LEN + 1], 23),
            Err(FrameError::MessageTooLarge)
        );
        let large = vec![0x5a; MAX_MESSAGE_LEN];
        let frames = encode_message(2, &large, 35).unwrap();
        assert_eq!(frames.len(), 128);
        let mut reassembler = Reassembler::new();
        let mut message = None;
        for frame in &frames {
            message = reassembler.push(frame).unwrap().or(message);
        }
        assert_eq!(message.unwrap().payload, large);
    }

    #[test]
    fn discovers_the_service_characteristics_and_all_cccds() {
        let mut server = AttServer::new();
        server.handle_pdu(&[att::EXCHANGE_MTU_REQ, 100, 0]);
        let mut group_req = range_pdu(att::READ_BY_GROUP_TYPE_REQ, 1, 0xffff);
        group_req.extend_from_slice(&att::PRIMARY_SERVICE.to_le_bytes());
        let groups = server.handle_pdu(&group_req).unwrap();
        assert_eq!(groups[0..2], [att::READ_BY_GROUP_TYPE_RSP, 20]);
        assert_eq!(&groups[2..6], &[1, 0, 12, 0]);
        assert_eq!(
            &groups[6..22],
            SERVICE_UUID.iter().rev().copied().collect::<Vec<_>>()
        );

        let mut chars_req = range_pdu(att::READ_BY_TYPE_REQ, 1, 12);
        chars_req.extend_from_slice(&att::CHARACTERISTIC.to_le_bytes());
        let chars = server.handle_pdu(&chars_req).unwrap();
        assert_eq!(chars[0], att::READ_BY_TYPE_RSP);
        assert_eq!(chars[1], 21);
        let expected = [
            (2, Characteristic::Status),
            (5, Characteristic::WifiScan),
            (8, Characteristic::WifiProvision),
            (10, Characteristic::ProvisionResult),
        ];
        for (index, (declaration, characteristic)) in expected.iter().enumerate() {
            let base = 2 + index * 21;
            assert_eq!(read_u16(&chars[base..base + 2]), *declaration);
            assert_eq!(chars[base + 2], characteristic.properties());
            assert_eq!(
                &chars[base + 5..base + 21],
                characteristic
                    .uuid()
                    .iter()
                    .rev()
                    .copied()
                    .collect::<Vec<_>>()
            );
        }

        for cccd_handle in [
            HANDLE_STATUS_CCCD,
            HANDLE_WIFI_SCAN_CCCD,
            HANDLE_PROVISION_RESULT_CCCD,
        ] {
            let info = server
                .handle_pdu(&range_pdu(
                    att::FIND_INFORMATION_REQ,
                    cccd_handle,
                    cccd_handle,
                ))
                .unwrap();
            assert_eq!(
                info,
                [
                    att::FIND_INFORMATION_RSP,
                    1,
                    cccd_handle as u8,
                    0,
                    0x02,
                    0x29
                ]
            );
        }

        let mut find_service = range_pdu(att::FIND_BY_TYPE_VALUE_REQ, 1, 12);
        find_service.extend_from_slice(&att::PRIMARY_SERVICE.to_le_bytes());
        find_service.extend(SERVICE_UUID.iter().rev());
        assert_eq!(
            server.handle_pdu(&find_service).unwrap(),
            [att::FIND_BY_TYPE_VALUE_RSP, 1, 0, 12, 0]
        );
    }

    #[test]
    fn reads_advance_frames_and_read_blob_reads_current_frame_by_offset() {
        let mut server = AttServer::new();
        server
            .set_read_message(Characteristic::Status, 0x33, (0..50).collect::<Vec<u8>>())
            .unwrap();
        let first = server
            .handle_pdu(&handle_pdu(att::READ_REQ, HANDLE_STATUS_VALUE))
            .unwrap();
        let second = server
            .handle_pdu(&handle_pdu(att::READ_REQ, HANDLE_STATUS_VALUE))
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(Frame::decode(&first[1..]).unwrap().message_id, 0x33);
        assert_eq!(Frame::decode(&first[1..]).unwrap().sequence, 0);
        assert_eq!(Frame::decode(&second[1..]).unwrap().sequence, 1);
        let mut blob_req = handle_pdu(att::READ_BLOB_REQ, HANDLE_STATUS_VALUE);
        blob_req.extend_from_slice(&1u16.to_le_bytes());
        assert_eq!(
            server.handle_pdu(&blob_req).unwrap(),
            [att::READ_BLOB_RSP]
                .into_iter()
                .chain(second[2..].iter().copied())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            server.set_read_value(Characteristic::WifiProvision, b"ignored"),
            Err(AttError::NotReadable)
        );

        let service_value = server
            .handle_pdu(&handle_pdu(att::READ_REQ, HANDLE_SERVICE))
            .unwrap();
        assert_eq!(service_value[0], att::READ_RSP);
        assert_eq!(
            &service_value[1..],
            SERVICE_UUID.iter().rev().copied().collect::<Vec<_>>()
        );
        let declaration = server
            .handle_pdu(&handle_pdu(att::READ_REQ, HANDLE_WIFI_SCAN_DECLARATION))
            .unwrap();
        assert_eq!(declaration[0], att::READ_RSP);
        assert_eq!(
            &declaration[4..],
            WIFI_SCAN_UUID.iter().rev().copied().collect::<Vec<_>>()
        );

        server
            .set_read_value(Characteristic::Status, vec![7; MAX_MESSAGE_LEN])
            .unwrap();
        let mut mtu = vec![att::EXCHANGE_MTU_REQ];
        mtu.extend_from_slice(&38u16.to_le_bytes());
        server.handle_pdu(&mtu);
        let large_read = server
            .handle_pdu(&handle_pdu(att::READ_REQ, HANDLE_STATUS_VALUE))
            .unwrap();
        assert_eq!(Frame::decode(&large_read[1..]).unwrap().payload.len(), 32);
        server
            .set_read_value(Characteristic::Status, vec![7; MAX_MESSAGE_LEN])
            .unwrap();
        server.handle_pdu(&[att::EXCHANGE_MTU_REQ, 23, 0]);
        let small_mtu_error = server
            .handle_pdu(&handle_pdu(att::READ_REQ, HANDLE_STATUS_VALUE))
            .unwrap();
        assert_eq!(small_mtu_error[4], att::INSUFFICIENT_RESOURCES);
    }

    #[test]
    fn writes_emit_complete_messages_per_characteristic_and_response() {
        let mut server = AttServer::new();
        let payload = b"wifi configuration";
        let frames = encode_message(44, payload, 9).unwrap();
        for frame in frames {
            let mut request = handle_pdu(att::WRITE_REQ, HANDLE_WIFI_PROVISION_VALUE);
            request.extend_from_slice(&frame);
            assert_eq!(server.handle_pdu(&request), Some(vec![att::WRITE_RSP]));
        }
        assert_eq!(
            server.take_events(),
            vec![AttEvent::Write {
                characteristic: Characteristic::WifiProvision,
                message_id: 44,
                payload: payload.to_vec(),
            }]
        );

        let mut request = handle_pdu(att::WRITE_REQ, HANDLE_STATUS_VALUE);
        request.extend_from_slice(&[0xc7, 1, 0]);
        assert_eq!(
            server.handle_pdu(&request).unwrap()[4],
            att::WRITE_NOT_PERMITTED
        );
    }

    #[test]
    fn notifications_use_each_characteristic_cccd_and_are_framed() {
        let mut server = AttServer::new();
        assert_eq!(
            server.notify(Characteristic::Status, 1, b"x"),
            Err(NotifyError::NotificationsDisabled)
        );
        cccd_write(&mut server, HANDLE_WIFI_SCAN_CCCD, true);
        assert_eq!(
            server.take_events(),
            vec![AttEvent::NotificationsEnabled {
                characteristic: Characteristic::WifiScan,
                enabled: true
            }]
        );
        assert_eq!(
            server.notify(Characteristic::Status, 1, b"x"),
            Err(NotifyError::NotificationsDisabled)
        );
        let notifications = server
            .notify(Characteristic::WifiScan, 7, &vec![3; 40])
            .unwrap();
        assert!(notifications.iter().all(|pdu| pdu.len() <= DEFAULT_MTU));
        assert_eq!(read_u16(&notifications[0][1..3]), HANDLE_WIFI_SCAN_VALUE);
        let mut reassembler = Reassembler::new();
        let mut completed = None;
        for pdu in notifications {
            completed = reassembler.push(&pdu[3..]).unwrap().or(completed);
        }
        assert_eq!(
            completed,
            Some(ReassembledMessage {
                message_id: 7,
                payload: vec![3; 40]
            })
        );
        assert_eq!(
            server.notify(Characteristic::WifiProvision, 1, b""),
            Err(NotifyError::NotNotifiable)
        );
    }

    #[test]
    fn cccd_reads_writes_and_prepare_execute_are_supported() {
        let mut server = AttServer::new();
        let cccd = server
            .handle_pdu(&handle_pdu(att::READ_REQ, HANDLE_STATUS_CCCD))
            .unwrap();
        assert_eq!(cccd, [att::READ_RSP, 0, 0]);
        cccd_write(&mut server, HANDLE_STATUS_CCCD, true);
        assert_eq!(
            server
                .handle_pdu(&handle_pdu(att::READ_REQ, HANDLE_STATUS_CCCD))
                .unwrap(),
            [att::READ_RSP, 1, 0]
        );
        assert_eq!(
            server.take_events(),
            vec![AttEvent::NotificationsEnabled {
                characteristic: Characteristic::Status,
                enabled: true
            }]
        );

        let frame = encode_message(3, b"abc", 23).unwrap().remove(0);
        for (offset, chunk) in frame.chunks(2).enumerate() {
            let mut prepare = handle_pdu(att::PREPARE_WRITE_REQ, HANDLE_WIFI_PROVISION_VALUE);
            prepare.extend_from_slice(&((offset * 2) as u16).to_le_bytes());
            prepare.extend_from_slice(chunk);
            assert_eq!(
                server.handle_pdu(&prepare).unwrap()[0],
                att::PREPARE_WRITE_RSP
            );
        }
        assert!(server.take_events().is_empty());
        assert_eq!(
            server.handle_pdu(&[att::EXECUTE_WRITE_REQ, 1]),
            Some(vec![att::EXECUTE_WRITE_RSP])
        );
        assert_eq!(
            server.take_events(),
            vec![AttEvent::Write {
                characteristic: Characteristic::WifiProvision,
                message_id: 3,
                payload: b"abc".to_vec()
            }]
        );
    }

    #[test]
    fn invalid_handles_malformed_requests_and_unsupported_opcodes_error() {
        let mut server = AttServer::new();
        assert_eq!(
            server.handle_pdu(&handle_pdu(att::READ_REQ, 99)).unwrap()[4],
            att::INVALID_HANDLE
        );
        assert_eq!(
            server
                .handle_pdu(&range_pdu(att::FIND_INFORMATION_REQ, 4, 2))
                .unwrap()[4],
            att::INVALID_HANDLE
        );
        assert_eq!(
            server.handle_pdu(&[att::EXCHANGE_MTU_REQ, 23]).unwrap()[4],
            att::INVALID_PDU
        );
        assert_eq!(
            server.handle_pdu(&[att::EXCHANGE_MTU_REQ, 22, 0]).unwrap()[4],
            att::INVALID_PDU
        );
        assert_eq!(
            server.handle_pdu(&[0xff]).unwrap()[4],
            att::REQUEST_NOT_SUPPORTED
        );
        assert_eq!(server.handle_pdu(&[att::HANDLE_VALUE_CONFIRMATION]), None);
    }
}
