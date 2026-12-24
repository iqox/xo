#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    xo_launcher::launch().await
}
