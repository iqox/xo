use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::LaunchError;

const MANIFEST: &str = "Cargo.toml";
const BUILD_FOLDER: &str = "target";

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct InstalledModule {
    pub name: String,
    pub folder: String,
}

#[derive(Deserialize)]
struct Manifest {
    package: Package,
}

#[derive(Deserialize)]
struct Package {
    name: String,
}

pub fn installed_modules(folder: &Path) -> Result<Vec<InstalledModule>, LaunchError> {
    let in_folder = |source| file_error(folder, source);
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(in_folder(err)),
    };
    let mut modules = Vec::new();
    for entry in entries {
        let path = entry.map_err(in_folder)?.path();
        let name = path.file_name().and_then(|name| name.to_str());
        if name.is_some_and(|name| name.starts_with('.')) || !path.is_dir() {
            continue;
        }
        let Some(name) = name.filter(|name| !name.contains(['"', '\\']) && !has_control(name))
        else {
            return Err(LaunchError::InvalidFolder(path));
        };
        modules.push(InstalledModule {
            name: package_name(&path)?,
            folder: name.to_owned(),
        });
    }
    modules.sort();
    Ok(modules)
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

fn has_control(name: &str) -> bool {
    name.chars().any(char::is_control)
}

pub(crate) fn file_error(path: &Path, source: io::Error) -> LaunchError {
    LaunchError::File {
        path: PathBuf::from(path),
        source,
    }
}
