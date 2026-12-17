#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod io;

pub use io::{DecodeError, EncodeError, Reader, Writer};
