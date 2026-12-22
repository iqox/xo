#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod player;
mod server;

pub use server::{GROUND, SPAWN, TestError, TestServer, catalog};
