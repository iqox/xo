#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod ack;
mod address;
mod connected;
mod cookie;
mod error;
mod frame;
mod listener;
mod offline;
mod rate;
mod reassembly;
mod seq;
mod session;

pub use ack::{AckKind, AckPacket, ID_ACK, ID_NACK, MAX_ACK_SEQUENCES, decode_ack, encode_ack};
pub use address::{IPV4_WIRE_LEN, IPV6_WIRE_LEN, read_address, write_address};
pub use connected::{
    ConnectedPacket, SYSTEM_ADDRESS_COUNT, decode_connected, default_system_addresses,
    encode_connected,
};
pub use cookie::{COOKIE_ROTATION_MS, CookieJar};
pub use error::RakNetError;
pub use frame::{
    DATAGRAM_DEFAULT_FLAGS, DATAGRAM_HEADER_LEN, DATAGRAM_VALID_FLAG, Datagram, Frame,
    MAX_FRAMES_PER_DATAGRAM, MAX_ORDER_CHANNELS, MAX_SENT_SPLIT_PARTS, MAX_SPLIT_PARTS,
    Reliability, SPLIT_HEADER_LEN, SplitHeader, decode_datagram, encode_datagram, split_payload,
};
pub use listener::{
    Connection, DEFAULT_ACCEPT_BACKLOG, DEFAULT_BLOCK_DURATION_MS, DEFAULT_HANDSHAKE_TIMEOUT_MS,
    DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_CONNECTIONS_PER_IP, DEFAULT_SESSION_QUEUE,
    DEFAULT_SOCKET_BUFFER_BYTES, DEFAULT_TICK_MS, ListenerConfig, MAX_BLOCKED_IPS, RakNetListener,
};
pub use offline::{
    MAX_MTU, MAX_PONG_DATA_LEN, MIN_MTU, OfflinePacket, RAKNET_MAGIC, RAKNET_PROTOCOL_VERSION,
    ServerAdvertisement, UDP_HEADER_OVERHEAD, clamp_mtu, decode_offline, encode_offline,
};
pub use rate::{
    Admission, DEFAULT_GLOBAL_PACKET_LIMIT, DEFAULT_PACKET_LIMIT, MAX_RATE_TRACKED_IPS,
    RATE_WINDOW_MS, RateLimiter,
};
pub use reassembly::{MAX_CONCURRENT_SPLITS, MAX_REASSEMBLED_BYTES, Reassembler, SPLIT_TIMEOUT_MS};
pub use seq::{SEQ24_MASK, Seq24};
pub use session::{
    IDLE_TIMEOUT_MS, INITIAL_CWND, MAX_CWND, MAX_DATAGRAM_WINDOW, MAX_ORDER_PENDING_BYTES,
    MAX_ORDER_WINDOW, MAX_OUTBOUND_FRAMES, MAX_RELIABLE_WINDOW, MAX_RESEND_QUEUE, MAX_RTO_MS,
    MAX_SPLITS_IN_FLIGHT, MIN_CWND, MIN_RTO_MS, NACK_DELAY_MS, PING_INTERVAL_MS, PING_TIMEOUT_MS,
    Session, SessionEvent, SessionState, UNANSWERED_TIMEOUT_MS,
};
