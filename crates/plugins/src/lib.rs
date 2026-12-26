#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod act;
mod blocks;
mod bots;
mod check;
mod combat;
mod events;
mod menu;
mod options;
mod plugin;
mod running;
mod sandbox;
mod saved;
mod setup;
mod shelf;

pub use options::{
    MAX_OPTION_COMMENT_BYTES, MAX_OPTION_NAME_BYTES, MAX_OPTION_TEXT_BYTES, MAX_OPTIONS,
    MAX_OPTIONS_FILE_BYTES, OptionError,
};
pub use plugin::{MAX_PLUGIN_BYTES, MAX_PLUGIN_FILE_BYTES, Plugin, PluginError};
pub use running::MAX_FAILURES;
pub use sandbox::{FUEL_PER_TICK, MAX_ASKS_PER_TICK, MAX_PLUGIN_MEMORY};
pub use shelf::{Plugins, Shelf};
