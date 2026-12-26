use std::path::Path;
use std::{fs, io};

use xo_player::Modules;
use xo_plugins::{MAX_PLUGIN_BYTES, Plugin, PluginError};

pub(crate) const PLUGINS_FOLDER: &str = "plugins";
const EXTENSION: &str = "wasm";

pub(crate) fn add_plugins(folder: &Path, mut modules: Modules) -> io::Result<Modules> {
    let entries = match fs::read_dir(folder) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(modules),
        entries => entries?,
    };
    let mut files = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|found| found == EXTENSION) {
            files.push(path);
        }
    }
    files.sort_unstable();
    for path in files {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let wrong = |err: &dyn std::fmt::Display| {
            io::Error::other(format!("the plugin {} did not load: {err}", path.display()))
        };
        let size = fs::metadata(&path).map_err(|err| wrong(&err))?.len();
        if size > MAX_PLUGIN_BYTES as u64 {
            return Err(wrong(&PluginError::TooLarge));
        }
        let code = fs::read(&path).map_err(|err| wrong(&err))?;
        let plugin = Plugin::load(&name, &code).map_err(|err| wrong(&err))?;
        tracing::info!(plugin = plugin.name(), "plugin loaded");
        modules = plugin.add_to(modules);
    }
    Ok(modules)
}
