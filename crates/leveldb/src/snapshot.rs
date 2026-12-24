use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::error::{Damage, LevelDbError};
use crate::log::{operations, records};
use crate::manifest::Manifest;
use crate::table::{Table, VisitEntry};

pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_KEPT_KEY_BYTES: usize = 1024 * 1024 * 1024;

const CURRENT: &str = "CURRENT";
const MANIFEST_PREFIX: &str = "MANIFEST-";
const TABLE_EXTENSIONS: [&str; 2] = ["ldb", "sst"];
const PUT: u64 = 1;
const BYTES_PER_KEPT_KEY: usize = 64;

#[derive(Debug)]
pub struct Snapshot {
    folder: PathBuf,
    current: Vec<u8>,
    manifest_name: String,
    manifest: Vec<u8>,
    tables: Vec<String>,
    logs: Vec<(String, Vec<u8>)>,
}

impl Snapshot {
    pub fn open(folder: &Path) -> Result<Self, LevelDbError> {
        let current = read(folder, CURRENT)?;
        let manifest_name = std::str::from_utf8(&current)
            .ok()
            .and_then(|name| name.strip_suffix('\n'))
            .map(|name| name.strip_suffix('\r').unwrap_or(name))
            .filter(|name| {
                name.strip_prefix(MANIFEST_PREFIX)
                    .is_some_and(|number| number.parse::<u64>().is_ok())
            })
            .ok_or_else(|| Damage::Current.of(CURRENT))?
            .to_owned();
        let manifest = read(folder, &manifest_name)?;
        let version = Manifest::read(&manifest).map_err(|damage| damage.of(&manifest_name))?;
        let tables = version
            .tables
            .iter()
            .map(|number| table_name(folder, *number))
            .collect();
        let logs = log_names(folder, &version)?
            .into_iter()
            .map(|name| {
                let bytes = read(folder, &name)?;
                Ok((name, bytes))
            })
            .collect::<Result<_, LevelDbError>>()?;
        Ok(Self {
            folder: folder.to_owned(),
            current,
            manifest_name,
            manifest,
            tables,
            logs,
        })
    }

    pub fn visit<E: From<LevelDbError>>(
        &self,
        mut visit: impl FnMut(&[u8], &[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut latest: HashMap<Vec<u8>, u64> = HashMap::new();
        let mut kept_bytes = 0;
        self.for_each::<LevelDbError>(&mut |key, trailer, _| {
            match latest.get_mut(key) {
                Some(known) => *known = trailer.max(*known),
                None => {
                    kept_bytes += key.len() + BYTES_PER_KEPT_KEY;
                    if kept_bytes > MAX_KEPT_KEY_BYTES {
                        return Err(LevelDbError::TooManyKeys);
                    }
                    latest.insert(key.to_vec(), trailer);
                }
            }
            Ok(())
        })?;
        self.for_each::<E>(&mut |key, trailer, value| {
            if latest.get(key) != Some(&trailer) {
                return Ok(());
            }
            latest.remove(key);
            if trailer & 0xff == PUT {
                visit(key, value)?;
            }
            Ok(())
        })?;
        Ok(self.check_unchanged()?)
    }

    fn for_each<E: From<LevelDbError>>(&self, visit: &mut VisitEntry<'_, E>) -> Result<(), E> {
        for name in &self.tables {
            let file = File::open(self.folder.join(name)).map_err(|source| LevelDbError::File {
                file: name.clone(),
                source,
            })?;
            Table::new(name.clone(), file)?.visit(visit)?;
        }
        for (name, bytes) in &self.logs {
            for batch in records(bytes).map_err(|damage| damage.of(name))? {
                for (key, sequence, value) in
                    operations(&batch).map_err(|damage| damage.of(name))?
                {
                    let trailer = sequence << 8 | u64::from(value.is_some());
                    visit(key, trailer, value.unwrap_or_default())?;
                }
            }
        }
        Ok(())
    }

    fn check_unchanged(&self) -> Result<(), LevelDbError> {
        let version =
            Manifest::read(&self.manifest).map_err(|damage| damage.of(&self.manifest_name))?;
        let mut same = read(&self.folder, CURRENT)? == self.current
            && read(&self.folder, &self.manifest_name)? == self.manifest
            && log_names(&self.folder, &version)?.len() == self.logs.len();
        for (name, bytes) in &self.logs {
            same = same && read(&self.folder, name)? == *bytes;
        }
        if same {
            Ok(())
        } else {
            Err(LevelDbError::Changed)
        }
    }
}

fn table_name(folder: &Path, number: u64) -> String {
    let [name, old_name] = TABLE_EXTENSIONS.map(|extension| format!("{number:06}.{extension}"));
    if !folder.join(&name).exists() && folder.join(&old_name).exists() {
        return old_name;
    }
    name
}

fn log_names(folder: &Path, manifest: &Manifest) -> Result<Vec<String>, LevelDbError> {
    let list = || -> io::Result<Vec<String>> {
        fs::read_dir(folder)?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect()
    };
    let mut names: Vec<String> = list()
        .map_err(|source| LevelDbError::File {
            file: folder.display().to_string(),
            source,
        })?
        .into_iter()
        .filter(|name| {
            name.strip_suffix(".log")
                .and_then(|number| number.parse().ok())
                .is_some_and(|number| manifest.uses_log(number))
        })
        .collect();
    names.sort();
    Ok(names)
}

fn read(folder: &Path, name: &str) -> Result<Vec<u8>, LevelDbError> {
    let mut bytes = Vec::new();
    File::open(folder.join(name))
        .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|source| LevelDbError::File {
            file: name.to_owned(),
            source,
        })?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(Damage::FileSize.of(name));
    }
    Ok(bytes)
}
