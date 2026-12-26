use std::cmp::Reverse;
use std::collections::BTreeMap;

use xo_player::{
    ChangeAnswer, DataError, DataValue, Edit, Ledger, LedgerError, NumberedChange, Owner,
    ReadAnswer, Standing, StoredValue,
};

#[derive(Debug, Default)]
pub struct MemoryLedger {
    revision: u64,
    values: BTreeMap<String, BTreeMap<Owner, StoredValue>>,
    names: BTreeMap<String, BTreeMap<Owner, String>>,
}

impl MemoryLedger {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn stored(&self, owner: &Owner, key: &str) -> Option<StoredValue> {
        self.values.get(key)?.get(owner).cloned()
    }

    fn keep(&mut self, edit: Edit) {
        let key = edit.key;
        let Some(after) = edit.after else {
            if let Some(owners) = self.values.get_mut(&key) {
                owners.remove(&edit.owner);
            }
            if let Some(owners) = self.names.get_mut(&key) {
                owners.remove(&edit.owner);
            }
            return;
        };
        self.values
            .entry(key.clone())
            .or_default()
            .insert(edit.owner.clone(), after);
        if edit.is_ranked {
            let name = self
                .names
                .entry(key)
                .or_default()
                .entry(edit.owner)
                .or_default();
            if let Some(player_name) = edit.player_name {
                *name = player_name;
            }
        }
    }
}

impl Ledger for MemoryLedger {
    fn read(&mut self, wanted: &[(Owner, String)]) -> Result<Vec<ReadAnswer>, LedgerError> {
        let read = |(owner, key): &(Owner, String)| Ok(self.stored(owner, key));
        Ok(wanted.iter().map(read).collect())
    }

    fn change(&mut self, changes: &[NumberedChange]) -> Result<Vec<ChangeAnswer>, LedgerError> {
        let change = |numbered: &NumberedChange| {
            self.revision += 1;
            let read = |owner: &Owner, key: &str| Ok::<_, DataError>(self.stored(owner, key));
            let applied = numbered.change.apply(self.revision, read)?;
            for edit in applied.edits {
                self.keep(edit);
            }
            Ok(applied.totals)
        };
        Ok(changes.iter().map(change).collect())
    }

    fn top(&mut self, key: &str, count: u8) -> Result<Vec<Standing>, LedgerError> {
        let Some(owners) = self.names.get(key) else {
            return Ok(Vec::new());
        };
        let values = self.values.get(key);
        let mut standings: Vec<Standing> = owners
            .iter()
            .filter_map(
                |(owner, name)| match values.and_then(|owners| owners.get(owner))?.value {
                    DataValue::Number(value) => Some(Standing {
                        owner: owner.clone(),
                        name: name.clone(),
                        value,
                    }),
                    _ => None,
                },
            )
            .collect();
        standings.sort_by_key(|standing| Reverse(standing.value));
        standings.truncate(usize::from(count));
        Ok(standings)
    }
}
