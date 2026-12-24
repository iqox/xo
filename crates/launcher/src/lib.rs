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
pub use installed::{InstalledModule, files_of, folders_in, installed_modules, read_list};
pub use program::{PROGRAM_NAME, Program};

const MODULES_FOLDER: &str = "modules";
const LIST_FILE: &str = "modules.toml";

pub async fn launch() -> ExitCode {
    if env::args_os().len() > 1 {
        return xo_server::run(Modules::default()).await;
    }
    xo_server::start_logs();
    let launched = async {
        let folder = Path::new(MODULES_FOLDER);
        let list = read_list(Path::new(LIST_FILE))?;
        let modules = installed_modules(folder, &list)?;
        let program = Program::new(&modules)?;
        for name in folders_in(folder)? {
            if !list.contains(&name) {
                tracing::info!(name, "module not used, write it in modules.toml to use it");
            }
        }
        if modules.is_empty() {
            return Ok(None);
        }
        for InstalledModule { name, folder } in &modules {
            tracing::info!(name, folder, "module in use");
        }
        tracing::info!("preparing the server with its modules, the first time takes minutes");
        let server = build::build(&modules, &program).await?;
        build::start(&server).await.map(Some)
    };
    match launched.await {
        Ok(Some(ended)) => ended,
        Ok(None) => xo_server::run(Modules::default()).await,
        Err::<_, LaunchError>(reason) => {
            tracing::error!("{reason}");
            ExitCode::FAILURE
        }
    }
}
