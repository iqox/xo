use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::LaunchError;

const MANIFEST: &str = "Cargo.toml";
const BUILD_FOLDER: &str = "target";
const DEFAULT_LIST: &str = include_str!("../default.toml");

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct InstalledModule {
    pub name: String,
    pub folder: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleList {
    #[serde(default)]
    modules: Vec<String>,
}

#[derive(Deserialize)]
struct Manifest {
    package: Package,
}

#[derive(Deserialize)]
struct Package {
    name: String,
}

pub fn read_list(path: &Path) -> Result<Vec<String>, LaunchError> {
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => file
            .write_all(DEFAULT_LIST.as_bytes())
            .map_err(|err| file_error(path, err))?,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(file_error(path, err)),
    }
    let source = fs::read_to_string(path).map_err(|err| file_error(path, err))?;
    let list: ModuleList = toml::from_str(&source).map_err(|err| LaunchError::InvalidManifest {
        path: path.to_owned(),
        reason: err.to_string(),
    })?;
    Ok(list.modules)
}

pub fn folders_in(folder: &Path) -> Result<Vec<String>, LaunchError> {
    let in_folder = |source| file_error(folder, source);
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(in_folder(err)),
    };
    let mut folders = Vec::new();
    for entry in entries {
        let entry = entry.map_err(in_folder)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with('.') && entry.path().is_dir() {
            folders.push(name);
        }
    }
    folders.sort();
    Ok(folders)
}

pub fn installed_modules(
    folder: &Path,
    list: &[String],
) -> Result<Vec<InstalledModule>, LaunchError> {
    let folders = folders_in(folder)?;
    let mut modules: Vec<InstalledModule> = Vec::new();
    for name in list {
        if !folders.contains(name) {
            return Err(LaunchError::UnknownModule {
                module: name.clone(),
                folders: names_of(&folders),
            });
        }
        if name.contains(['"', '\\']) || name.chars().any(char::is_control) {
            return Err(LaunchError::InvalidFolder(folder.join(name)));
        }
        if modules.iter().any(|module| module.folder == *name) {
            return Err(LaunchError::WrittenTwice(name.clone()));
        }
        modules.push(InstalledModule {
            name: package_name(&folder.join(name))?,
            folder: name.clone(),
        });
    }
    Ok(modules)
}

fn names_of(folders: &[String]) -> String {
    if folders.is_empty() {
        "none".to_owned()
    } else {
        folders.join(", ")
    }
}

fn package_name(folder: &Path) -> Result<String, LaunchError> {
    let path = folder.join(MANIFEST);
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(LaunchError::NoManifest(folder.to_owned()));
        }
        Err(err) => return Err(file_error(&path, err)),
    };
    let invalid = |reason: String| LaunchError::InvalidManifest {
        path: path.clone(),
        reason,
    };
    let manifest: Manifest = toml::from_str(&source).map_err(|err| invalid(err.to_string()))?;
    let name = manifest.package.name;
    let is_plain = |sign: char| sign.is_ascii_alphanumeric() || matches!(sign, '-' | '_');
    if name.is_empty() || !name.chars().all(is_plain) {
        return Err(invalid(format!("\"{name}\" is not the name of a package")));
    }
    Ok(name)
}

pub fn files_of(folder: &Path) -> Result<String, LaunchError> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(current) = folders.pop() {
        let in_folder = |err| file_error(&current, err);
        for entry in fs::read_dir(&current).map_err(in_folder)? {
            let entry = entry.map_err(in_folder)?;
            let name = entry.file_name();
            if name == BUILD_FOLDER || name.to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path();
            let details = entry.metadata().map_err(|err| file_error(&path, err))?;
            if details.is_dir() {
                folders.push(path);
                continue;
            }
            let changed = details.modified().map_err(|err| file_error(&path, err))?;
            found.push(format!(
                "{} {} {changed:?}\n",
                path.display(),
                details.len()
            ));
        }
    }
    found.sort();
    Ok(found.concat())
}

pub(crate) fn file_error(path: &Path, source: io::Error) -> LaunchError {
    LaunchError::File {
        path: PathBuf::from(path),
        source,
    }
}
