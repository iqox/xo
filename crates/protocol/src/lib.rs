#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod batch;
mod compression;
mod crypto;
mod error;
mod header;

pub use batch::{
    BatchCodec, BatchLimits, BatchMode, BatchStage, DEFAULT_COMPRESSION_LEVEL,
    DEFAULT_COMPRESSION_THRESHOLD, DEFAULT_MAX_BATCH_PACKETS, DEFAULT_MAX_DECOMPRESSED_BYTES,
    DEFAULT_MAX_PACKET_BYTES, RAKNET_BATCH_HEADER,
};
pub use compression::CompressionAlgorithm;
pub use crypto::{
    ENCRYPTION_KEY_LEN, ENCRYPTION_TRAILER_LEN, PacketCipher, derive_key_from_secret,
    derive_shared_key, derive_shared_key_from_scalar, public_key_spki_from_scalar,
};
pub use error::ProtocolError;
pub use header::{MAX_PACKET_ID, MAX_SUBCLIENT_ID, PacketHeader};
