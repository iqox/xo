use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use aes::Aes256;
use aes::cipher::{Block, BlockCipherDecrypt, BlockCipherEncrypt};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::peer::network_of;

pub const DISCOVERY_PORT: u16 = 7551;
pub const DISCOVERY_VERSION: u64 = 1;
pub const SERVER_DATA_VERSION: u8 = 7;
pub const LAN_CONNECTION_TYPE: i32 = 4;

pub const ID_REQUEST_PACKET: u16 = 0;
pub const ID_RESPONSE_PACKET: u16 = 1;
pub const ID_MESSAGE_PACKET: u16 = 2;
pub const ID_RELIABLE_PACKET: u16 = 3;
pub const ID_ACKNOWLEDGEMENT_PACKET: u16 = 4;

pub const MAX_DISCOVERY_PACKET_BYTES: usize = 65_535;
pub const MAX_SERVER_DATA_BYTES: usize = 4_096;
pub const MAX_SERVER_DATA_STRING_BYTES: usize = 1_024;
pub const MAX_DECLARED_MESSAGE_DATA: usize = 1_140;
pub const MAX_RECEIVED_RELIABLE: usize = 1_024;
pub const MAX_PENDING_RELIABLE: usize = 256;
pub const MAX_PEER_ADDRESSES: usize = 1_024;
pub const MAX_ANSWERS_PER_SECOND: u32 = 100;
pub const MAX_ANSWERS_PER_ADDRESS_PER_SECOND: u32 = 10;
pub const MAX_RATE_TRACKED_ADDRESSES: usize = 1_024;

pub const RECEIVED_RELIABLE_LIFETIME: Duration = Duration::from_secs(15);
pub const PEER_ADDRESS_LIFETIME: Duration = Duration::from_secs(60);
pub const RESEND_DELAYS: [Duration; 7] = [
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
    Duration::from_millis(500),
    Duration::from_millis(500),
    Duration::from_millis(500),
    Duration::from_millis(500),
];

const APPLICATION_ID: u64 = 0xdead_beef;
const AES_BLOCK_SIZE: usize = 16;
const HMAC_LEN: usize = 32;
const PAYLOAD_HEADER_LEN: usize = 20;
const MESSAGE_HEADER_LEN: usize = 32;
const MAX_PLAINTEXT_BYTES: usize = 65_487;
const MAX_VAR_U32_BYTES: usize = 5;
const MILLIS_PER_SECOND: u64 = 1_000;
const BUDGET_IDLE_MS: u64 = 2_000;

