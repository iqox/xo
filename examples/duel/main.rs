#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod duel;

use std::process::ExitCode;

use duel::Duel;
use xo_server::api::Modules;

#[tokio::main]
async fn main() -> ExitCode {
    xo_server::run(Modules::default().with(Duel::default)).await
}
