use std::path::Path;
use std::{fs, io};

use xo_player::{MAX_OPTIONS_NAME_BYTES, vanilla_commands};
use xo_plugins::{MAX_PLUGIN_FILE_BYTES, Plugin, PluginError, Plugins};

use crate::{MAX_CONFIG_BYTES, read_settings, write_defaults};

pub const PLUGINS_FOLDER: &str = "plugins";
const EXTENSION: &str = "wasm";

pub fn read_plugins(
    folder: &Path,
    options_folder: &Path,
    module_options: &[&str],
) -> io::Result<Plugins> {
    let loaded = load_plugins(folder, module_options)?;
    configure_plugins(loaded, options_folder)
}

pub fn reload_plugins(
    folder: &Path,
    options_folder: &Path,
    module_options: &[&str],
    opened: &Plugins,
) -> io::Result<Plugins> {
    let loaded = load_plugins(folder, module_options)?;
    let next: Plugins = loaded.iter().cloned().collect();
    opened.check_reload(&next).map_err(io::Error::other)?;
    configure_plugins(loaded, options_folder)
}

fn load_plugins(folder: &Path, module_options: &[&str]) -> io::Result<Vec<Plugin>> {
    let entries = match fs::read_dir(folder) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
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
    let mut loaded = Vec::new();
    let mut commands = vanilla_commands().map_err(io::Error::other)?;
    for path in files {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let wrong = |err: &dyn std::fmt::Display| {
            io::Error::other(format!("the plugin {} did not load: {err}", path.display()))
        };
        let size = fs::metadata(&path).map_err(|err| wrong(&err))?.len();
        if size > MAX_PLUGIN_FILE_BYTES as u64 {
            return Err(wrong(&PluginError::TooLarge));
        }
        let code = fs::read(&path).map_err(|err| wrong(&err))?;
        let plugin = Plugin::load(&name, &code).map_err(|err| wrong(&err))?;
        if plugin.has_options() {
            check_options_name(plugin.name(), module_options).map_err(|err| wrong(&err))?;
        }
        let more = plugin.commands().to_vec();
        commands = commands.with(more).map_err(|err| wrong(&err))?;
        loaded.push(plugin);
    }
    Ok(loaded)
}

fn configure_plugins(loaded: Vec<Plugin>, options_folder: &Path) -> io::Result<Plugins> {
    let mut pending = Vec::new();
    let mut plugins = Vec::with_capacity(loaded.len());
    for plugin in loaded {
        let Some(defaults) = plugin.default_options() else {
            plugins.push(plugin);
            continue;
        };
        let path = options_folder.join(format!("{}.toml", plugin.name()));
        if path.try_exists()? {
            let written = read_settings(&path, MAX_CONFIG_BYTES)?;
            let configured = plugin.with_options(&written).map_err(io::Error::other)?;
            plugins.push(configured);
        } else {
            let configured = plugin.with_options(&defaults).map_err(io::Error::other)?;
            pending.push((path, defaults));
            plugins.push(configured);
        }
    }
    if !pending.is_empty() {
        fs::create_dir_all(options_folder)?;
        for (path, defaults) in pending {
            write_defaults(&path, &defaults)?;
        }
    }
    if !plugins.is_empty() {
        let names: Vec<&str> = plugins.iter().map(Plugin::name).collect();
        tracing::info!("plugins: {}", names.join(", "));
    }
    Ok(plugins.into_iter().collect())
}

fn check_options_name(name: &str, module_options: &[&str]) -> Result<(), String> {
    let is_plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    let is_allowed = (1..=MAX_OPTIONS_NAME_BYTES).contains(&name.len())
        && name
            .bytes()
            .all(|byte| is_plain(byte) || matches!(byte, b'-' | b'_'));
    if !is_allowed {
        return Err(format!("`{name}` cannot be the name of a file of options"));
    }
    if module_options.contains(&name) {
        return Err(format!("a module already has the options `{name}`"));
    }
    Ok(())
}
