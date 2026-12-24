use std::collections::BTreeMap;

use xo_world::World;

use crate::level::{Control, TICKS_PER_SECOND};
use crate::module::Module;
use crate::zone::Zone;

pub(crate) type Once<M> = Box<dyn FnOnce(&mut M, &mut Control<'_, M>) + Send>;
pub(crate) type Repeated<M> = Box<dyn FnMut(&mut M, &mut Control<'_, M>) + Send>;

#[must_use]
pub const fn seconds(count: u32) -> u64 {
    count as u64 * TICKS_PER_SECOND as u64
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct TimerId(u64);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Cooldown {
    ready_at: u64,
}

impl Cooldown {
    pub fn try_use(&mut self, now: u64, ticks: u64) -> bool {
        let is_ready = self.remaining(now) == 0;
        if is_ready {
            self.ready_at = now.saturating_add(ticks);
        }
        is_ready
    }

    #[must_use]
    pub fn remaining(&self, now: u64) -> u64 {
        self.ready_at.saturating_sub(now)
    }

    pub fn reset(&mut self) {
        self.ready_at = 0;
    }
}

pub(crate) enum Work<M: Module> {
    Once(Once<M>),
    Repeated(u64, Repeated<M>),
}

pub(crate) struct Timers<M: Module> {
    due: BTreeMap<(u64, TimerId), Work<M>>,
    waiting: Vec<(Zone, Once<M>)>,
    last_id: u64,
    running: Option<TimerId>,
}

impl<M: Module> Timers<M> {
    pub(crate) fn new() -> Self {
        Self {
            due: BTreeMap::new(),
            waiting: Vec::new(),
            last_id: 0,
            running: None,
        }
    }

    pub(crate) fn add(&mut self, now: u64, ticks: u64, work: Work<M>) -> TimerId {
        self.last_id += 1;
        let id = TimerId(self.last_id);
        self.insert(now, ticks, id, work);
        id
    }

    fn insert(&mut self, now: u64, ticks: u64, id: TimerId, work: Work<M>) {
        self.due
            .insert((now.saturating_add(ticks.max(1)), id), work);
    }

    pub(crate) fn cancel(&mut self, id: TimerId) -> bool {
        if self.running == Some(id) {
            self.running = None;
            return true;
        }
        self.due.extract_if(.., |key, _| key.1 == id).count() > 0
    }

    pub(crate) fn take_due(&mut self, now: u64) -> Option<(TimerId, Work<M>)> {
        let entry = self.due.first_entry()?;
        let (due, id) = *entry.key();
        (due <= now).then(|| (id, entry.remove()))
    }

    pub(crate) fn start(&mut self, id: TimerId) {
        self.running = Some(id);
    }

    pub(crate) fn finish(&mut self, now: u64, period: u64, id: TimerId, work: Repeated<M>) {
        if self.running.take().is_some() {
            self.insert(now, period, id, Work::Repeated(period, work));
        }
    }

    pub(crate) fn wait_for(&mut self, zone: Zone, work: Once<M>) {
        self.waiting.push((zone, work));
    }

    pub(crate) fn stop_waiting(&mut self, zone: Zone) {
        let waited = self.waiting.iter().position(|(waited, _)| *waited == zone);
        if let Some(waited) = waited {
            drop(self.waiting.remove(waited));
        }
    }

    pub(crate) fn waiting(&self) -> usize {
        self.waiting.len()
    }

    pub(crate) fn take_loaded(&mut self, world: &World) -> Option<Once<M>> {
        let is_loaded = |zone: Zone| zone.columns().all(|column| world.is_loaded(column));
        let mut waiting = self.waiting.iter();
        let loaded = waiting.position(|(zone, _)| is_loaded(*zone))?;
        Some(self.waiting.remove(loaded).1)
    }
}
