#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod build;
mod error;
mod installed;
mod program;
mod workshop;

use std::env;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::ExitCode;

use xo_server::api::Modules;

pub use error::LaunchError;
pub use installed::{InstalledModule, files_of, folders_in, installed_modules, read_list};
pub use program::{PROGRAM_NAME, Program};
pub use workshop::{build_plugin, create_plugin};

const MODULES_FOLDER: &str = "modules";
const LIST_FILE: &str = "modules.toml";

pub async fn launch() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    if let Some(action @ ("new" | "build")) = arguments.next().as_deref().and_then(OsStr::to_str) {
        xo_server::start_logs();
        let done = work_on_plugin(action, arguments.next(), arguments.next());
        return done.map_or_else(
            |reason| {
                tracing::error!("{reason}");
                ExitCode::FAILURE
            },
            |()| ExitCode::SUCCESS,
        );
    }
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

fn work_on_plugin(
    action: &str,
    name: Option<OsString>,
    extra: Option<OsString>,
) -> Result<(), LaunchError> {
    let (Some(name), None) = (name, extra) else {
        return Err(LaunchError::NoPluginName);
    };
    let place = Path::new(".");
    if action == "new" {
        let name = name.to_string_lossy();
        create_plugin(place, &name)?;
        tracing::info!(
            "the plugin is in the folder `{name}`: change src/lib.rs, then `xo build {name}`"
        );
    } else {
        let file = build_plugin(place, Path::new(&name))?;
        let file = file.display();
        tracing::info!("{file} is ready: write `reload` in the server to use it");
    }
    Ok(())
}
