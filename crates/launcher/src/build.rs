use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Output, Stdio};

use serde::Deserialize;
use tokio::process::Command;

use crate::MODULES_FOLDER;
use crate::error::LaunchError;
use crate::installed::{InstalledModule, file_error, files_of};
use crate::program::Program;

const SERVER_MANIFEST: &str = "crates/server/Cargo.toml";
const LOCK_FILE: &str = "Cargo.lock";
const KNOWN_LOCK_FILE: &str = "xo.lock";
const TARGET_FOLDER: &str = "target";
const PROGRAM_FOLDER: &str = "target/modules";
const OUTER_PACKAGE: [&str; 2] = ["CARGO_MANIFEST_", "CARGO_PKG_"];

pub(crate) async fn build(
    modules: &[InstalledModule],
    program: &Program,
) -> Result<PathBuf, LaunchError> {
    if !Path::new(SERVER_MANIFEST).is_file() {
        return Err(LaunchError::NoSource);
    }
    let folder = Path::new(PROGRAM_FOLDER);
    let sources = folder.join("src");
    fs::create_dir_all(&sources).map_err(|err| file_error(&sources, err))?;
    keep(&folder.join("Cargo.toml"), &program.manifest)?;
    keep(&sources.join("main.rs"), &program.source)?;
    follow_lock_file(folder)?;

    let cargo = Cargo::new(folder);
    let mut changed = Vec::new();
    for module in modules {
        let files = files_of(&Path::new(MODULES_FOLDER).join(&module.folder))?;
        let known = folder.join(format!("{}.files", module.name));
        if read(&known)? != files {
            cargo.forget(&module.name).await?;
            changed.push((known, files));
        }
    }
    let program = cargo.build().await?;
    for (known, files) in changed {
        keep(&known, &files)?;
    }
    Ok(program)
}

fn cargo_program() -> String {
    env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned())
}

pub(crate) fn cargo(action: &str) -> std::process::Command {
    let mut command = std::process::Command::new(cargo_program());
    command.arg(action);
    for (name, _) in env::vars_os() {
        let text = name.to_string_lossy();
        if OUTER_PACKAGE.iter().any(|prefix| text.starts_with(prefix)) {
            command.env_remove(&name);
        }
    }
    command
}

struct Cargo {
    program: String,
    manifest: PathBuf,
}

impl Cargo {
    fn new(folder: &Path) -> Self {
        Self {
            program: cargo_program(),
            manifest: folder.join("Cargo.toml"),
        }
    }

    async fn forget(&self, module: &str) -> Result<(), LaunchError> {
        let mut clean = self.command("clean");
        clean.args(["--package", module]).stderr(Stdio::null());
        self.output(clean).await.map(drop)
    }

    async fn build(&self) -> Result<PathBuf, LaunchError> {
        let mut build = self.command("build");
        build.arg("--message-format=json-render-diagnostics");
        let output = self.output(build).await?;
        let messages = String::from_utf8_lossy(&output.stdout);
        let mut programs = messages.lines().filter_map(|line| {
            let message: BuildMessage = serde_json::from_str(line).ok()?;
            message.executable
        });
        let program = programs.next_back().filter(|_| output.status.success());
        program.ok_or(LaunchError::NotBuilt)
    }

    fn command(&self, action: &str) -> Command {
        let mut command = Command::from(cargo(action));
        command
            .arg("--manifest-path")
            .arg(&self.manifest)
            .args(["--target-dir", TARGET_FOLDER])
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        if !cfg!(debug_assertions) {
            command.arg("--release");
        }
        command
    }

    async fn output(&self, mut command: Command) -> Result<Output, LaunchError> {
        let running = command.spawn();
        let output = async { running?.wait_with_output().await };
        output.await.map_err(|source| LaunchError::NoCargo {
            cargo: self.program.clone(),
            source,
        })
    }
}

#[derive(Deserialize)]
struct BuildMessage {
    executable: Option<PathBuf>,
}

#[cfg(unix)]
pub(crate) async fn start(program: &Path) -> Result<ExitCode, LaunchError> {
    use std::os::unix::process::CommandExt;

    let failure = std::process::Command::new(program).exec();
    Err(file_error(program, failure))
}

#[cfg(windows)]
pub(crate) async fn start(program: &Path) -> Result<ExitCode, LaunchError> {
    use tokio::signal::windows;

    let in_program = |err| file_error(program, err);
    let mut interrupted = windows::ctrl_c().map_err(in_program)?;
    let mut window_closed = windows::ctrl_close().map_err(in_program)?;
    let mut logged_off = windows::ctrl_logoff().map_err(in_program)?;
    let mut turned_off = windows::ctrl_shutdown().map_err(in_program)?;
    let mut server = Command::new(program).spawn().map_err(in_program)?;
    loop {
        tokio::select! {
            status = server.wait() => {
                let is_success = status.map_err(in_program)?.success();
                return Ok(if is_success { ExitCode::SUCCESS } else { ExitCode::FAILURE });
            }
            _ = interrupted.recv() => {}
            _ = window_closed.recv() => {}
            _ = logged_off.recv() => {}
            _ = turned_off.recv() => {}
        }
    }
}

fn follow_lock_file(folder: &Path) -> Result<(), LaunchError> {
    let lock = read(Path::new(LOCK_FILE))?;
    let known = folder.join(KNOWN_LOCK_FILE);
    if lock.is_empty() || read(&known)? == lock {
        return Ok(());
    }
    keep(&folder.join(LOCK_FILE), &lock)?;
    keep(&known, &lock)
}

fn read(path: &Path) -> Result<String, LaunchError> {
    match fs::read_to_string(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        content => content.map_err(|err| file_error(path, err)),
    }
}

fn keep(path: &Path, content: &str) -> Result<(), LaunchError> {
    if read(path)? == content {
        return Ok(());
    }
    fs::write(path, content).map_err(|err| file_error(path, err))
}
