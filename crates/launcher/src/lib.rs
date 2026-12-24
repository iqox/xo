#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod build;
mod error;
mod installed;
mod program;

use std::env;
use std::path::Path;
use std::process::ExitCode;

use xo_server::api::Modules;

pub use error::LaunchError;
pub use installed::{InstalledModule, files_of, installed_modules};
pub use program::{PROGRAM_NAME, Program};

const MODULES_FOLDER: &str = "modules";

pub async fn launch() -> ExitCode {
    if env::args_os().len() > 1 {
        return xo_server::run(Modules::default()).await;
    }
    xo_server::start_logs();
    let launched = async {
        let config = xo_server::load_config().map_err(|err| err.to_string())?;
        let modules =
            installed_modules(Path::new(MODULES_FOLDER)).map_err(|err| err.to_string())?;
        let program = Program::new(&modules, &config).map_err(|err| err.to_string())?;
        if modules.is_empty() {
            return Ok(None);
        }
        for InstalledModule { name, folder } in &modules {
            tracing::info!(name, folder, "module found");
        }
        tracing::info!("preparing the server with its modules, the first time takes minutes");
        let server = build::build(&modules, &program)
            .await
            .map_err(|err| err.to_string())?;
        let ended = build::start(&server).await;
        ended.map(Some).map_err(|err| err.to_string())
    };
    match launched.await {
        Ok(Some(ended)) => ended,
        Ok(None) => xo_server::run(Modules::default()).await,
        Err::<_, String>(reason) => {
            tracing::error!("{reason}");
            ExitCode::FAILURE
        }
    }
}
