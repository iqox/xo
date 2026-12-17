#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod address;
mod error;
mod offline;

pub use address::{IPV4_WIRE_LEN, IPV6_WIRE_LEN, read_address, write_address};
pub use error::RakNetError;
pub use offline::{
    MAX_MTU, MAX_PONG_DATA_LEN, MIN_MTU, OfflinePacket, RAKNET_MAGIC, RAKNET_PROTOCOL_VERSION,
    ServerAdvertisement, UDP_HEADER_OVERHEAD, clamp_mtu, decode_offline, encode_offline,
};
