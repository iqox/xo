#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod sub_chunk;
mod world;

pub use world::{FLOOR_Y, MAX_EDITED_BLOCKS, MAX_Y, MIN_Y, World, WorldError};
