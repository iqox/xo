#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod inner;
mod item;
mod menu;
mod options;
mod player;
mod saved;
mod show;
mod state;
mod timer;
mod wire;
mod world;

pub use item::Item;
pub use menu::Menu;
pub use player::{Player, players};
pub use saved::{Pending, Place, SERVER, Saved, Server, ranked, saved};
pub use show::{GameMode, Title};
pub use timer::{Timer, after, every, minutes, seconds};
pub use world::{
    Answer, Block, Position, allow, allow_if, block_at, broadcast, deny, fill, is_main_world,
    set_block, world_name,
};
pub use xo_plugin_macros::{command, event};
