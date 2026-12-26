#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod bot;
mod combat;
mod custom;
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

pub use bot::{Bot, Steering};
pub use combat::{Armour, Combat, Effect, Projectile};
pub use custom::{
    BlockValue, CustomBlock, CustomItem, Feature, Look, add_block, add_item, turn_off,
};
pub use item::Item;
pub use menu::Menu;
pub use player::{Player, players};
pub use saved::{Pending, Place, SERVER, Saved, Server, ranked, saved};
pub use show::{GameMode, Title};
pub use timer::{Timer, after, every, minutes, seconds};
pub use world::{
    Answer, Block, Position, allow, allow_if, block_at, broadcast, deny, explode, fill,
    is_main_world, set_block, set_combat, show_health_below_names, show_scores_in_list, world_name,
};
pub use xo_plugin_macros::{command, event};
