use std::path::Path;

use redb::{Database, ReadableDatabase, ReadableTable, Table, TableDefinition};
use xo_config::WorldName;
use xo_player::{
    AccountKey, ChangeAnswer, DataError, DataValue, Edit, Ledger, LedgerError, NumberedChange,
    Owner, ReadAnswer, Standing, StoredValue,
};

use crate::database_file::{DatabaseFile, Tables};
use crate::{Backup, StorageError};

const DATA: TableDefinition<&[u8], &[u8]> = TableDefinition::new("data");
const RANKS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("ranks");
const STATE: TableDefinition<&[u8], &[u8]> = TableDefinition::new("state");
const TABLES: Tables = &[DATA, RANKS, STATE];
const CACHE_BYTES: usize = 16 * 1024 * 1024;
const LAST_CHANGE: &[u8] = b"last";
const FORMAT: u8 = 1;
const NUMBER: u8 = 1;
const WORDS: u8 = 2;
const RECORD: u8 = 3;
const SERVER: u8 = 0;
const WORLD: u8 = 1;
const XUID: u8 = 2;
const UUID: u8 = 3;
const SIGN: u64 = 1 << 63;

type Bytes = &'static [u8];

pub struct DataFile {
    file: DatabaseFile,
}

enum Unapplied {
    Refused(DataError),
    Failed(redb::Error),
}

impl From<DataError> for Unapplied {
    fn from(err: DataError) -> Self {
        Self::Refused(err)
    }
}

impl From<redb::StorageError> for Unapplied {
    fn from(err: redb::StorageError) -> Self {
        Self::Failed(err.into())
    }
}

impl DataFile {
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        let file = DatabaseFile::open(path, CACHE_BYTES, TABLES)?;
        Ok(Self { file })
    }

    pub fn opened_by(
        open: impl Fn() -> Result<Database, redb::Error> + Send + 'static,
    ) -> Result<Self, StorageError> {
        let file = DatabaseFile::opened_by(open, TABLES)?;
        Ok(Self { file })
    }

    pub fn backup(&mut self) -> Result<Backup, StorageError> {
        let world = self.file.attempt(|database| Ok(database.begin_read()?))?;
        Ok(Backup {
            world,
            tables: TABLES,
        })
    }
}

