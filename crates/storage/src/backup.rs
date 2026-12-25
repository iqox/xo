use std::fs::OpenOptions;
use std::path::Path;

use redb::backends::FileBackend;
use redb::{
    Database, ReadOnlyDatabase, ReadTransaction, ReadableDatabase, ReadableTable, TableDefinition,
    WriteTransaction,
};

use crate::database_file::Tables;
use crate::{StorageError, TABLES};

const COPY_CACHE_BYTES: usize = 16 * 1024 * 1024;

pub struct Backup {
    pub(crate) world: ReadTransaction,
    pub(crate) tables: Tables,
}

impl Backup {
    pub fn of_closed(path: &Path) -> Result<Self, StorageError> {
        let mut builder = Database::builder();
        let database: ReadOnlyDatabase = builder
            .set_cache_size(COPY_CACHE_BYTES)
            .open_read_only(path)
            .map_err(redb::Error::from)?;
        let world = database.begin_read().map_err(redb::Error::from)?;
        Ok(Self {
            world,
            tables: TABLES,
        })
    }

    pub fn write(&self, path: &Path, should_stop: impl Fn() -> bool) -> Result<(), StorageError> {
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.read(true).write(true).create_new(true).open(path)?;
        let mut database = Database::builder()
            .set_cache_size(COPY_CACHE_BYTES)
            .create_with_backend(FileBackend::new(file).map_err(redb::Error::from)?)
            .map_err(redb::Error::from)?;
        let mut transaction = database.begin_write().map_err(redb::Error::from)?;
        transaction.set_quick_repair(true);
        for table in self.tables {
            if !self.copy(*table, &transaction, &should_stop)? {
                return Err(StorageError::Interrupted);
            }
        }
        transaction.commit().map_err(redb::Error::from)?;
        database.compact().map_err(redb::Error::from)?;
        Ok(database.close().map_err(redb::Error::from)?)
    }

    fn copy(
        &self,
        table: TableDefinition<&[u8], &[u8]>,
        transaction: &WriteTransaction,
        should_stop: impl Fn() -> bool,
    ) -> Result<bool, redb::Error> {
        let source = self.world.open_table(table)?;
        let mut copy = transaction.open_table(table)?;
        for entry in source.iter()? {
            if should_stop() {
                return Ok(false);
            }
            let (key, value) = entry?;
            copy.insert(key.value(), value.value())?;
        }
        Ok(true)
    }
}
