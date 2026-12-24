#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod backup;
mod import;
mod level_data;
mod snapshot;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use redb::{Database, ReadableDatabase, TableDefinition};
use xo_protocol::BlockPalette;
use xo_world::{BlockUpgrades, Column, DiskError, SavedColumn, UnsavedColumn};

pub use backup::Backup;
pub use import::{ImportError, ImportReport, import};
pub use level_data::{LevelData, LevelDataError, MAX_LEVEL_DATA_BYTES};
pub use snapshot::{MAX_SNAPSHOT_BYTES, Snapshot};

const COLUMNS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("columns");
const PLAYERS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("players");
const OTHER_RECORDS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("other_records");
const LEVEL_DATA: &[u8] = b"level.dat";
const TIME: &[u8] = b"xo:time";
const SPAWN: &[u8] = b"xo:spawn";
const OWN_RECORDS: &[u8] = b"xo:";
pub const CACHE_BYTES: usize = 64 * 1024 * 1024;

type StoredRecord = (Vec<u8>, Vec<u8>);

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error(transparent)]
    File(#[from] std::io::Error),
    #[error(transparent)]
    Database(#[from] redb::Error),
    #[error(transparent)]
    Column(#[from] DiskError),
    #[error(transparent)]
    LevelData(#[from] LevelDataError),
    #[error("the world has more than {0} bytes of saved blocks and is too large to copy")]
    TooLarge(usize),
    #[error("the latest blocks of the world could not be saved")]
    NotSaved,
    #[error("the stored spawn is damaged")]
    Spawn,
    #[error("the stored time is damaged")]
    Time,
    #[error("the backup was interrupted")]
    Interrupted,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredPlayer {
    pub key: Vec<u8>,
    pub value: Vec<u8>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SaveReport {
    pub saved: Vec<SavedColumn>,
    pub refused: Vec<([i32; 2], DiskError)>,
}

type OpenDatabase = Box<dyn Fn() -> Result<Database, redb::Error> + Send>;

pub struct Storage {
    open: OpenDatabase,
    database: Option<Database>,
    air: u32,
    blocks: Arc<BlockPalette>,
    upgrades: Arc<BlockUpgrades>,
    shared: Weak<Snapshot>,
}

impl Storage {
    pub fn open(
        path: &Path,
        air: u32,
        blocks: Arc<BlockPalette>,
        upgrades: BlockUpgrades,
    ) -> Result<Self, StorageError> {
        Self::open_with_cache(path, CACHE_BYTES, air, blocks, upgrades)
    }

    pub fn open_with_cache(
        path: &Path,
        cache_bytes: usize,
        air: u32,
        blocks: Arc<BlockPalette>,
        upgrades: BlockUpgrades,
    ) -> Result<Self, StorageError> {
        if !path.try_exists()? {
            create(path)?;
        }
        let path = path.to_owned();
        let open = move || {
            Ok(Database::builder()
                .set_cache_size(cache_bytes)
                .open(&path)?)
        };
        Self::opened_by(open, air, blocks, upgrades)
    }

    pub fn opened_by(
        open: impl Fn() -> Result<Database, redb::Error> + Send + 'static,
        air: u32,
        blocks: Arc<BlockPalette>,
        upgrades: BlockUpgrades,
    ) -> Result<Self, StorageError> {
        let database = open()?;
        create_tables(&database)?;
        Ok(Self {
            open: Box::new(open),
            database: Some(database),
            air,
            blocks,
            upgrades: Arc::new(upgrades),
            shared: Weak::new(),
        })
    }

    pub fn snapshot(&mut self, max_bytes: usize) -> Result<Arc<Snapshot>, StorageError> {
        if let Some(shared) = self.shared.upgrade() {
            return Ok(shared);
        }
        let level = self.level()?;
        let records =
            self.attempt(|database| snapshot::all_records(&database.begin_read()?, max_bytes))?;
        let snapshot = Arc::new(Snapshot {
            records: records.ok_or(StorageError::TooLarge(max_bytes))?,
            level,
            air: self.air,
            blocks: Arc::clone(&self.blocks),
            upgrades: Arc::clone(&self.upgrades),
        });
        self.shared = Arc::downgrade(&snapshot);
        Ok(snapshot)
    }

    pub fn backup(&mut self) -> Result<Backup, StorageError> {
        let world = self.attempt(|database| Ok(database.begin_read()?))?;
        Ok(Backup { world })
    }

    pub fn load(&mut self, position: [i32; 2]) -> Result<Option<Column>, StorageError> {
        let records =
            self.attempt(|database| snapshot::records(&database.begin_read()?, position))?;
        let records = records
            .iter()
            .map(|(key, value)| (key.as_slice(), value.as_slice()));
        snapshot::column(position, self.air, &self.blocks, &self.upgrades, records)
    }

    pub fn level(&mut self) -> Result<Option<LevelData>, StorageError> {
        let bytes = self.read(OTHER_RECORDS, LEVEL_DATA)?;
        Ok(bytes.map(|bytes| LevelData::decode(&bytes)).transpose()?)
    }

    pub fn time(&mut self) -> Result<Option<i64>, StorageError> {
        let Some(bytes) = self.read(OTHER_RECORDS, TIME)? else {
            return Ok(None);
        };
        let bytes = bytes.try_into().map_err(|_| StorageError::Time)?;
        Ok(Some(i64::from_le_bytes(bytes)))
    }

    pub fn spawn(&mut self) -> Result<Option<[i32; 3]>, StorageError> {
        let Some(bytes) = self.read(OTHER_RECORDS, SPAWN)? else {
            return Ok(None);
        };
        match bytes.as_chunks() {
            ([x, y, z], []) => Ok(Some([*x, *y, *z].map(i32::from_le_bytes))),
            _ => Err(StorageError::Spawn),
        }
    }

    pub fn load_player(&mut self, key: &[u8]) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(self.read(PLAYERS, key)?)
    }

    pub fn save(
        &mut self,
        columns: &[UnsavedColumn],
        players: &[StoredPlayer],
        time: i64,
        spawn: Option<[i32; 3]>,
    ) -> Result<SaveReport, StorageError> {
        let mut report = SaveReport::default();
        let mut records = Vec::new();
        for unsaved in columns {
            match unsaved.column.to_disk(unsaved.position, &self.blocks) {
                Ok(column) => {
                    records.extend(column);
                    report.saved.push(unsaved.saved());
                }
                Err(err) => report.refused.push((unsaved.position, err)),
            }
        }
        if !records.is_empty() {
            self.shared = Weak::new();
        }
        self.attempt(|database| {
            let mut transaction = database.begin_write()?;
            transaction.set_quick_repair(true);
            {
                let mut table = transaction.open_table(COLUMNS)?;
                for record in &records {
                    match &record.value {
                        Some(value) => table.insert(record.key.as_slice(), value.as_ref()),
                        None => table.remove(record.key.as_slice()),
                    }?;
                }
                let mut table = transaction.open_table(PLAYERS)?;
                for player in players {
                    table.insert(player.key.as_slice(), player.value.as_slice())?;
                }
                let mut table = transaction.open_table(OTHER_RECORDS)?;
                table.insert(TIME, time.to_le_bytes().as_slice())?;
                if let Some(spawn) = spawn {
                    let bytes = spawn.map(i32::to_le_bytes);
                    table.insert(SPAWN, bytes.as_flattened())?;
                }
            }
            Ok(transaction.commit()?)
        })?;
        Ok(report)
    }

    fn read(
        &mut self,
        table: TableDefinition<&[u8], &[u8]>,
        key: &[u8],
    ) -> Result<Option<Vec<u8>>, redb::Error> {
        self.attempt(|database| snapshot::read(&database.begin_read()?, table, key))
    }

    fn attempt<T>(
        &mut self,
        operation: impl Fn(&Database) -> Result<T, redb::Error>,
    ) -> Result<T, redb::Error> {
        self.attempt_once(&operation).or_else(|err| {
            if self.database.is_some() {
                return Err(err);
            }
            self.attempt_once(&operation)
        })
    }

    fn attempt_once<T>(
        &mut self,
        operation: impl Fn(&Database) -> Result<T, redb::Error>,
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

fn create(path: &Path) -> Result<(), StorageError> {
    let (database, unfinished) = create_unfinished(path)?;
    drop(database);
    Ok(put_in_place(&unfinished, path)?)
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

fn create_unfinished(path: &Path) -> Result<(Database, PathBuf), redb::Error> {
    let mut unfinished = path.as_os_str().to_owned();
    unfinished.push(".new");
    let unfinished = PathBuf::from(unfinished);
    fs::File::create(&unfinished).map_err(redb::Error::Io)?;
    let database = Database::builder()
        .set_cache_size(CACHE_BYTES)
        .create(&unfinished)?;
    create_tables(&database)?;
    Ok((database, unfinished))
}

fn create_tables(database: &Database) -> Result<(), redb::Error> {
    let mut transaction = database.begin_write()?;
    transaction.set_quick_repair(true);
    for table in [COLUMNS, PLAYERS, OTHER_RECORDS] {
        transaction.open_table(table)?;
    }
    Ok(transaction.commit()?)
}