#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum DiscoveryError {
    #[error("discovery packet exceeds {MAX_DISCOVERY_PACKET_BYTES} bytes")]
    PacketTooLarge,
    #[error("discovery packet is truncated")]
    Truncated,
    #[error("invalid ciphertext length")]
    InvalidCiphertextLength,
    #[error("invalid pkcs7 padding")]
    InvalidPadding,
    #[error("discovery packet checksum mismatch")]
    InvalidChecksum,
    #[error("unknown discovery packet id {0}")]
    UnknownPacket(u16),
    #[error("unexpected encapsulated packet id {0}")]
    UnexpectedEncapsulatedPacket(u16),
    #[error("invalid hex data")]
    InvalidHex,
    #[error("invalid utf-8 in discovery packet")]
    InvalidUtf8,
    #[error("invalid reliable packet")]
    InvalidReliable,
    #[error("encapsulated sender id does not match outer header")]
    SenderMismatch,
    #[error("unsupported server data version {0}")]
    UnsupportedServerDataVersion(u8),
    #[error("varuint32 exceeded 5 bytes")]
    VarIntTooLong,
    #[error("server data exceeds size limit")]
    ServerDataTooLarge,
    #[error("server data has trailing bytes")]
    TrailingBytes,
    #[error("invalid signal text")]
    InvalidSignal,
    #[error("unknown peer network id {0}")]
    UnknownPeer(u64),
    #[error("too many pending reliable packets")]
    TooManyPending,
    #[error("crypto error")]
    Crypto,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DiscoveryHeader {
    pub packet_id: u16,
    pub sender_id: u64,
    pub version: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MessagePacket {
    pub recipient_id: u64,
    pub data: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReliablePacket {
    pub recipient_id: u64,
    pub nonce: u64,
    pub sequence: u64,
    pub sender_id: u64,
    pub message: MessagePacket,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AcknowledgementPacket {
    pub recipient_id: u64,
    pub nonce: u64,
    pub sequence: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DiscoveryPacket {
    Request,
    Response { application_data: Vec<u8> },
    Message(MessagePacket),
    Reliable(ReliablePacket),
    Acknowledgement(AcknowledgementPacket),
}

impl DiscoveryPacket {
    #[must_use]
    pub const fn id(&self) -> u16 {
        match self {
            Self::Request => ID_REQUEST_PACKET,
            Self::Response { .. } => ID_RESPONSE_PACKET,
            Self::Message(_) => ID_MESSAGE_PACKET,
            Self::Reliable(_) => ID_RELIABLE_PACKET,
            Self::Acknowledgement(_) => ID_ACKNOWLEDGEMENT_PACKET,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServerData {
    pub server_name: String,
    pub protocol: i32,
    pub version: String,
    pub level_name: String,
    pub player_count: i32,
    pub max_player_count: i32,
    pub game_type: i32,
    pub editor_world: bool,
    pub hardcore: bool,
    pub accepts_online_auth: bool,
    pub accepts_self_signed_auth: bool,
    pub nonce: String,
    pub connection_type: i32,
}

impl ServerData {
    pub fn encode(&self) -> Result<Vec<u8>, DiscoveryError> {
        let texts = [
            self.server_name.as_str(),
            self.version.as_str(),
            self.level_name.as_str(),
            self.nonce.as_str(),
        ];
        let mut total: usize = 1 + 4 + 5 * 5;
        for text in texts {
            if text.len() > MAX_SERVER_DATA_STRING_BYTES {
                return Err(DiscoveryError::ServerDataTooLarge);
            }
            total = total
                .checked_add(5 + text.len())
                .ok_or(DiscoveryError::ServerDataTooLarge)?;
        }
        if total > MAX_SERVER_DATA_BYTES {
            return Err(DiscoveryError::ServerDataTooLarge);
        }
        let mut out = Vec::with_capacity(total);
        out.push(SERVER_DATA_VERSION);
        write_var_str(&mut out, &self.server_name);
        write_var_i32(&mut out, self.protocol);
        write_var_str(&mut out, &self.version);
        write_var_str(&mut out, &self.level_name);
        write_var_i32(&mut out, self.player_count);
        write_var_i32(&mut out, self.max_player_count);
        write_var_i32(&mut out, self.game_type);
        out.push(u8::from(self.editor_world));
        out.push(u8::from(self.hardcore));
        out.push(u8::from(self.accepts_online_auth));
        out.push(u8::from(self.accepts_self_signed_auth));
        write_var_str(&mut out, &self.nonce);
        write_var_i32(&mut out, self.connection_type);
        if out.len() > MAX_SERVER_DATA_BYTES {
            return Err(DiscoveryError::ServerDataTooLarge);
        }
        Ok(out)
    }

    pub fn decode(data: &[u8]) -> Result<Self, DiscoveryError> {
        if data.len() > MAX_SERVER_DATA_BYTES {
            return Err(DiscoveryError::ServerDataTooLarge);
        }
        let mut reader = ByteReader::new(data);
        let version = reader.read_u8()?;
        if version != SERVER_DATA_VERSION {
            return Err(DiscoveryError::UnsupportedServerDataVersion(version));
        }
        let server_name = reader.read_var_str(MAX_SERVER_DATA_STRING_BYTES)?;
        let protocol = reader.read_var_i32()?;
        let game_version = reader.read_var_str(MAX_SERVER_DATA_STRING_BYTES)?;
        let level_name = reader.read_var_str(MAX_SERVER_DATA_STRING_BYTES)?;
        let player_count = reader.read_var_i32()?;
        let max_player_count = reader.read_var_i32()?;
        let game_type = reader.read_var_i32()?;
        let editor_world = reader.read_u8()? != 0;
        let hardcore = reader.read_u8()? != 0;
        let accepts_online_auth = reader.read_u8()? != 0;
        let accepts_self_signed_auth = reader.read_u8()? != 0;
        let nonce = reader.read_var_str(MAX_SERVER_DATA_STRING_BYTES)?;
        let connection_type = reader.read_var_i32()?;
        if !reader.is_empty() {
            return Err(DiscoveryError::TrailingBytes);
        }
        Ok(Self {
            server_name,
            protocol,
            version: game_version,
            level_name,
            player_count,
            max_player_count,
            game_type,
            editor_world,
            hardcore,
            accepts_online_auth,
            accepts_self_signed_auth,
            nonce,
            connection_type,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignalKind {
    Offer,
    Answer,
    Candidate,
    Error,
}

impl SignalKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Offer => "CONNECTREQUEST",
            Self::Answer => "CONNECTRESPONSE",
            Self::Candidate => "CANDIDATEADD",
            Self::Error => "CONNECTERROR",
        }
    }

    fn parse(raw: &str) -> Result<Self, DiscoveryError> {
        match raw {
            "CONNECTREQUEST" => Ok(Self::Offer),
            "CONNECTRESPONSE" => Ok(Self::Answer),
            "CANDIDATEADD" => Ok(Self::Candidate),
            "CONNECTERROR" => Ok(Self::Error),
            _ => Err(DiscoveryError::InvalidSignal),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Signal {
    pub kind: SignalKind,
    pub connection_id: u64,
    pub data: String,
    pub network_id: u64,
}

impl Signal {
    pub fn parse(text: &str, network_id: u64) -> Result<Self, DiscoveryError> {
        if text.len() > MAX_PLAINTEXT_BYTES {
            return Err(DiscoveryError::PacketTooLarge);
        }
        let mut parts = text.splitn(3, ' ');
        let kind = SignalKind::parse(parts.next().ok_or(DiscoveryError::InvalidSignal)?)?;
        let conn = parts.next().ok_or(DiscoveryError::InvalidSignal)?;
        let data = parts.next().ok_or(DiscoveryError::InvalidSignal)?;
        if conn.is_empty() || !conn.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(DiscoveryError::InvalidSignal);
        }
        let connection_id = conn
            .parse::<u64>()
            .map_err(|_| DiscoveryError::InvalidSignal)?;
        Ok(Self {
            kind,
            connection_id,
            data: data.to_owned(),
            network_id,
        })
    }

    #[must_use]
    pub fn encode(&self) -> String {
        format!(
            "{} {} {}",
            self.kind.as_str(),
            self.connection_id,
            self.data
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DiscoveryAction {
    Send {
        to: SocketAddr,
        packet: Vec<u8>,
    },
    Signal {
        from: SocketAddr,
        signal: Signal,
    },
    Response {
        from: SocketAddr,
        sender_id: u64,
        application_data: Vec<u8>,
    },
}

pub fn marshal_discovery(
    packet: &DiscoveryPacket,
    sender_id: u64,
) -> Result<Vec<u8>, DiscoveryError> {
    marshal_discovery_with_version(packet, sender_id, DISCOVERY_VERSION)
}

pub fn marshal_discovery_with_version(
    packet: &DiscoveryPacket,
    sender_id: u64,
    version: u64,
) -> Result<Vec<u8>, DiscoveryError> {
    let payload = encode_payload(packet, sender_id, version)?;
    let key = discovery_key();
    let tag = compute_hmac(&key, &payload)?;
    let encrypted = encrypt_aes_ecb(&key, &payload)?;
    let total = HMAC_LEN
        .checked_add(encrypted.len())
        .ok_or(DiscoveryError::PacketTooLarge)?;
    if total > MAX_DISCOVERY_PACKET_BYTES {
        return Err(DiscoveryError::PacketTooLarge);
    }
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&tag);
    out.extend_from_slice(&encrypted);
    Ok(out)
}

pub fn unmarshal_discovery(
    bytes: &[u8],
) -> Result<(DiscoveryHeader, DiscoveryPacket), DiscoveryError> {
    if bytes.len() > MAX_DISCOVERY_PACKET_BYTES {
        return Err(DiscoveryError::PacketTooLarge);
    }
    let (tag, ciphertext) = bytes
        .split_at_checked(HMAC_LEN)
        .ok_or(DiscoveryError::Truncated)?;
    let key = discovery_key();
    let payload = decrypt_aes_ecb(&key, ciphertext)?;
    verify_hmac(&key, &payload, tag)?;
    let (header, body) = read_payload(&payload)?;
    let packet = decode_packet(header.packet_id, body)?;
    Ok((header, packet))
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct ReliableKey {
    peer_id: u64,
    nonce: u64,
    sequence: u64,
}

struct PeerAddress {
    addr: SocketAddr,
    version: u64,
    last_seen: Instant,
}

struct PendingReliable {
    addr: SocketAddr,
    packet: Vec<u8>,
    next_resend: Instant,
    attempt: usize,
}

struct TokenBucket {
    capacity: u32,
    refill_per_second: u32,
    available_millis: u64,
    last: Instant,
}

impl TokenBucket {
    fn new(capacity: u32, refill_per_second: u32, now: Instant) -> Self {
        Self {
            capacity,
            refill_per_second,
            available_millis: u64::from(capacity) * MILLIS_PER_SECOND,
            last: now,
        }
    }

    fn refill(&mut self, now: Instant) {
        let elapsed =
            u64::try_from(now.saturating_duration_since(self.last).as_millis()).unwrap_or(u64::MAX);
        if elapsed == 0 {
            return;
        }
        self.last = self
            .last
            .checked_add(Duration::from_millis(elapsed))
            .unwrap_or(now);
        let ceiling = u64::from(self.capacity) * MILLIS_PER_SECOND;
        self.available_millis = self
            .available_millis
            .saturating_add(elapsed.saturating_mul(u64::from(self.refill_per_second)))
            .min(ceiling);
    }

    fn has_token(&mut self, now: Instant) -> bool {
        self.refill(now);
        self.available_millis >= MILLIS_PER_SECOND
    }

    fn take_token(&mut self) {
        self.available_millis = self.available_millis.saturating_sub(MILLIS_PER_SECOND);
    }

    fn is_idle(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last) >= Duration::from_millis(BUDGET_IDLE_MS)
    }
}

pub struct Discovery {
    network_id: u64,
    nonce: u64,
    sequence: u64,
    response_packet: Option<Vec<u8>>,
    addresses: HashMap<u64, PeerAddress>,
    received: HashMap<ReliableKey, Instant>,
    pending: HashMap<ReliableKey, PendingReliable>,
    global_budget: TokenBucket,
    address_budgets: HashMap<IpAddr, TokenBucket>,
}

impl Discovery {
    #[must_use]
    pub fn new(network_id: u64, nonce: u64, now: Instant) -> Self {
        Self {
            network_id,
            nonce,
            sequence: 0,
            response_packet: None,
            addresses: HashMap::new(),
            received: HashMap::new(),
            pending: HashMap::new(),
            global_budget: TokenBucket::new(MAX_ANSWERS_PER_SECOND, MAX_ANSWERS_PER_SECOND, now),
            address_budgets: HashMap::new(),
        }
    }

    #[must_use]
    pub const fn network_id(&self) -> u64 {
        self.network_id
    }

    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    #[must_use]
    pub fn received_count(&self) -> usize {
        self.received.len()
    }

    pub fn set_server_data(&mut self, data: Option<&ServerData>) -> Result<(), DiscoveryError> {
        let response_packet = match data {
            Some(data) => {
                let application_data = data.encode()?;
                let response = DiscoveryPacket::Response { application_data };
                Some(marshal_discovery(&response, self.network_id)?)
            }
            None => None,
        };
        self.response_packet = response_packet;
        Ok(())
    }

    #[must_use]
    pub fn next_wake(&self) -> Option<Instant> {
        self.pending.values().map(|entry| entry.next_resend).min()
    }

    pub fn receive(
        &mut self,
        datagram: &[u8],
        from: SocketAddr,
        now: Instant,
        out: &mut Vec<DiscoveryAction>,
    ) -> Result<(), DiscoveryError> {
        let (header, packet) = unmarshal_discovery(datagram)?;
        if header.sender_id == self.network_id {
            return Ok(());
        }
        match packet {
            DiscoveryPacket::Request => {
                if self.response_packet.is_none() || !self.admit_answer(from.ip(), now) {
                    return Ok(());
                }
                if let Some(packet) = self.response_packet.as_ref() {
                    out.push(DiscoveryAction::Send {
                        to: from,
                        packet: packet.clone(),
                    });
                }
            }
            DiscoveryPacket::Response { application_data } => {
                if header.sender_id != 0 {
                    self.record_address(header.sender_id, from, header.version, now);
                }
                out.push(DiscoveryAction::Response {
                    from,
                    sender_id: header.sender_id,
                    application_data,
                });
            }
            DiscoveryPacket::Message(msg) => {
                let signal = if msg.recipient_id == self.network_id
                    && !msg.data.is_empty()
                    && msg.data != "Ping"
                {
                    Some(Signal::parse(&msg.data, header.sender_id)?)
                } else {
                    None
                };
                if header.sender_id != 0 {
                    self.record_address(header.sender_id, from, header.version, now);
                }
                if let Some(signal) = signal
                    && self.admit_answer(from.ip(), now)
                {
                    out.push(DiscoveryAction::Signal { from, signal });
                }
            }
            DiscoveryPacket::Reliable(rel) => {
                if rel.recipient_id != self.network_id {
                    return Ok(());
                }
                if header.version == 0 || rel.sequence == 0 {
                    return Err(DiscoveryError::InvalidReliable);
                }
                if rel.sender_id != header.sender_id {
                    return Err(DiscoveryError::SenderMismatch);
                }
                let signal = if rel.message.recipient_id == self.network_id
                    && !rel.message.data.is_empty()
                    && rel.message.data != "Ping"
                {
                    Some(Signal::parse(&rel.message.data, header.sender_id)?)
                } else {
                    None
                };
                let ack = DiscoveryPacket::Acknowledgement(AcknowledgementPacket {
                    recipient_id: header.sender_id,
                    nonce: rel.nonce,
                    sequence: rel.sequence,
                });
                let ack_bytes = marshal_discovery(&ack, self.network_id)?;
                if !self.admit_answer(from.ip(), now) {
                    return Ok(());
                }
                if header.sender_id != 0 {
                    self.record_address(header.sender_id, from, header.version, now);
                }
                let key = ReliableKey {
                    peer_id: header.sender_id,
                    nonce: rel.nonce,
                    sequence: rel.sequence,
                };
                let first = self.record_received(key, now);
                out.push(DiscoveryAction::Send {
                    to: from,
                    packet: ack_bytes,
                });
                if first && let Some(signal) = signal {
                    out.push(DiscoveryAction::Signal { from, signal });
                }
            }
            DiscoveryPacket::Acknowledgement(ack) => {
                if header.sender_id != 0 {
                    self.record_address(header.sender_id, from, header.version, now);
                }
                if ack.recipient_id == self.network_id {
                    self.pending.remove(&ReliableKey {
                        peer_id: header.sender_id,
                        nonce: ack.nonce,
                        sequence: ack.sequence,
                    });
                }
            }
        }
        Ok(())
    }

    pub fn send_signal(
        &mut self,
        signal: &Signal,
        now: Instant,
        out: &mut Vec<DiscoveryAction>,
    ) -> Result<(), DiscoveryError> {
        let Some(peer) = self.addresses.get(&signal.network_id) else {
            return Err(DiscoveryError::UnknownPeer(signal.network_id));
        };
        if now.saturating_duration_since(peer.last_seen) >= PEER_ADDRESS_LIFETIME {
            return Err(DiscoveryError::UnknownPeer(signal.network_id));
        }
        if signal.data.len() > MAX_PLAINTEXT_BYTES {
            return Err(DiscoveryError::PacketTooLarge);
        }
        let peer_addr = peer.addr;
        let peer_version = peer.version;
        let msg = MessagePacket {
            recipient_id: signal.network_id,
            data: signal.encode(),
        };
        if peer_version == 0 {
            let bytes = marshal_discovery(&DiscoveryPacket::Message(msg), self.network_id)?;
            out.push(DiscoveryAction::Send {
                to: peer_addr,
                packet: bytes,
            });
            return Ok(());
        }
        if self.pending.len() >= MAX_PENDING_RELIABLE {
            return Err(DiscoveryError::TooManyPending);
        }
        let sequence = self.sequence.wrapping_add(1).max(1);
        let reliable = DiscoveryPacket::Reliable(ReliablePacket {
            recipient_id: signal.network_id,
            nonce: self.nonce,
            sequence,
            sender_id: self.network_id,
            message: msg,
        });
        let bytes = marshal_discovery(&reliable, self.network_id)?;
        let Some(&delay) = RESEND_DELAYS.first() else {
            return Err(DiscoveryError::InvalidReliable);
        };
        self.sequence = sequence;
        self.pending.insert(
            ReliableKey {
                peer_id: signal.network_id,
                nonce: self.nonce,
                sequence,
            },
            PendingReliable {
                addr: peer_addr,
                packet: bytes.clone(),
                next_resend: now + delay,
                attempt: 0,
            },
        );
        out.push(DiscoveryAction::Send {
            to: peer_addr,
            packet: bytes,
        });
        Ok(())
    }

    pub fn advance(&mut self, now: Instant, out: &mut Vec<DiscoveryAction>) {
        self.addresses.retain(|_, entry| {
            now.saturating_duration_since(entry.last_seen) < PEER_ADDRESS_LIFETIME
        });
        self.received.retain(|_, seen_at| {
            now.saturating_duration_since(*seen_at) <= RECEIVED_RELIABLE_LIFETIME
        });
        self.address_budgets
            .retain(|_, budget| !budget.is_idle(now));
        self.pending.retain(|_, entry| {
            if now < entry.next_resend {
                return true;
            }
            if entry.attempt < RESEND_DELAYS.len() {
                out.push(DiscoveryAction::Send {
                    to: entry.addr,
                    packet: entry.packet.clone(),
                });
                entry.attempt += 1;
                if let Some(&delay) = RESEND_DELAYS.get(entry.attempt) {
                    entry.next_resend = now + delay;
                    return true;
                }
            }
            false
        });
    }

    fn record_address(&mut self, sender_id: u64, addr: SocketAddr, version: u64, now: Instant) {
        self.addresses.retain(|_, entry| {
            now.saturating_duration_since(entry.last_seen) < PEER_ADDRESS_LIFETIME
        });
        if !self.addresses.contains_key(&sender_id)
            && self.addresses.len() >= MAX_PEER_ADDRESSES
            && let Some(oldest) = self
                .addresses
                .iter()
                .min_by_key(|(_, entry)| entry.last_seen)
                .map(|(id, _)| *id)
        {
            self.addresses.remove(&oldest);
        }
        self.addresses.insert(
            sender_id,
            PeerAddress {
                addr,
                version,
                last_seen: now,
            },
        );
    }

    fn record_received(&mut self, key: ReliableKey, now: Instant) -> bool {
        self.received.retain(|_, seen_at| {
            now.saturating_duration_since(*seen_at) <= RECEIVED_RELIABLE_LIFETIME
        });
        if self.received.contains_key(&key) {
            return false;
        }
        if self.received.len() >= MAX_RECEIVED_RELIABLE
            && let Some(oldest) = self
                .received
                .iter()
                .min_by_key(|(_, seen_at)| *seen_at)
                .map(|(existing, _)| *existing)
        {
            self.received.remove(&oldest);
        }
        self.received.insert(key, now);
        true
    }

    fn admit_answer(&mut self, ip: IpAddr, now: Instant) -> bool {
        if !self.global_budget.has_token(now) {
            return false;
        }
        let network = network_of(ip);
        if !self.address_budgets.contains_key(&network)
            && self.address_budgets.len() >= MAX_RATE_TRACKED_ADDRESSES
        {
            self.address_budgets
                .retain(|_, budget| !budget.is_idle(now));
            if self.address_budgets.len() >= MAX_RATE_TRACKED_ADDRESSES
                && let Some(oldest) = self
                    .address_budgets
                    .iter()
                    .min_by_key(|(_, budget)| budget.last)
                    .map(|(key, _)| *key)
            {
                self.address_budgets.remove(&oldest);
            }
        }
        let budget = self.address_budgets.entry(network).or_insert_with(|| {
            TokenBucket::new(
                MAX_ANSWERS_PER_ADDRESS_PER_SECOND,
                MAX_ANSWERS_PER_ADDRESS_PER_SECOND,
                now,
            )
        });
        if !budget.has_token(now) {
            return false;
        }
        budget.take_token();
        self.global_budget.take_token();
        true
    }
}

fn discovery_key() -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(APPLICATION_ID.to_le_bytes());
    hasher.finalize().into()
}

fn compute_hmac(key: &[u8; 32], payload: &[u8]) -> Result<[u8; HMAC_LEN], DiscoveryError> {
    let mut mac =
        <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key).map_err(|_| DiscoveryError::Crypto)?;
    mac.update(payload);
    Ok(mac.finalize().into_bytes().into())
}

fn verify_hmac(key: &[u8; 32], payload: &[u8], tag: &[u8]) -> Result<(), DiscoveryError> {
    let mut mac =
        <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key).map_err(|_| DiscoveryError::Crypto)?;
    mac.update(payload);
    mac.verify_slice(tag)
        .map_err(|_| DiscoveryError::InvalidChecksum)
}

fn encrypt_aes_ecb(key: &[u8; 32], src: &[u8]) -> Result<Vec<u8>, DiscoveryError> {
    if src.len() > MAX_PLAINTEXT_BYTES {
        return Err(DiscoveryError::PacketTooLarge);
    }
    let pad = AES_BLOCK_SIZE - (src.len() % AES_BLOCK_SIZE);
    let total = src
        .len()
        .checked_add(pad)
        .ok_or(DiscoveryError::PacketTooLarge)?;
    let cipher = <Aes256 as aes::cipher::KeyInit>::new(&(*key).into());
    let mut out = vec![u8::try_from(pad).map_err(|_| DiscoveryError::Crypto)?; total];
    if let Some(prefix) = out.get_mut(..src.len()) {
        prefix.copy_from_slice(src);
    }
    let (chunks, _) = out.as_chunks_mut::<AES_BLOCK_SIZE>();
    for chunk in chunks {
        let mut block = Block::<Aes256>::from(*chunk);
        cipher.encrypt_block(&mut block);
        chunk.copy_from_slice(block.as_slice());
    }
    Ok(out)
}

fn decrypt_aes_ecb(key: &[u8; 32], src: &[u8]) -> Result<Vec<u8>, DiscoveryError> {
    if src.is_empty() || !src.len().is_multiple_of(AES_BLOCK_SIZE) {
        return Err(DiscoveryError::InvalidCiphertextLength);
    }
    if src.len() > MAX_DISCOVERY_PACKET_BYTES {
        return Err(DiscoveryError::PacketTooLarge);
    }
    let cipher = <Aes256 as aes::cipher::KeyInit>::new(&(*key).into());
    let mut out = Vec::with_capacity(src.len());
    let (chunks, _) = src.as_chunks::<AES_BLOCK_SIZE>();
    for chunk in chunks {
        let mut block = Block::<Aes256>::from(*chunk);
        cipher.decrypt_block(&mut block);
        out.extend_from_slice(block.as_slice());
    }
    let Some(&pad_byte) = out.last() else {
        return Err(DiscoveryError::InvalidPadding);
    };
    let pad = usize::from(pad_byte);
    if pad == 0 || pad > AES_BLOCK_SIZE || pad > out.len() {
        return Err(DiscoveryError::InvalidPadding);
    }
    let split = out.len() - pad;
    let Some(padding) = out.get(split..) else {
        return Err(DiscoveryError::InvalidPadding);
    };
    if padding.iter().any(|&byte| byte != pad_byte) {
        return Err(DiscoveryError::InvalidPadding);
    }
    out.truncate(split);
    Ok(out)
}

fn encode_payload(
    packet: &DiscoveryPacket,
    sender_id: u64,
    version: u64,
) -> Result<Vec<u8>, DiscoveryError> {
    match packet {
        DiscoveryPacket::Request => {
            let mut out = Vec::with_capacity(PAYLOAD_HEADER_LEN);
            write_payload_header(
                &mut out,
                PAYLOAD_HEADER_LEN,
                ID_REQUEST_PACKET,
                sender_id,
                version,
            )?;
            Ok(out)
        }
        DiscoveryPacket::Response { application_data } => {
            let hex_len = application_data
                .len()
                .checked_mul(2)
                .ok_or(DiscoveryError::PacketTooLarge)?;
            let total = PAYLOAD_HEADER_LEN
                .checked_add(4)
                .and_then(|len| len.checked_add(hex_len))
                .ok_or(DiscoveryError::PacketTooLarge)?;
            if total > MAX_PLAINTEXT_BYTES {
                return Err(DiscoveryError::PacketTooLarge);
            }
            let hex_len_u32 = u32::try_from(hex_len).map_err(|_| DiscoveryError::PacketTooLarge)?;
            let mut out = Vec::with_capacity(total);
            write_payload_header(&mut out, total, ID_RESPONSE_PACKET, sender_id, version)?;
            out.extend_from_slice(&hex_len_u32.to_le_bytes());
            encode_hex_into(application_data, &mut out);
            Ok(out)
        }
        DiscoveryPacket::Message(msg) => encode_message_payload(msg, sender_id, version),
        DiscoveryPacket::Reliable(rel) => {
            let inner = encode_message_payload(&rel.message, rel.sender_id, version)?;
            let total = PAYLOAD_HEADER_LEN
                .checked_add(24)
                .and_then(|len| len.checked_add(inner.len()))
                .ok_or(DiscoveryError::PacketTooLarge)?;
            if total > MAX_PLAINTEXT_BYTES {
                return Err(DiscoveryError::PacketTooLarge);
            }
            let mut out = Vec::with_capacity(total);
            write_payload_header(&mut out, total, ID_RELIABLE_PACKET, sender_id, version)?;
            out.extend_from_slice(&rel.recipient_id.to_le_bytes());
            out.extend_from_slice(&rel.nonce.to_le_bytes());
            out.extend_from_slice(&rel.sequence.to_le_bytes());
            out.extend_from_slice(&inner);
            Ok(out)
        }
        DiscoveryPacket::Acknowledgement(ack) => {
            let total = PAYLOAD_HEADER_LEN + 24;
            let mut out = Vec::with_capacity(total);
            write_payload_header(
                &mut out,
                total,
                ID_ACKNOWLEDGEMENT_PACKET,
                sender_id,
                version,
            )?;
            out.extend_from_slice(&ack.recipient_id.to_le_bytes());
            out.extend_from_slice(&ack.nonce.to_le_bytes());
            out.extend_from_slice(&ack.sequence.to_le_bytes());
            Ok(out)
        }
    }
}

fn encode_message_payload(
    msg: &MessagePacket,
    sender_id: u64,
    version: u64,
) -> Result<Vec<u8>, DiscoveryError> {
    let total = MESSAGE_HEADER_LEN
        .checked_add(msg.data.len())
        .ok_or(DiscoveryError::PacketTooLarge)?;
    if total > MAX_PLAINTEXT_BYTES {
        return Err(DiscoveryError::PacketTooLarge);
    }
    let declared_data = msg.data.len().min(MAX_DECLARED_MESSAGE_DATA);
    let declared_total = MESSAGE_HEADER_LEN + declared_data;
    let declared_data_u32 =
        u32::try_from(declared_data).map_err(|_| DiscoveryError::PacketTooLarge)?;
    let mut out = Vec::with_capacity(total);
    write_payload_header(
        &mut out,
        declared_total,
        ID_MESSAGE_PACKET,
        sender_id,
        version,
    )?;
    out.extend_from_slice(&msg.recipient_id.to_le_bytes());
    out.extend_from_slice(&declared_data_u32.to_le_bytes());
    out.extend_from_slice(msg.data.as_bytes());
    Ok(out)
}

fn write_payload_header(
    out: &mut Vec<u8>,
    declared_len: usize,
    packet_id: u16,
    sender_id: u64,
    version: u64,
) -> Result<(), DiscoveryError> {
    let declared_len = u16::try_from(declared_len).map_err(|_| DiscoveryError::PacketTooLarge)?;
    out.extend_from_slice(&declared_len.to_le_bytes());
    out.extend_from_slice(&packet_id.to_le_bytes());
    out.extend_from_slice(&sender_id.to_le_bytes());
    out.extend_from_slice(&version.to_le_bytes());
    Ok(())
}

fn read_payload(payload: &[u8]) -> Result<(DiscoveryHeader, &[u8]), DiscoveryError> {
    let mut reader = ByteReader::new(payload);
    let declared = usize::from(reader.read_u16_le()?);
    if payload.len() < declared {
        return Err(DiscoveryError::Truncated);
    }
    let packet_id = reader.read_u16_le()?;
    let sender_id = reader.read_u64_le()?;
    let version = reader.read_u64_le()?;
    let body = reader.read_remaining();
    Ok((
        DiscoveryHeader {
            packet_id,
            sender_id,
            version,
        },
        body,
    ))
}

fn decode_packet(packet_id: u16, body: &[u8]) -> Result<DiscoveryPacket, DiscoveryError> {
    let mut reader = ByteReader::new(body);
    match packet_id {
        ID_REQUEST_PACKET => Ok(DiscoveryPacket::Request),
        ID_RESPONSE_PACKET => {
            let _ = reader.read_u32_le()?;
            let hex = reader.read_remaining();
            let application_data = decode_hex(hex)?;
            Ok(DiscoveryPacket::Response { application_data })
        }
        ID_MESSAGE_PACKET => Ok(DiscoveryPacket::Message(decode_message(body)?)),
        ID_RELIABLE_PACKET => {
            let recipient_id = reader.read_u64_le()?;
            let nonce = reader.read_u64_le()?;
            let sequence = reader.read_u64_le()?;
            let encapsulated = reader.read_remaining();
            let (inner_header, inner_body) = read_payload(encapsulated)?;
            if inner_header.packet_id != ID_MESSAGE_PACKET {
                return Err(DiscoveryError::UnexpectedEncapsulatedPacket(
                    inner_header.packet_id,
                ));
            }
            let message = decode_message(inner_body)?;
            Ok(DiscoveryPacket::Reliable(ReliablePacket {
                recipient_id,
                nonce,
                sequence,
                sender_id: inner_header.sender_id,
                message,
            }))
        }
        ID_ACKNOWLEDGEMENT_PACKET => {
            let recipient_id = reader.read_u64_le()?;
            let nonce = reader.read_u64_le()?;
            let sequence = reader.read_u64_le()?;
            Ok(DiscoveryPacket::Acknowledgement(AcknowledgementPacket {
                recipient_id,
                nonce,
                sequence,
            }))
        }
        other => Err(DiscoveryError::UnknownPacket(other)),
    }
}

fn decode_message(body: &[u8]) -> Result<MessagePacket, DiscoveryError> {
    let mut reader = ByteReader::new(body);
    let recipient_id = reader.read_u64_le()?;
    let _ = reader.read_u32_le()?;
    let raw = reader.read_remaining();
    let data = std::str::from_utf8(raw)
        .map_err(|_| DiscoveryError::InvalidUtf8)?
        .to_owned();
    Ok(MessagePacket { recipient_id, data })
}

fn encode_hex_into(bytes: &[u8], out: &mut Vec<u8>) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for &byte in bytes {
        if let (Some(&hi), Some(&lo)) = (
            HEX.get(usize::from(byte >> 4)),
            HEX.get(usize::from(byte & 0x0f)),
        ) {
            out.push(hi);
            out.push(lo);
        }
    }
}

fn decode_hex(hex: &[u8]) -> Result<Vec<u8>, DiscoveryError> {
    if !hex.len().is_multiple_of(2) {
        return Err(DiscoveryError::InvalidHex);
    }
    let decoded_len = hex.len() / 2;
    if decoded_len > MAX_DISCOVERY_PACKET_BYTES {
        return Err(DiscoveryError::PacketTooLarge);
    }
    if !hex.iter().all(u8::is_ascii_hexdigit) {
        return Err(DiscoveryError::InvalidHex);
    }
    let mut out = Vec::with_capacity(decoded_len);
    let (pairs, _) = hex.as_chunks::<2>();
    for &[hi, lo] in pairs {
        let high = hex_nibble(hi)?;
        let low = hex_nibble(lo)?;
        out.push((high << 4) | low);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Result<u8, DiscoveryError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(DiscoveryError::InvalidHex),
    }
}

fn write_var_u32(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn write_var_i32(out: &mut Vec<u8>, value: i32) {
    let encoded = ((value << 1) ^ (value >> 31)) as u32;
    write_var_u32(out, encoded);
}

fn write_var_str(out: &mut Vec<u8>, value: &str) {
    let len = u32::try_from(value.len()).unwrap_or(u32::MAX);
    write_var_u32(out, len);
    out.extend_from_slice(value.as_bytes());
}

struct ByteReader<'a> {
    buf: &'a [u8],
    cursor: usize,
}

impl<'a> ByteReader<'a> {
    const fn new(buf: &'a [u8]) -> Self {
        Self { buf, cursor: 0 }
    }

    const fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.cursor)
    }

    const fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    fn read_slice(&mut self, len: usize) -> Result<&'a [u8], DiscoveryError> {
        let end = self
            .cursor
            .checked_add(len)
            .ok_or(DiscoveryError::Truncated)?;
        let slice = self
            .buf
            .get(self.cursor..end)
            .ok_or(DiscoveryError::Truncated)?;
        self.cursor = end;
        Ok(slice)
    }

    fn read_array<const N: usize>(&mut self) -> Result<[u8; N], DiscoveryError> {
        self.read_slice(N)?
            .try_into()
            .map_err(|_| DiscoveryError::Truncated)
    }

    fn read_u8(&mut self) -> Result<u8, DiscoveryError> {
        let [byte] = self.read_array()?;
        Ok(byte)
    }

    fn read_u16_le(&mut self) -> Result<u16, DiscoveryError> {
        Ok(u16::from_le_bytes(self.read_array()?))
    }

    fn read_u32_le(&mut self) -> Result<u32, DiscoveryError> {
        Ok(u32::from_le_bytes(self.read_array()?))
    }

    fn read_u64_le(&mut self) -> Result<u64, DiscoveryError> {
        Ok(u64::from_le_bytes(self.read_array()?))
    }

    fn read_remaining(&mut self) -> &'a [u8] {
        let rest = self.buf.get(self.cursor..).unwrap_or(&[]);
        self.cursor = self.buf.len();
        rest
    }

    fn read_var_u32(&mut self) -> Result<u32, DiscoveryError> {
        let mut value = 0_u32;
        for index in 0..MAX_VAR_U32_BYTES {
            let byte = self.read_u8()?;
            if index == MAX_VAR_U32_BYTES - 1 && byte > 0x0f {
                return Err(DiscoveryError::VarIntTooLong);
            }
            value |= u32::from(byte & 0x7f) << (index * 7);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(DiscoveryError::VarIntTooLong)
    }

    fn read_var_i32(&mut self) -> Result<i32, DiscoveryError> {
        let raw = self.read_var_u32()?;
        Ok(((raw >> 1) as i32) ^ -((raw & 1) as i32))
    }

    fn read_var_str(&mut self, max_len: usize) -> Result<String, DiscoveryError> {
        let len = usize::try_from(self.read_var_u32()?)
            .map_err(|_| DiscoveryError::ServerDataTooLarge)?;
        if len > max_len {
            return Err(DiscoveryError::ServerDataTooLarge);
        }
        if len > self.remaining() {
            return Err(DiscoveryError::Truncated);
        }
        let bytes = self.read_slice(len)?;
        let text = std::str::from_utf8(bytes).map_err(|_| DiscoveryError::InvalidUtf8)?;
        Ok(text.to_owned())
    }
}
