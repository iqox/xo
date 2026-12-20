#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod checksum;
mod error;
mod log;
mod manifest;
mod snapshot;
mod table;

pub use error::{Damage, LevelDbError};
pub use snapshot::{MAX_FILE_BYTES, Snapshot};
pub use table::MAX_BLOCK_BYTES;
