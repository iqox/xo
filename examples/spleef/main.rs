#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod spleef;

use std::process::ExitCode;

use spleef::Spleef;
use xo_server::api::Modules;

#[tokio::main]
async fn main() -> ExitCode {
    xo_server::run(Modules::default().with(Spleef::default)).await
}
