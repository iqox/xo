use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::error::Error;
use std::marker::PhantomData;
use std::mem::discriminant;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use thiserror::Error;
use xo_config::WorldName;

use crate::record::AccountKey;

pub const MAX_WORDS_BYTES: usize = 4 * 1024;
pub const MAX_RECORD_BYTES: usize = 64 * 1024;
pub const MAX_CHANGE_STEPS: usize = 64;
pub const MAX_KEY_BYTES: usize = 128;
const MAX_OWNER_BYTES: usize = 255;

pub type LedgerError = Box<dyn Error + Send + Sync>;

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum DataError {
    #[error("there is not enough to take")]
    NotEnough,
    #[error("the value changed before it could be replaced")]
    Changed,
    #[error("the value has another type")]
    WrongType,
    #[error("the request is not valid")]
    Invalid,
    #[error("too many requests are waiting")]
    Busy,
    #[error("the data could not be read or saved")]
    NotSaved,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Owner {
    Player(AccountKey),
    World(WorldName),
    Server,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataValue {
    Number(i64),
    Words(String),
    Record(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredValue {
    pub value: DataValue,
    pub revision: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Found<T> {
    pub value: Option<T>,
    pub revision: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Standing {
    pub owner: Owner,
    pub name: String,
    pub value: i64,
}

pub trait Key {
    type Value;

    fn name(&self) -> &str;
    fn is_ranked(&self) -> bool {
        false
    }
    fn encode(value: Self::Value) -> Result<DataValue, DataError>;
    fn decode(value: DataValue) -> Result<Self::Value, DataError>;
}

#[derive(Clone, Debug)]
pub struct Number {
    name: Cow<'static, str>,
    is_ranked: bool,
}

impl Number {
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self {
            name: Cow::Borrowed(name),
            is_ranked: false,
        }
    }

    #[must_use]
    pub const fn ranked(name: &'static str) -> Self {
        Self {
            name: Cow::Borrowed(name),
            is_ranked: true,
        }
    }

    #[must_use]
    pub fn owned(name: impl Into<String>) -> Self {
        Self {
            name: Cow::Owned(name.into()),
            is_ranked: false,
        }
    }

    #[must_use]
    pub fn ranked_owned(name: impl Into<String>) -> Self {
        Self {
            name: Cow::Owned(name.into()),
            is_ranked: true,
        }
    }
}

impl Key for Number {
    type Value = i64;

    fn name(&self) -> &str {
        &self.name
    }

    fn is_ranked(&self) -> bool {
        self.is_ranked
    }

    fn encode(value: i64) -> Result<DataValue, DataError> {
        Ok(DataValue::Number(value))
    }

    fn decode(value: DataValue) -> Result<i64, DataError> {
        match value {
            DataValue::Number(number) => Ok(number),
            _ => Err(DataError::WrongType),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Words(Cow<'static, str>);

impl Words {
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self(Cow::Borrowed(name))
    }

    #[must_use]
    pub fn owned(name: impl Into<String>) -> Self {
        Self(Cow::Owned(name.into()))
    }
}

impl Key for Words {
    type Value = String;

    fn name(&self) -> &str {
        &self.0
    }

    fn encode(value: String) -> Result<DataValue, DataError> {
        if value.len() > MAX_WORDS_BYTES {
            return Err(DataError::Invalid);
        }
        Ok(DataValue::Words(value))
    }

    fn decode(value: DataValue) -> Result<String, DataError> {
        match value {
            DataValue::Words(words) => Ok(words),
            _ => Err(DataError::WrongType),
        }
    }
}

#[derive(Debug)]
pub struct Record<T = Value> {
    name: Cow<'static, str>,
    content: PhantomData<fn() -> T>,
}

impl<T> Record<T> {
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self {
            name: Cow::Borrowed(name),
            content: PhantomData,
        }
    }

    #[must_use]
    pub fn owned(name: impl Into<String>) -> Self {
        Self {
            name: Cow::Owned(name.into()),
            content: PhantomData,
        }
    }
}

impl<T: Serialize + DeserializeOwned> Key for Record<T> {
    type Value = T;

    fn name(&self) -> &str {
        &self.name
    }

    fn encode(value: T) -> Result<DataValue, DataError> {
        match serde_json::to_string(&value) {
            Ok(json) if json.len() <= MAX_RECORD_BYTES => Ok(DataValue::Record(json)),
            _ => Err(DataError::Invalid),
        }
    }

    fn decode(value: DataValue) -> Result<T, DataError> {
        match value {
            DataValue::Record(json) => {
                serde_json::from_str(&json).map_err(|_| DataError::WrongType)
            }
            _ => Err(DataError::WrongType),
        }
    }
}

fn check_place(owner: &Owner, key: &str) -> Result<(), DataError> {
    let is_owner_valid = match owner {
        Owner::Player(AccountKey::Xuid(xuid)) => (1..=MAX_OWNER_BYTES).contains(&xuid.len()),
        Owner::Player(AccountKey::Uuid(_)) | Owner::Server => true,
        Owner::World(world) => !world.is_copy() && world.as_str().len() <= MAX_OWNER_BYTES,
    };
    if is_owner_valid && is_valid_key(key) {
        Ok(())
    } else {
        Err(DataError::Invalid)
    }
}

fn is_valid_key(name: &str) -> bool {
    let parts = name.split_once(':');
    name.len() <= MAX_KEY_BYTES
        && name.bytes().all(|byte| byte.is_ascii_graphic())
        && parts.is_some_and(|(module, rest)| !module.is_empty() && !rest.is_empty())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Add(i64),
    Take(u32),
    Set(DataValue),
    Replace(u64, DataValue),
    Remove,
}

impl Action {
    fn run(
        &self,
        current: Option<&StoredValue>,
        totals: &mut Vec<i64>,
    ) -> Result<Option<DataValue>, DataError> {
        let number = || match current.map(|stored| &stored.value) {
            None => Ok(0),
            Some(DataValue::Number(number)) => Ok(*number),
            Some(_) => Err(DataError::WrongType),
        };
        let total = match self {
            Self::Add(amount) => number()?.checked_add(*amount).ok_or(DataError::Invalid)?,
            Self::Take(amount) => number()?
                .checked_sub(i64::from(*amount))
                .filter(|left| *left >= 0)
                .ok_or(DataError::NotEnough)?,
            Self::Replace(revision, _) if current.map_or(0, |old| old.revision) != *revision => {
                return Err(DataError::Changed);
            }
            Self::Set(value) | Self::Replace(_, value) => {
                if current.is_some_and(|old| discriminant(&old.value) != discriminant(value)) {
                    return Err(DataError::WrongType);
                }
                return Ok(Some(value.clone()));
            }
            Self::Remove => return Ok(None),
        };
        totals.push(total);
        Ok(Some(DataValue::Number(total)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub owner: Owner,
    pub key: String,
    pub is_ranked: bool,
    pub player_name: Option<String>,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    steps: Result<Vec<Step>, DataError>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub owner: Owner,
    pub key: String,
    pub is_ranked: bool,
    pub player_name: Option<String>,
    pub before: Option<StoredValue>,
    pub after: Option<StoredValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Applied {
    pub totals: Vec<i64>,
    pub edits: Vec<Edit>,
}

impl Default for Change {
    fn default() -> Self {
        Self {
            steps: Ok(Vec::new()),
        }
    }
}

impl Change {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn add(self, owner: &Owner, key: &Number, amount: i64) -> Self {
        self.step(owner, key, Ok(Action::Add(amount)))
    }

    #[must_use]
    pub fn take(self, owner: &Owner, key: &Number, amount: u32) -> Self {
        self.step(owner, key, Ok(Action::Take(amount)))
    }

    #[must_use]
    pub fn set<K: Key>(self, owner: &Owner, key: &K, value: K::Value) -> Self {
        self.step(owner, key, K::encode(value).map(Action::Set))
    }

    #[must_use]
    pub fn replace<K: Key>(self, owner: &Owner, key: &K, revision: u64, value: K::Value) -> Self {
        let action = K::encode(value).map(|value| Action::Replace(revision, value));
        self.step(owner, key, action)
    }

    #[must_use]
    pub fn remove<K: Key>(self, owner: &Owner, key: &K) -> Self {
        self.step(owner, key, Ok(Action::Remove))
    }

    fn step<K: Key>(mut self, owner: &Owner, key: &K, action: Result<Action, DataError>) -> Self {
        let Ok(steps) = &mut self.steps else {
            return self;
        };
        match check_place(owner, key.name()).and(action) {
            Ok(action) if steps.len() < MAX_CHANGE_STEPS => steps.push(Step {
                owner: owner.clone(),
                key: key.name().to_owned(),
                is_ranked: key.is_ranked(),
                player_name: None,
                action,
            }),
            _ => self.steps = Err(DataError::Invalid),
        }
        self
    }

    pub fn steps(&self) -> Result<&[Step], DataError> {
        self.steps.as_deref().map_err(|err| *err)
    }

    pub(crate) fn name_players(&mut self, name_of: impl Fn(&AccountKey) -> Option<String>) {
        for step in self.steps.iter_mut().flatten() {
            if let Owner::Player(account) = &step.owner
                && step.is_ranked
            {
                step.player_name = name_of(account);
            }
        }
    }

    pub fn apply<E: From<DataError>>(
        &self,
        revision: u64,
        mut read: impl FnMut(&Owner, &str) -> Result<Option<StoredValue>, E>,
    ) -> Result<Applied, E> {
        let mut edits = BTreeMap::new();
        let mut totals = Vec::new();
        for step in self.steps()? {
            let edit = match edits.entry((&step.owner, step.key.as_str())) {
                Entry::Occupied(edit) => edit.into_mut(),
                Entry::Vacant(place) => {
                    let before = read(&step.owner, &step.key)?;
                    place.insert(Edit {
                        owner: step.owner.clone(),
                        key: step.key.clone(),
                        is_ranked: false,
                        player_name: None,
                        after: before.clone(),
                        before,
                    })
                }
            };
            let value = step.action.run(edit.after.as_ref(), &mut totals)?;
            edit.after = value.map(|value| StoredValue { value, revision });
            edit.is_ranked |= step.is_ranked;
            edit.player_name.clone_from(&step.player_name);
        }
        let edits = edits.into_values().collect();
        Ok(Applied { totals, edits })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NumberedChange {
    pub id: [u8; 16],
    pub change: Change,
}

pub type ReadAnswer = Result<Option<StoredValue>, DataError>;
pub type ChangeAnswer = Result<Vec<i64>, DataError>;

pub trait Ledger: Send + 'static {
    fn read(&mut self, wanted: &[(Owner, String)]) -> Result<Vec<ReadAnswer>, LedgerError>;
    fn change(&mut self, changes: &[NumberedChange]) -> Result<Vec<ChangeAnswer>, LedgerError>;
    fn top(&mut self, key: &str, count: u8) -> Result<Vec<Standing>, LedgerError>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum DataRequest {
    Read(Owner, String),
    Change(Change),
    Top(String, u8),
}

#[derive(Clone, Debug, PartialEq)]
pub enum DataOutcome {
    Read(Option<StoredValue>),
    Changed(Vec<i64>),
    Top(Vec<Standing>),
}

pub type DataAnswer = Result<DataOutcome, DataError>;

impl DataRequest {
    pub(crate) fn read<K: Key>(owner: &Owner, key: &K) -> Result<Self, DataError> {
        check_place(owner, key.name())?;
        Ok(Self::Read(owner.clone(), key.name().to_owned()))
    }

    pub(crate) fn change(change: Change) -> Result<Self, DataError> {
        change.steps()?;
        Ok(Self::Change(change))
    }

    pub(crate) fn top(key: &Number, count: u8) -> Result<Self, DataError> {
        if !key.is_ranked {
            return Err(DataError::Invalid);
        }
        check_place(&Owner::Server, &key.name)?;
        Ok(Self::Top(key.name().to_owned(), count))
    }
}

impl DataOutcome {
    pub(crate) fn found<K: Key>(self) -> Result<Found<K::Value>, DataError> {
        let Self::Read(stored) = self else {
            return Err(DataError::NotSaved);
        };
        let revision = stored.as_ref().map_or(0, |stored| stored.revision);
        let value = stored.map(|stored| K::decode(stored.value)).transpose()?;
        Ok(Found { value, revision })
    }

    pub(crate) fn totals(self) -> Result<Vec<i64>, DataError> {
        match self {
            Self::Changed(totals) => Ok(totals),
            _ => Err(DataError::NotSaved),
        }
    }

    pub(crate) fn standings(self) -> Result<Vec<Standing>, DataError> {
        match self {
            Self::Top(standings) => Ok(standings),
            _ => Err(DataError::NotSaved),
        }
    }
}

pub fn answer_requests(
    ledger: &mut dyn Ledger,
    requests: Vec<DataRequest>,
    mut new_id: impl FnMut() -> [u8; 16],
) -> (Vec<DataAnswer>, Vec<LedgerError>) {
    let mut answers = vec![Err(DataError::NotSaved); requests.len()];
    let mut errors = Vec::new();
    let (mut changed, mut changes) = (Vec::new(), Vec::new());
    let (mut read, mut wanted) = (Vec::new(), Vec::new());
    let mut tops = Vec::new();
    for (answer, request) in answers.iter_mut().zip(requests) {
        match request {
            DataRequest::Change(change) => {
                changed.push(answer);
                let id = new_id();
                changes.push(NumberedChange { id, change });
            }
            DataRequest::Read(owner, key) => {
                read.push(answer);
                wanted.push((owner, key));
            }
            DataRequest::Top(key, count) => tops.push((answer, key, count)),
        }
    }
    if !changes.is_empty() {
        match ledger.change(&changes) {
            Ok(results) => {
                for (answer, result) in changed.into_iter().zip(results) {
                    *answer = result.map(DataOutcome::Changed);
                }
            }
            Err(err) => errors.push(err),
        }
    }
    if !wanted.is_empty() {
        match ledger.read(&wanted) {
            Ok(results) => {
                for (answer, result) in read.into_iter().zip(results) {
                    *answer = result.map(DataOutcome::Read);
                }
            }
            Err(err) => errors.push(err),
        }
    }
    for (answer, key, count) in tops {
        match ledger.top(&key, count) {
            Ok(standings) => *answer = Ok(DataOutcome::Top(standings)),
            Err(err) => errors.push(err),
        }
    }
    (answers, errors)
}
