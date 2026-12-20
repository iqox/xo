#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod import;
mod level_data;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use redb::{Database, ReadableDatabase, TableDefinition};
use xo_protocol::BlockPalette;
use xo_world::{BlockUpgrades, Column, DiskError, SavedColumn, UnsavedColumn, column_prefix};

pub use import::{ImportError, ImportReport, import};
pub use level_data::{LevelData, LevelDataError, MAX_LEVEL_DATA_BYTES};

const COLUMNS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("columns");
const PLAYERS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("players");
const OTHER_RECORDS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("other_records");
const LEVEL_DATA: &[u8] = b"level.dat";
pub const CACHE_BYTES: usize = 64 * 1024 * 1024;

const LONGEST_SUFFIX: [u8; 2] = [u8::MAX; 2];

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

#[derive(Debug)]
pub struct Storage {
    database: Database,
    air: u32,
    blocks: Arc<BlockPalette>,
    upgrades: BlockUpgrades,
}

impl Storage {
    pub fn open(
        path: &Path,
        air: u32,
        blocks: Arc<BlockPalette>,
        upgrades: BlockUpgrades,
    ) -> Result<Self, StorageError> {
        if !path.try_exists()? {
            create(path)?;
        }
        let database = Database::builder()
            .set_cache_size(CACHE_BYTES)
            .open(path)
            .map_err(redb::Error::from)?;
        create_tables(&database)?;
        Ok(Self {
            database,
            air,
            blocks,
            upgrades,
        })
    }

    pub fn load(&self, position: [i32; 2]) -> Result<Option<Column>, StorageError> {
        let records = self.records(position)?;
        let records = records
            .iter()
            .map(|(key, value)| (key.as_slice(), value.as_slice()));
        Ok(Column::from_disk(
            position,
            self.air,
            &self.blocks,
            &self.upgrades,
            records,
        )?)
    }

    pub fn level(&self) -> Result<Option<LevelData>, StorageError> {
        let read = || -> Result<Option<Vec<u8>>, redb::Error> {
            let table = self.database.begin_read()?.open_table(OTHER_RECORDS)?;
            Ok(table.get(LEVEL_DATA)?.map(|value| value.value().to_vec()))
        };
        Ok(read()?.map(|bytes| LevelData::decode(&bytes)).transpose()?)
    }

    pub fn load_player(&self, key: &[u8]) -> Result<Option<Vec<u8>>, StorageError> {
        let read = || -> Result<Option<Vec<u8>>, redb::Error> {
            let table = self.database.begin_read()?.open_table(PLAYERS)?;
            Ok(table.get(key)?.map(|value| value.value().to_vec()))
        };
        Ok(read()?)
    }

    pub fn save(
        &self,
        columns: &[UnsavedColumn],
        players: &[StoredPlayer],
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
        let mut transaction = self.database.begin_write().map_err(redb::Error::from)?;
        transaction.set_quick_repair(true);
        {
            let mut table = transaction.open_table(COLUMNS).map_err(redb::Error::from)?;
            for record in &records {
                match &record.value {
                    Some(value) => table.insert(record.key.as_slice(), value.as_ref()),
                    None => table.remove(record.key.as_slice()),
                }
                .map_err(redb::Error::from)?;
            }
            let mut table = transaction.open_table(PLAYERS).map_err(redb::Error::from)?;
            for player in players {
                table
                    .insert(player.key.as_slice(), player.value.as_slice())
                    .map_err(redb::Error::from)?;
            }
        }
        transaction.commit().map_err(redb::Error::from)?;
        Ok(report)
    }

    fn records(&self, position: [i32; 2]) -> Result<Vec<StoredRecord>, redb::Error> {
        let first = column_prefix(position);
        let last = [first.as_slice(), &LONGEST_SUFFIX].concat();
        let table = self.database.begin_read()?.open_table(COLUMNS)?;
        table
            .range(first.as_slice()..=last.as_slice())?
            .map(|entry| {
                let (key, value) = entry?;
                Ok((key.value().to_vec(), value.value().to_vec()))
            })
            .collect()
    }
}

fn create(path: &Path) -> Result<(), StorageError> {
    let (database, unfinished) = create_unfinished(path)?;
    drop(database);
    Ok(fs::rename(&unfinished, path)?)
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