impl Ledger for DataFile {
    fn read(&mut self, wanted: &[(Owner, &'static str)]) -> Result<Vec<ReadAnswer>, LedgerError> {
        let answers = self.file.attempt(|database| {
            let data = database.begin_read()?.open_table(DATA)?;
            let read = |(owner, key): &(Owner, &str)| {
                let stored = data.get(place(owner, key).as_slice())?;
                Ok(stored.map(|bytes| read_value(bytes.value())).transpose())
            };
            wanted.iter().map(read).collect::<Result<_, redb::Error>>()
        })?;
        Ok(answers)
    }

    fn change(&mut self, changes: &[NumberedChange]) -> Result<Vec<ChangeAnswer>, LedgerError> {
        let Some(last) = changes.last() else {
            return Ok(Vec::new());
        };
        let mut unconfirmed = None;
        let answers = self.file.attempt(|database| {
            let mut transaction = database.begin_write()?;
            transaction.set_quick_repair(true);
            let mut answers = Vec::with_capacity(changes.len());
            {
                let mut state = transaction.open_table(STATE)?;
                let (mut revision, saved) = last_change(&state)?;
                if saved == last.id
                    && let Some(answers) = unconfirmed.take()
                {
                    return Ok(answers);
                }
                let mut data = transaction.open_table(DATA)?;
                let mut ranks = transaction.open_table(RANKS)?;
                for change in changes {
                    revision += 1;
                    match apply(change, revision, &mut data, &mut ranks) {
                        Ok(totals) => answers.push(Ok(totals)),
                        Err(Unapplied::Refused(err)) => answers.push(Err(err)),
                        Err(Unapplied::Failed(err)) => return Err(err),
                    }
                }
                let saved = [&revision.to_le_bytes(), last.id.as_slice()].concat();
                state.insert(LAST_CHANGE, saved.as_slice())?;
            }
            unconfirmed = Some(answers.clone());
            transaction.commit()?;
            Ok(answers)
        })?;
        Ok(answers)
    }

    fn top(&mut self, key: &'static str, count: u8) -> Result<Vec<Standing>, LedgerError> {
        let standings = self.file.attempt(|database| {
            let ranks = database.begin_read()?.open_table(RANKS)?;
            let (first, end) = (
                [key.as_bytes(), &[0]].concat(),
                [key.as_bytes(), &[1]].concat(),
            );
            let mut standings = Vec::new();
            for entry in ranks.range(first.as_slice()..end.as_slice())? {
                if standings.len() == usize::from(count) {
                    break;
                }
                let (place, name) = entry?;
                let place = place.value().get(first.len()..).and_then(read_rank);
                standings.extend(place.map(|(value, owner)| Standing {
                    owner,
                    name: String::from_utf8_lossy(name.value()).into_owned(),
                    value,
                }));
            }
            Ok(standings)
        })?;
        Ok(standings)
    }
}

fn last_change(state: &Table<'_, Bytes, Bytes>) -> Result<(u64, [u8; 16]), redb::Error> {
    let Some(saved) = state.get(LAST_CHANGE)? else {
        return Ok((0, [0; 16]));
    };
    let parts = saved.value().split_first_chunk();
    let parts = parts.and_then(|(revision, id)| Some((*revision, id.try_into().ok()?)));
    let (revision, id) =
        parts.ok_or_else(|| redb::Error::Corrupted("the last change is damaged".to_owned()))?;
    Ok((u64::from_le_bytes(revision), id))
}

fn apply(
    numbered: &NumberedChange,
    revision: u64,
    data: &mut Table<'_, Bytes, Bytes>,
    ranks: &mut Table<'_, Bytes, Bytes>,
) -> Result<Vec<i64>, Unapplied> {
    let applied = numbered.change.apply(revision, |owner, key| {
        let stored = data.get(place(owner, key).as_slice())?;
        let stored = stored.map(|bytes| read_value(bytes.value())).transpose();
        stored.map_err(Unapplied::Refused)
    })?;
    for edit in &applied.edits {
        let place = place(&edit.owner, edit.key);
        match &edit.after {
            Some(stored) => data.insert(place.as_slice(), write_value(stored).as_slice())?,
            None => data.remove(place.as_slice())?,
        };
        rank(edit, ranks)?;
    }
    Ok(applied.totals)
}

fn rank(edit: &Edit, ranks: &mut Table<'_, Bytes, Bytes>) -> Result<(), redb::StorageError> {
    let place = |stored: &Option<StoredValue>| match stored {
        Some(StoredValue {
            value: DataValue::Number(number),
            ..
        }) => Some(write_rank(edit.key, *number, &edit.owner)),
        _ => None,
    };
    let known = match place(&edit.before) {
        Some(before) => {
            let known = ranks.remove(before.as_slice())?;
            known.map(|name| name.value().to_vec())
        }
        None => None,
    };
    if let Some(after) = place(&edit.after)
        && (edit.is_ranked || known.is_some())
    {
        let name = edit.player_name.clone().map(String::into_bytes);
        let name = name.or(known).unwrap_or_default();
        ranks.insert(after.as_slice(), name.as_slice())?;
    }
    Ok(())
}

fn write_owner(owner: &Owner, out: &mut Vec<u8>) {
    let (tag, name) = match owner {
        Owner::Server => (SERVER, [].as_slice()),
        Owner::World(world) => (WORLD, world.as_str().as_bytes()),
        Owner::Player(AccountKey::Xuid(xuid)) => (XUID, xuid.as_bytes()),
        Owner::Player(AccountKey::Uuid(uuid)) => (UUID, uuid.as_slice()),
    };
    out.push(tag);
    out.push(u8::try_from(name.len()).unwrap_or(u8::MAX));
    out.extend_from_slice(name);
}

fn read_owner(bytes: &[u8]) -> Option<Owner> {
    let [tag, length, name @ ..] = bytes else {
        return None;
    };
    if name.len() != usize::from(*length) {
        return None;
    }
    let text = || std::str::from_utf8(name).ok();
    match *tag {
        SERVER => Some(Owner::Server),
        WORLD => Some(Owner::World(WorldName::parse(text()?).ok()?)),
        XUID => Some(Owner::Player(AccountKey::Xuid(text()?.to_owned()))),
        UUID => Some(Owner::Player(AccountKey::Uuid(name.try_into().ok()?))),
        _ => None,
    }
}

fn place(owner: &Owner, key: &str) -> Vec<u8> {
    let mut place = Vec::new();
    write_owner(owner, &mut place);
    place.extend_from_slice(key.as_bytes());
    place
}

fn write_value(stored: &StoredValue) -> Vec<u8> {
    let number;
    let (kind, content) = match &stored.value {
        DataValue::Number(value) => {
            number = value.to_le_bytes();
            (NUMBER, number.as_slice())
        }
        DataValue::Words(words) => (WORDS, words.as_bytes()),
        DataValue::Record(json) => (RECORD, json.as_bytes()),
    };
    [
        [FORMAT, kind].as_slice(),
        &stored.revision.to_le_bytes(),
        content,
    ]
    .concat()
}

fn read_value(bytes: &[u8]) -> Result<StoredValue, DataError> {
    let read = || {
        let ([FORMAT, kind], rest) = bytes.split_first_chunk()? else {
            return None;
        };
        let (revision, content) = rest.split_first_chunk()?;
        let text = || String::from_utf8(content.to_vec()).ok();
        let value = match *kind {
            NUMBER => DataValue::Number(i64::from_le_bytes(content.try_into().ok()?)),
            WORDS => DataValue::Words(text()?),
            RECORD => DataValue::Record(text()?),
            _ => return None,
        };
        Some(StoredValue {
            value,
            revision: u64::from_le_bytes(*revision),
        })
    };
    read().ok_or(DataError::WrongType)
}

fn write_rank(key: &str, value: i64, owner: &Owner) -> Vec<u8> {
    let descending = !(value.cast_unsigned() ^ SIGN);
    let mut place = [key.as_bytes(), &[0], &descending.to_be_bytes()].concat();
    write_owner(owner, &mut place);
    place
}

fn read_rank(bytes: &[u8]) -> Option<(i64, Owner)> {
    let (descending, owner) = bytes.split_first_chunk()?;
    let value = !u64::from_be_bytes(*descending) ^ SIGN;
    Some((value.cast_signed(), read_owner(owner)?))
}
