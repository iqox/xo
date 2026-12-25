#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod archive;
mod delivery;
mod error;
mod manifest;
mod pack;

pub use archive::{MAX_PACK_FILES, MAX_PATH_BYTES, MAX_UNPACKED_BYTES};
pub use delivery::{CHUNK_BYTES, CHUNK_INTERVAL_MS, DeliveryError, PackDelivery};
pub use error::PackError;
pub use manifest::MAX_MANIFEST_BYTES;
pub use pack::{
    KEY_BYTES, MAX_ADDRESS_BYTES, MAX_PACK_BYTES, MAX_PACKS, MAX_TOTAL_BYTES, Pack, PackSet,
};
