#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod access;
mod error;
mod options;
mod server;

pub use access::AccessList;
pub use error::ConfigError;
pub use server::{
    CHUNK_RADIUS, CONNECTIONS_PER_ADDRESS, DEFAULT_FILE, DESCRIPTION_CHARACTERS, NAME_CHARACTERS,
    PLAYERS, PORTS, ServerConfig,
};
