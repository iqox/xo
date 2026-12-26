use xo_contract::{DataAction, DataAnswer, DataKind, DataOrder, DataOwner, DataPlace, DataValue};
use xo_player::{Change, Control, DataError, MAX_WORDS_BYTES, Number, Owner, Record, Words};

use crate::check::Ledger;
use crate::shelf::Shelf;

pub(crate) const MAX_WAITING_REQUESTS: usize = 128;
const MAX_KEY_BYTES: usize = 64;
const MAX_TOP: u8 = 100;

pub(crate) fn request(
    level: &mut Control<'_, Shelf>,
    ledger: &mut Ledger,
    plugin: &str,
    start: u64,
    order: DataOrder,
) {
    let fail = |ledger: &mut Ledger, reason: &str| {
        ledger.unknowns.note_refusal(plugin, reason);
        ledger.note_failed_data(order.request);
    };
    if ledger.waiting_data >= MAX_WAITING_REQUESTS {
        return fail(ledger, "too many saved data requests waiting");
    }
    if !is_valid_key(&order.key) {
        return fail(ledger, "invalid saved data key");
    }
    if !is_valid_action(&order) {
        return fail(ledger, "invalid saved data action");
    }
    let Some(owner) = resolve_owner(level, ledger, &order) else {
        return fail(ledger, "this player has no saved data account");
    };
    let full_key = format!("{plugin}:{}", order.key);
    ledger.waiting_data += 1;
    let name = plugin.to_owned();
    let request = order.request;
    let is_ranked = order.is_ranked;
    match order.action {
        DataAction::Get(kind) => match kind {
            DataKind::Number => {
                let key = number_key(full_key, is_ranked);
                level.read(&owner, &key, move |shelf, level, result| {
                    let answer = result.map(|found| DataAnswer::Number(found.value.unwrap_or(0)));
                    shelf.answer_data(level, &name, start, request, answer);
                });
            }
            DataKind::Bool => {
                let key = Record::<bool>::owned(full_key);
                level.read(&owner, &key, move |shelf, level, result| {
                    let answer = result.map(|found| DataAnswer::Bool(found.value.unwrap_or(false)));
                    shelf.answer_data(level, &name, start, request, answer);
                });
            }
            DataKind::Text => {
                let key = Words::owned(full_key);
                level.read(&owner, &key, move |shelf, level, result| {
                    let answer =
                        result.map(|found| DataAnswer::Text(found.value.unwrap_or_default()));
                    shelf.answer_data(level, &name, start, request, answer);
                });
            }
        },
        DataAction::Add(amount) => {
            let key = number_key(full_key, is_ranked);
            let change = Change::new().add(&owner, &key, amount);
            level.change(change, move |shelf, level, result| {
                let answer = result.and_then(|totals| {
                    totals
                        .first()
                        .copied()
                        .map(DataAnswer::Number)
                        .ok_or(DataError::NotSaved)
                });
                shelf.answer_data(level, &name, start, request, answer);
            });
        }
        DataAction::Take(amount) => {
            let key = number_key(full_key, is_ranked);
            let change = Change::new().take(&owner, &key, amount);
            level.change(change, move |shelf, level, result| {
                let answer = match result {
                    Ok(_) => Ok(DataAnswer::Bool(true)),
                    Err(DataError::NotEnough) => Ok(DataAnswer::Bool(false)),
                    Err(err) => Err(err),
                };
                shelf.answer_data(level, &name, start, request, answer);
            });
        }
        DataAction::Set(value) => {
            let change = match value {
                DataValue::Number(value) => {
                    Change::new().set(&owner, &number_key(full_key, is_ranked), value)
                }
                DataValue::Bool(value) => {
                    Change::new().set(&owner, &Record::<bool>::owned(full_key), value)
                }
                DataValue::Text(value) => Change::new().set(&owner, &Words::owned(full_key), value),
            };
            level.change(change, move |shelf, level, result| {
                let answer = result.map(|_| DataAnswer::Done);
                shelf.answer_data(level, &name, start, request, answer);
            });
        }
        DataAction::Remove => {
            let key = number_key(full_key, is_ranked);
            let change = Change::new().remove(&owner, &key);
            level.change(change, move |shelf, level, result| {
                let answer = result.map(|_| DataAnswer::Done);
                shelf.answer_data(level, &name, start, request, answer);
            });
        }
        DataAction::Top(count) => {
            let key = number_key(full_key, is_ranked);
            let count = count.min(MAX_TOP);
            level.top(&key, count + 1, move |shelf, level, result| {
                let answer = result.map(|standings| {
                    let places = standings
                        .into_iter()
                        .filter(|standing| matches!(standing.owner, Owner::Player(_)))
                        .take(usize::from(count))
                        .map(|standing| DataPlace {
                            name: standing.name,
                            value: standing.value,
                        })
                        .collect();
                    DataAnswer::Top(places)
                });
                shelf.answer_data(level, &name, start, request, answer);
            });
        }
    }
}

fn is_valid_key(key: &str) -> bool {
    (1..=MAX_KEY_BYTES).contains(&key.len())
        && key
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_'))
}

fn is_valid_action(order: &DataOrder) -> bool {
    match &order.action {
        DataAction::Get(DataKind::Bool | DataKind::Text)
        | DataAction::Set(DataValue::Bool(_) | DataValue::Text(_))
            if order.is_ranked =>
        {
            false
        }
        DataAction::Set(DataValue::Text(text)) => text.len() <= MAX_WORDS_BYTES,
        DataAction::Top(_) => order.is_ranked && matches!(order.owner, DataOwner::Server),
        _ => true,
    }
}

fn resolve_owner(level: &Control<'_, Shelf>, ledger: &Ledger, order: &DataOrder) -> Option<Owner> {
    match order.owner {
        DataOwner::Server => Some(Owner::Server),
        DataOwner::Player(id) => level.account(id).or_else(|| {
            let departing = ledger.departing.as_ref();
            departing
                .filter(|(player, _)| *player == id)
                .map(|(_, owner)| owner.clone())
        }),
    }
}

fn number_key(name: String, is_ranked: bool) -> Number {
    if is_ranked {
        Number::ranked_owned(name)
    } else {
        Number::owned(name)
    }
}
