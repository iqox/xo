use std::collections::{BTreeMap, BTreeSet, VecDeque};

use xo_world::{World, column_position};

pub const MAX_SCHEDULED_BLOCKS: usize = 65_536;
pub const MAX_SETTLED_BLOCKS: usize = 65_536;
pub const MAX_BLOCKS_PER_TICK: usize = 4_096;
pub const MAX_DUE_BLOCKS_PER_TICK: usize = 2_048;
pub const BUSY_TICKS: u64 = 100;

type Turn = (u64, u64);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Awaited {
    pub(crate) owner: usize,
    pub(crate) position: [i32; 3],
}

#[derive(Debug, Default)]
pub(crate) struct Schedule {
    turns: BTreeMap<Turn, Awaited>,
    awaited: BTreeMap<Awaited, Option<Turn>>,
    asleep: BTreeMap<[i32; 2], Vec<Awaited>>,
    last: u64,
}

impl Schedule {
    pub(crate) fn add(&mut self, awaited: Awaited, tick: u64) -> bool {
        match self.awaited.get(&awaited).copied() {
            Some(None) => return true,
            Some(Some(turn)) if turn.0 <= tick => return true,
            Some(Some(turn)) => {
                self.turns.remove(&turn);
            }
            None if self.awaited.len() < MAX_SCHEDULED_BLOCKS || self.forget_asleep() => {}
            None => return false,
        }
        self.enqueue(awaited, tick);
        true
    }

    fn enqueue(&mut self, awaited: Awaited, tick: u64) {
        self.last += 1;
        let turn = (tick, self.last);
        self.turns.insert(turn, awaited);
        self.awaited.insert(awaited, Some(turn));
    }

    fn forget_asleep(&mut self) -> bool {
        let Some(mut column) = self.asleep.first_entry() else {
            return false;
        };
        let forgotten = column.get_mut().pop();
        if column.get().is_empty() {
            column.remove();
        }
        forgotten.is_some_and(|awaited| self.awaited.remove(&awaited).is_some())
    }

    pub(crate) fn take_due(&mut self, now: u64, world: &World) -> Vec<Awaited> {
        let mut due = Vec::new();
        for _ in 0..MAX_DUE_BLOCKS_PER_TICK {
            let Some(next) = self.turns.first_entry().filter(|next| next.key().0 <= now) else {
                break;
            };
            let awaited = next.remove();
            let column = column_position(awaited.position);
            if world.is_loaded(column) {
                self.awaited.remove(&awaited);
                due.push(awaited);
            } else {
                self.awaited.insert(awaited, None);
                self.asleep.entry(column).or_default().push(awaited);
            }
        }
        due
    }

    pub(crate) fn wake(&mut self, column: [i32; 2], now: u64) {
        for awaited in self.asleep.remove(&column).into_iter().flatten() {
            self.enqueue(awaited, now);
        }
    }

    pub(crate) fn by_column(&self) -> BTreeMap<[i32; 2], BTreeSet<[i32; 3]>> {
        let mut columns: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        for Awaited { position, .. } in self.awaited.keys() {
            let column = columns.entry(column_position(*position)).or_default();
            column.insert(*position);
        }
        columns
    }

    pub(crate) fn is_late(&self, now: u64) -> bool {
        let next = self.turns.first_key_value();
        next.is_some_and(|((tick, _), _)| *tick <= now)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Settling {
    queue: VecDeque<[i32; 3]>,
    known: BTreeSet<[i32; 3]>,
}

impl Settling {
    pub(crate) fn add(&mut self, position: [i32; 3]) {
        if self.known.len() < MAX_SETTLED_BLOCKS && self.known.insert(position) {
            self.queue.push_back(position);
        }
    }

    pub(crate) fn take(&mut self) -> Vec<[i32; 3]> {
        let count = self.queue.len().min(MAX_BLOCKS_PER_TICK);
        let settled: Vec<[i32; 3]> = self.queue.drain(..count).collect();
        for position in &settled {
            self.known.remove(position);
        }
        settled
    }

    pub(crate) fn columns(&self) -> impl Iterator<Item = [i32; 2]> {
        self.queue.iter().copied().map(column_position)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
}
