use std::cmp::Reverse;
use std::collections::BTreeMap;

use xo_player::{
    ChangeAnswer, DataError, DataValue, Edit, Ledger, LedgerError, NumberedChange, Owner,
    ReadAnswer, Standing, StoredValue,
};

type Place = (&'static str, Owner);

#[derive(Debug, Default)]
pub struct MemoryLedger {
    revision: u64,
    values: BTreeMap<Place, StoredValue>,
    names: BTreeMap<Place, String>,
}

impl MemoryLedger {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn stored(&self, owner: &Owner, key: &'static str) -> Option<StoredValue> {
        self.values.get(&(key, owner.clone())).cloned()
    }

    fn keep(&mut self, edit: Edit) {
        let place = (edit.key, edit.owner);
        let Some(after) = edit.after else {
            self.values.remove(&place);
            self.names.remove(&place);
            return;
        };
        self.values.insert(place.clone(), after);
        if edit.is_ranked {
            let name = self.names.entry(place).or_default();
            if let Some(player_name) = edit.player_name {
                *name = player_name;
            }
        }
    }
}

impl Ledger for MemoryLedger {
    fn read(&mut self, wanted: &[(Owner, &'static str)]) -> Result<Vec<ReadAnswer>, LedgerError> {
        let read = |(owner, key): &(Owner, &'static str)| Ok(self.stored(owner, key));
        Ok(wanted.iter().map(read).collect())
    }

    fn change(&mut self, changes: &[NumberedChange]) -> Result<Vec<ChangeAnswer>, LedgerError> {
        let change = |numbered: &NumberedChange| {
            self.revision += 1;
            let read = |owner: &Owner, key| Ok::<_, DataError>(self.stored(owner, key));
            let applied = numbered.change.apply(self.revision, read)?;
            for edit in applied.edits {
                self.keep(edit);
            }
            Ok(applied.totals)
        };
        Ok(changes.iter().map(change).collect())
    }

    fn top(&mut self, key: &'static str, count: u8) -> Result<Vec<Standing>, LedgerError> {
        let ranked = self.names.iter().filter(|((known, _), _)| *known == key);
        let mut standings: Vec<Standing> = ranked
            .filter_map(|(place, name)| match self.values.get(place)?.value {
                DataValue::Number(value) => Some(Standing {
                    owner: place.1.clone(),
                    name: name.clone(),
                    value,
                }),
                _ => None,
            })
            .collect();
        standings.sort_by_key(|standing| Reverse(standing.value));
        standings.truncate(usize::from(count));
        Ok(standings)
    }
}
