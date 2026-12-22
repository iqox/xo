#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod command;
mod parse;
mod set;

pub use command::{Access, Command, Parameter, ParameterKind};
pub use parse::{Argument, Call, CommandError, Coordinate, Target};
pub use set::{CommandSet, CommandSetError};
