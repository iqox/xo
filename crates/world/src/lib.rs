#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod biomes;
mod block_data;
mod block_set;
mod column;
mod disk;
mod generator;
mod sub_chunk;
mod upgrade;
mod world;

pub use block_data::{ITEM_TAG_FIELD, visible_block_data};
pub use block_set::BlockSet;
pub use column::Column;
pub use disk::{
    BLOCK_STATE_VERSION, CHUNK_VERSION, DiskError, DiskRecord, MAX_PENDING_BLOCKS,
    MAX_UNKNOWN_STATE_BYTES, OLDEST_CHUNK_VERSION, column_prefix,
};
pub use generator::{FlatGenerator, Generator};
pub use upgrade::{BlockUpgrades, ResolvedBlock, UpgradeError};
pub use world::{MAX_Y, MIN_Y, SavedColumn, UnsavedColumn, World, WorldError, column_position};
