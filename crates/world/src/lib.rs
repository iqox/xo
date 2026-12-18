#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod sub_chunk;
mod world;

pub use world::{
    MAX_EDITED_BLOCKS, MAX_Y, MIN_Y, PLATFORM_CHUNK_RADIUS, PLATFORM_Y, World, WorldError,
};
