use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::Deserialize;
use xo_plugins::Plugin;

use crate::build::cargo;
use crate::error::LaunchError;
use crate::installed::file_error;

const PLUGINS_FOLDER: &str = "plugins";
const TARGET: &str = "wasm32-wasip1";
const LOCAL_KIT: &str = "crates/plugin/Cargo.toml";
const MAX_NAME_BYTES: usize = 64;
const EXAMPLE: &str = r#"use xo::*;

#[event]
fn join(player: Player) {
    player.message(format!("Welcome, {}!", player.name()));
}

#[command("Heals you")]
fn heal(player: Player, amount: Option<u8>) {
    player.heal(amount.unwrap_or(20));
}
"#;

pub fn create_plugin(place: &Path, name: &str) -> Result<PathBuf, LaunchError> {
    let is_plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    let starts_well = name.starts_with(|first: char| first.is_ascii_lowercase());
    if !starts_well || name.len() > MAX_NAME_BYTES || !name.bytes().all(is_plain) {
        return Err(LaunchError::InvalidPluginName(name.to_owned()));
    }
    let kit = if place.join(LOCAL_KIT).is_file() {
        r#"path = "../crates/plugin""#
    } else {
        "git = \"https:\x2f\x2fgithub.com/iqox/xo\""
    };
    let folder = place.join(name);
    fs::create_dir(&folder).map_err(|err| file_error(&folder, err))?;
    let sources = folder.join("src");
    fs::create_dir(&sources).map_err(|err| file_error(&sources, err))?;
    let manifest = format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
xo = {{ package = "xo-plugin", {kit} }}

[profile.release]
opt-level = "s"
lto = true
strip = true
panic = "abort"

[workspace]
"#
    );
    let files = [
        (folder.join("Cargo.toml"), manifest.as_str()),
        (folder.join(".gitignore"), "/target/\n"),
        (sources.join("lib.rs"), EXAMPLE),
    ];
    for (path, content) in files {
        fs::write(&path, content).map_err(|err| file_error(&path, err))?;
    }
    Ok(folder)
}

pub fn build_plugin(place: &Path, folder: &Path) -> Result<PathBuf, LaunchError> {
    let manifest = place.join(folder).join("Cargo.toml");
    if !manifest.is_file() {
        return Err(LaunchError::NoPlugin(folder.to_owned()));
    }
    let mut build = cargo("build");
    build
        .args(["--release", "--target", TARGET])
        .arg("--message-format=json-render-diagnostics")
        .arg("--manifest-path")
        .arg(&manifest)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit());
    let output = build.output().map_err(|source| LaunchError::NoCargo {
        cargo: build.get_program().to_string_lossy().into_owned(),
        source,
    })?;
    let messages = String::from_utf8_lossy(&output.stdout);
    let mut files = messages.lines().filter_map(|line| {
        let message: Artifact = serde_json::from_str(line).ok()?;
        let is_plugin = |file: &PathBuf| file.extension().is_some_and(|kind| kind == "wasm");
        message.filenames.into_iter().find(is_plugin)
    });
    let built = files.next_back().filter(|_| output.status.success());
    let built = built.ok_or(LaunchError::PluginNotBuilt)?;
    let name = built.file_stem().unwrap_or_default().to_string_lossy();
    let name = name.replace('_', "-");
    let code = fs::read(&built).map_err(|err| file_error(&built, err))?;
    Plugin::load(&name, &code)?;
    let plugins = place.join(PLUGINS_FOLDER);
    fs::create_dir_all(&plugins).map_err(|err| file_error(&plugins, err))?;
    let file = plugins.join(format!("{name}.wasm"));
    let unfinished = plugins.join(format!("{name}.wasm.new"));
    let written = fs::write(&unfinished, code).and_then(|()| fs::rename(&unfinished, &file));
    written.map_err(|err: io::Error| file_error(&file, err))?;
    Ok(file)
}

#[derive(Deserialize)]
struct Artifact {
    filenames: Vec<PathBuf>,
}
