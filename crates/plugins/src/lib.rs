#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod act;
mod blocks;
mod check;
mod events;
mod menu;
mod plugin;
mod running;
mod sandbox;
mod shelf;

pub use plugin::{MAX_PLUGIN_BYTES, Plugin, PluginError};
pub use running::MAX_FAILURES;
pub use sandbox::{FUEL_PER_TICK, MAX_ASKS_PER_TICK, MAX_PLUGIN_MEMORY};
pub use shelf::{Plugins, Shelf};
