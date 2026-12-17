#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod batch;
mod compression;
mod error;
mod header;

pub use batch::{
    BatchCodec, BatchLimits, BatchMode, BatchStage, DEFAULT_COMPRESSION_LEVEL,
    DEFAULT_COMPRESSION_THRESHOLD, DEFAULT_MAX_BATCH_PACKETS, DEFAULT_MAX_DECOMPRESSED_BYTES,
    DEFAULT_MAX_PACKET_BYTES, RAKNET_BATCH_HEADER,
};
pub use compression::CompressionAlgorithm;
pub use error::ProtocolError;
pub use header::{MAX_PACKET_ID, MAX_SUBCLIENT_ID, PacketHeader};
