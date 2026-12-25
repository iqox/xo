use std::path::{Path, PathBuf};
use std::{fs, io};

use redb::{Database, TableDefinition};

use crate::StorageError;

pub(crate) type Tables = &'static [TableDefinition<'static, &'static [u8], &'static [u8]>];

pub(crate) struct DatabaseFile {
    open: Box<dyn Fn() -> Result<Database, redb::Error> + Send>,
    database: Option<Database>,
}

impl DatabaseFile {
    pub(crate) fn open(
        path: &Path,
        cache_bytes: usize,
        tables: Tables,
    ) -> Result<Self, StorageError> {
        if !path.try_exists()? {
            let (database, unfinished) = create_unfinished(path, cache_bytes, tables)?;
            drop(database);
            put_in_place(&unfinished, path)?;
        }
        let path = path.to_owned();
        let open = move || {
            Ok(Database::builder()
                .set_cache_size(cache_bytes)
                .open(&path)?)
        };
        Self::opened_by(open, tables)
    }

    pub(crate) fn opened_by(
        open: impl Fn() -> Result<Database, redb::Error> + Send + 'static,
        tables: Tables,
    ) -> Result<Self, StorageError> {
        let database = open()?;
        create_tables(&database, tables)?;
        Ok(Self {
            open: Box::new(open),
            database: Some(database),
        })
    }

    pub(crate) fn attempt<T>(
        &mut self,
        mut operation: impl FnMut(&Database) -> Result<T, redb::Error>,
    ) -> Result<T, redb::Error> {
        self.attempt_once(&mut operation).or_else(|err| {
            if self.database.is_some() {
                return Err(err);
            }
            self.attempt_once(&mut operation)
        })
    }

    fn attempt_once<T>(
        &mut self,
        operation: &mut impl FnMut(&Database) -> Result<T, redb::Error>,
    ) -> Result<T, redb::Error> {
        let database = match self.database.take() {
            Some(database) => database,
            None => (self.open)()?,
        };
        let result = operation(&database);
        let is_unusable = matches!(result, Err(redb::Error::Io(_) | redb::Error::PreviousIo));
        if !is_unusable {
            self.database = Some(database);
        }
        result
    }
}

pub fn put_in_place(unfinished: &Path, path: &Path) -> Result<(), io::Error> {
    fs::rename(unfinished, path)?;
    sync_folder_of(path)
}

#[cfg(unix)]
fn sync_folder_of(path: &Path) -> Result<(), io::Error> {
    let folder = path.parent().filter(|folder| *folder != Path::new(""));
    fs::File::open(folder.unwrap_or(Path::new(".")))?.sync_all()
}

#[cfg(not(unix))]
fn sync_folder_of(_: &Path) -> Result<(), io::Error> {
    Ok(())
}

pub(crate) fn create_unfinished(
    path: &Path,
    cache_bytes: usize,
    tables: Tables,
) -> Result<(Database, PathBuf), redb::Error> {
    let mut unfinished = path.as_os_str().to_owned();
    unfinished.push(".new");
    let unfinished = PathBuf::from(unfinished);
    fs::File::create(&unfinished).map_err(redb::Error::Io)?;
    let database = Database::builder()
        .set_cache_size(cache_bytes)
        .create(&unfinished)?;
    create_tables(&database, tables)?;
    Ok((database, unfinished))
}

fn create_tables(database: &Database, tables: Tables) -> Result<(), redb::Error> {
    let mut transaction = database.begin_write()?;
    transaction.set_quick_repair(true);
    for table in tables {
        transaction.open_table(*table)?;
    }
    Ok(transaction.commit()?)
}
