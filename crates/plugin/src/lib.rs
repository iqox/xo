#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod inner;
mod player;
mod state;
mod timer;
mod wire;
mod world;

pub use player::{Player, players};
pub use timer::{Timer, after, every, minutes, seconds};
pub use world::{Answer, Block, Position, allow, block_at, broadcast, deny, set_block, world_name};
pub use xo_plugin_macros::{command, event};
