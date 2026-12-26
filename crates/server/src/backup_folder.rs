use std::collections::BTreeSet;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};
use std::{fs, thread};

use xo_storage::put_in_place;

use crate::stamp;

const CONTENTS: &str = "xo-backup.txt";
const UNFINISHED: &str = ".unfinished";
const HEADER: &str = "\
# A backup made by xo. To restore it, stop the server and copy the files
# of this list over the ones of the server.
";
const MAX_CONTENTS_BYTES: u64 = 1024 * 1024;
const FINISH_ATTEMPTS: u32 = 10;
const FINISH_DELAY: Duration = Duration::from_millis(300);

pub struct BackupFolder {
    path: PathBuf,
}

pub struct NewBackup {
    name: String,
    unfinished: PathBuf,
    finished: PathBuf,
    files: Vec<PathBuf>,
}

impl BackupFolder {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn begin(&self, now: SystemTime, files: &[PathBuf]) -> Result<NewBackup, io::Error> {
        let mut contents = HEADER.to_owned();
        for file in files {
            let line = line_of(file).ok_or_else(|| {
                let reason = format!("{} cannot be the name of a copy", file.display());
                io::Error::other(reason)
            })?;
            contents.push_str(&line);
            contents.push('\n');
        }
        let name = stamp::moment(now);
        let finished = self.path.join(&name);
        if finished.try_exists()? {
            return Err(io::Error::other("there is already a backup of this moment"));
        }
        fs::create_dir_all(&self.path)?;
        let unfinished = self.path.join(format!("{name}{UNFINISHED}"));
        fs::create_dir(&unfinished)?;
        let backup = NewBackup {
            name,
            unfinished,
            finished,
            files: files.to_vec(),
        };
        if let Err(err) = fs::write(backup.unfinished.join(CONTENTS), contents) {
            backup.abandon();
            return Err(err);
        }
        Ok(backup)
    }

    pub fn newest(&self) -> Result<Option<SystemTime>, io::Error> {
        let names = self.names()?.into_iter().rev();
        let mut finished = names.filter(|name| self.contents_of(name).is_some());
        Ok(finished.find_map(|name| stamp::read_moment(&name)))
    }

    pub fn prune(&self, keep: usize) -> Result<usize, io::Error> {
        let mut newer = BTreeSet::new();
        let mut kept = 0;
        let mut removed = 0;
        for name in self.names()?.into_iter().rev() {
            let folder = self.path.join(&name);
            if name.ends_with(UNFINISHED) {
                remove(&folder, &self.contents_of(&name).unwrap_or_default())?;
                continue;
            }
            let Some(files) = self.contents_of(&name) else {
                continue;
            };
            let has_file = |file: &&PathBuf| folder.join(file).is_file();
            let is_data = |file: &&PathBuf| file.extension().is_none_or(|end| end != "toml");
            let copies = files.iter().filter(is_data).filter(has_file).cloned();
            let copies: BTreeSet<PathBuf> = copies.collect();
            if kept < keep || !copies.is_subset(&newer) {
                kept += 1;
                newer.extend(copies);
            } else {
                remove(&folder, &files)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    fn names(&self) -> Result<Vec<String>, io::Error> {
        let entries = match fs::read_dir(&self.path) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let moment = name.strip_suffix(UNFINISHED).unwrap_or(&name);
            if entry.file_type()?.is_dir() && stamp::read_moment(moment).is_some() {
                names.push(name);
            }
        }
        names.sort_unstable();
        Ok(names)
    }

    fn contents_of(&self, name: &str) -> Option<Vec<PathBuf>> {
        let path = self.path.join(name).join(CONTENTS);
        let contents = crate::read_settings(&path, MAX_CONTENTS_BYTES).ok()?;
        let files = contents.strip_prefix(HEADER)?.lines().map(PathBuf::from);
        files.map(|file| is_inside(&file).then_some(file)).collect()
    }
}

impl NewBackup {
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn place_for(&self, file: &Path) -> Result<PathBuf, io::Error> {
        let place = self.unfinished.join(file);
        if let Some(folder) = place.parent() {
            fs::create_dir_all(folder)?;
        }
        Ok(place)
    }

    pub fn finish(self) -> Result<String, io::Error> {
        let mut attempts = 1;
        while let Err(err) = put_in_place(&self.unfinished, &self.finished) {
            if attempts == FINISH_ATTEMPTS {
                self.abandon();
                return Err(err);
            }
            attempts += 1;
            thread::sleep(FINISH_DELAY);
        }
        Ok(self.name)
    }

    pub fn abandon(&self) {
        if let Err(err) = remove(&self.unfinished, &self.files) {
            tracing::warn!(%err, "an unfinished backup was not removed");
        }
    }
}

#[must_use]
pub fn is_inside(file: &Path) -> bool {
    let mut parts = file.components();
    file != Path::new("") && parts.all(|part| matches!(part, Component::Normal(_)))
}

pub fn can_be_listed(file: &Path) -> bool {
    line_of(file).is_some()
}

fn line_of(file: &Path) -> Option<String> {
    let parts: Option<Vec<&str>> = file.iter().map(|part| part.to_str()).collect();
    let line = parts?.join("/");
    let is_plain = is_inside(file) && !line.chars().any(char::is_control);
    (is_plain && line != CONTENTS).then_some(line)
}

fn remove(folder: &Path, files: &[PathBuf]) -> Result<(), io::Error> {
    let mut folders = BTreeSet::new();
    for file in files {
        remove_file(&folder.join(file))?;
        let parents = file.ancestors().skip(1);
        folders.extend(parents.filter(|parent| *parent != Path::new("")));
    }
    remove_file(&folder.join(CONTENTS))?;
    for inner in folders.into_iter().rev() {
        remove_empty(&folder.join(inner))?;
    }
    remove_empty(folder)
}

fn remove_file(path: &Path) -> Result<(), io::Error> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

fn remove_empty(folder: &Path) -> Result<(), io::Error> {
    let is_expected = |kind| {
        matches!(
            kind,
            io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
        )
    };
    match fs::remove_dir(folder) {
        Err(err) if !is_expected(err.kind()) => Err(err),
        _ => Ok(()),
    }
}
