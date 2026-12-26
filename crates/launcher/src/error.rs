use std::io;
use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("{path}: {source}")]
    File { path: PathBuf, source: io::Error },
    #[error(
        "`{0}` has no Cargo.toml, so it is not a module. If the module is in a folder inside it, move that folder to `modules`"
    )]
    NoManifest(PathBuf),
    #[error("{path}: {reason}")]
    InvalidManifest { path: PathBuf, reason: String },
    #[error("the name of the folder `{0}` has characters that cannot be used in a module")]
    InvalidFolder(PathBuf),
    #[error("`{first}` and `{second}` are the same module, \"{name}\". Remove one of them")]
    RepeatedModule {
        name: String,
        first: String,
        second: String,
    },
    #[error(
        "modules.toml names \"{module}\", but `modules` has no folder with that exact name. Folders found there: {folders}"
    )]
    UnknownModule { module: String, folders: String },
    #[error("modules.toml names \"{0}\" twice")]
    WrittenTwice(String),
    #[error("modules are built with the source code of xo: run it in the folder of xo")]
    NoSource,
    #[error("Rust is needed to build modules, but `{cargo}` did not start: {source}")]
    NoCargo { cargo: String, source: io::Error },
    #[error(
        "the server could not be built with its modules: the reason is above. Update the module it names, or remove it from modules.toml"
    )]
    NotBuilt,
    #[error(
        "`{0}` cannot be the name of a plugin: start with a letter and use only a-z, 0-9 and `-`"
    )]
    InvalidPluginName(String),
    #[error("`{0}` has no Cargo.toml, write the folder of a plugin")]
    NoPlugin(PathBuf),
    #[error(
        "the plugin was not built: the reason is above. If it says that `wasm32-wasip1` is not installed, run `rustup target add wasm32-wasip1`"
    )]
    PluginNotBuilt,
    #[error("the plugin was built, but xo cannot use it: {0}")]
    UnusablePlugin(#[from] xo_plugins::PluginError),
    #[error("write `new` or `build`, and then the name of the plugin")]
    NoPluginName,
}
