use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use thiserror::Error;
use xo_config::{MAX_COPIES, WorldName};

use super::atlas::{Dispatch, MAX_OTHER_WORLDS, Order, Report};
use super::{Caller, JournalEntry, Level, Member, PlayerId, TICKS_PER_SECOND};
use crate::fact::News;
use crate::hall::HallNews;

pub const EMPTY_COPY_TICKS: u64 = 1_200;

const REASON_CLOSED: &str = "it was closed";
const REASON_TEMPLATE_CLOSING: &str = "the world it copies is closing";
const REASON_TOO_MANY_WORLDS: &str = "too many worlds are open";

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum CopyError {
    #[error("{0} is not the name of a world that can be copied")]
    InvalidName(String),
    #[error("no more than {0} copies can be open")]
    TooMany(usize),
}

#[derive(Clone, Debug, Default)]
pub struct CopyNumbers(Arc<AtomicU64>);

impl CopyNumbers {
    pub(crate) fn name_copy(&self, template: &WorldName) -> WorldName {
        let number = self.0.fetch_add(1, Ordering::Relaxed);
        template.copy(number.wrapping_add(1))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Asker {
    World(WorldName),
    Hall(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Progress {
    AwaitsTemplate,
    Opening,
    Unwanted,
}

#[derive(Debug)]
struct OrderedCopy {
    asker: Asker,
    progress: Progress,
}

#[derive(Debug)]
pub(super) struct Copies {
    limit: usize,
    numbers: CopyNumbers,
    asked: BTreeMap<WorldName, BTreeSet<PlayerId>>,
    ordered: BTreeMap<WorldName, OrderedCopy>,
    empty_since: BTreeMap<WorldName, u64>,
}

impl Default for Copies {
    fn default() -> Self {
        Self {
            limit: usize::from(MAX_COPIES),
            numbers: CopyNumbers::default(),
            asked: BTreeMap::new(),
            ordered: BTreeMap::new(),
            empty_since: BTreeMap::new(),
        }
    }
}

impl Copies {
    pub(super) fn numbers(&self) -> CopyNumbers {
        self.numbers.clone()
    }

    pub(super) fn ask(&mut self, copy: WorldName) {
        self.asked.insert(copy, BTreeSet::new());
    }

    pub(super) fn is_asked(&self, name: &WorldName) -> bool {
        self.asked.contains_key(name)
    }

    pub(super) fn is_ordered(&self, name: &WorldName) -> bool {
        self.ordered.contains_key(name)
    }

    pub(super) fn wait(&mut self, id: PlayerId, name: &WorldName) {
        if let Some(waiting) = self.asked.get_mut(name) {
            waiting.insert(id);
        }
    }

    pub(super) fn stop_waiting(&mut self, id: PlayerId) {
        for waiting in self.asked.values_mut() {
            waiting.remove(&id);
        }
    }
}

impl Level {
    pub fn limit_copies(&mut self, limit: u16) {
        self.copies.limit = usize::from(limit.min(MAX_COPIES));
    }

    pub fn introduce(&self, other: &mut Self) {
        other.copies.limit = self.copies.limit;
        other.copies.numbers = self.copies.numbers.clone();
        other.halls.doors.clone_from(&self.halls.doors);
    }

    pub(super) fn open_copy(&mut self, template: &str) -> Result<String, CopyError> {
        let template =
            WorldName::parse(template).map_err(|_| CopyError::InvalidName(template.to_owned()))?;
        self.has_room_for_copy()?;
        let copy = self.copies.numbers.name_copy(&template);
        self.copies.ask(copy.clone());
        if self.is_main() {
            self.order_copy(copy.clone(), Asker::World(self.atlas.name.clone()));
        } else {
            self.atlas.reports.push(Report::OpenCopy(copy.clone()));
        }
        Ok(copy.to_string())
    }

    pub(super) fn close_copy(&mut self, name: &str) -> bool {
        let Some(copy) = self.world_called(name).filter(WorldName::is_copy) else {
            return false;
        };
        self.copies.asked.remove(&copy);
        if self.is_main() {
            self.end_copy(&copy);
        } else {
            self.atlas.reports.push(Report::CloseCopy(copy));
        }
        true
    }

    pub(super) fn world_called(&self, name: &str) -> Option<WorldName> {
        let main = WorldName::main();
        let mut known = [&main, &self.atlas.name]
            .into_iter()
            .chain(&self.atlas.open)
            .chain(self.copies.asked.keys())
            .chain(self.copies.ordered.keys());
        known.find(|known| known.as_str() == name).cloned()
    }

    fn copy_count(&self) -> usize {
        let worlds = self.atlas.open.iter().chain(&self.atlas.closing);
        let opening = if self.is_main() {
            self.copies.ordered.len()
        } else {
            self.copies.asked.len()
        };
        worlds.filter(|name| name.is_copy()).count() + opening
    }

    fn has_room_for_copy(&self) -> Result<(), CopyError> {
        let limit = self.copies.limit;
        if self.copy_count() < limit {
            Ok(())
        } else {
            Err(CopyError::TooMany(limit))
        }
    }

    pub(super) fn has_room_for_world(&self) -> bool {
        let worlds = self.atlas.open.iter().chain(&self.atlas.closing);
        let worlds = worlds.filter(|name| !name.is_copy()).count();
        worlds + self.atlas.opening.len() < MAX_OTHER_WORLDS
    }

    pub(super) fn order_copy(&mut self, copy: WorldName, asker: Asker) {
        let Some(template) = copy.template() else {
            return;
        };
        let is_open = template.is_main() || self.atlas.open.contains(&template);
        let is_opening = self.atlas.opening.contains_key(&template);
        let refusal = if let Err(err) = self.has_room_for_copy() {
            Some(err.to_string())
        } else if self.atlas.closing.contains(&template) {
            Some(REASON_TEMPLATE_CLOSING.to_owned())
        } else if !is_open && !is_opening && !self.has_room_for_world() {
            Some(REASON_TOO_MANY_WORLDS.to_owned())
        } else {
            None
        };
        if let Some(reason) = refusal {
            return self.fail_copy(asker, copy, reason);
        }
        let progress = if is_open {
            self.atlas.dispatches.push(Dispatch::Copy(copy.clone()));
            Progress::Opening
        } else {
            Progress::AwaitsTemplate
        };
        self.copies
            .ordered
            .insert(copy, OrderedCopy { asker, progress });
        if !is_open && !is_opening {
            self.atlas.opening.insert(template.clone(), Caller::Console);
            self.atlas.dispatches.push(Dispatch::Open {
                name: template,
                is_new: false,
            });
        }
    }

    pub(super) fn copy_opened_template(&mut self, template: &WorldName) {
        for (copy, ordered) in &mut self.copies.ordered {
            if ordered.progress == Progress::AwaitsTemplate
                && copy.template().as_ref() == Some(template)
            {
                ordered.progress = Progress::Opening;
                self.atlas.dispatches.push(Dispatch::Copy(copy.clone()));
            }
        }
    }

    pub(super) fn add_copy(&mut self, copy: &WorldName) {
        let ordered = self.copies.ordered.remove(copy);
        if ordered.is_some_and(|ordered| ordered.progress == Progress::Opening) {
            self.send_waiting();
        } else {
            self.close_world(copy);
        }
    }

    pub(super) fn send_waiting(&mut self) {
        let open = &self.atlas.open;
        let ready = self
            .copies
            .asked
            .extract_if(.., |copy, _| open.contains(copy));
        let ready: Vec<(WorldName, BTreeSet<PlayerId>)> = ready.collect();
        for (copy, waiting) in ready {
            for id in waiting {
                self.send_to(id, &copy);
            }
        }
    }

    pub(super) fn refuse_copy(&mut self, copy: &WorldName, reason: &str) {
        let ordered = self.copies.ordered.remove(copy);
        if let Some(ordered) = ordered.filter(|ordered| ordered.progress != Progress::Unwanted) {
            self.fail_copy(ordered.asker, copy.clone(), reason.to_owned());
        }
    }

    pub(super) fn refuse_copies_of(&mut self, template: &WorldName, reason: &str) {
        let ordered = self.copies.ordered.keys();
        let ordered = ordered.filter(|copy| copy.template().as_ref() == Some(template));
        for copy in ordered.cloned().collect::<Vec<_>>() {
            self.refuse_copy(&copy, reason);
        }
    }

    pub(super) fn end_copy(&mut self, copy: &WorldName) {
        if copy.is_copy() {
            self.close_world(copy);
            self.cancel_copy(copy);
        }
    }

    fn cancel_copy(&mut self, copy: &WorldName) {
        let Some(ordered) = self.copies.ordered.get_mut(copy) else {
            return;
        };
        let asker = ordered.asker.clone();
        match ordered.progress {
            Progress::Unwanted => return,
            Progress::Opening => ordered.progress = Progress::Unwanted,
            Progress::AwaitsTemplate => {
                self.copies.ordered.remove(copy);
            }
        }
        self.tell_asker(asker, copy.clone(), REASON_CLOSED.to_owned());
    }

    fn fail_copy(&mut self, asker: Asker, copy: WorldName, reason: String) {
        self.journal.push(JournalEntry::CopyFailed {
            name: copy.clone(),
            reason: reason.clone(),
        });
        self.tell_asker(asker, copy, reason);
    }

    fn tell_asker(&mut self, asker: Asker, copy: WorldName, reason: String) {
        match asker {
            Asker::World(world) if world == self.atlas.name => self.lose_copy(&copy, reason),
            Asker::World(world) => self.dispatch(world, Order::LoseCopy(copy, reason)),
            Asker::Hall(hall) => {
                let waiting = self.copies.asked.remove(&copy);
                for id in waiting.into_iter().flatten() {
                    self.fail_errand(id);
                }
                self.tell_one_hall(hall, HallNews::CopyFailed(copy, reason));
            }
        }
    }

    pub(super) fn lose_copy(&mut self, copy: &WorldName, reason: String) {
        if self.copies.asked.remove(copy).is_some() {
            let name = copy.to_string();
            self.facts.push_back(News::CopyFailed { name, reason });
        }
    }

    pub(super) fn close_empty_copies(&mut self) {
        if !self.is_main() || !self.ticks.is_multiple_of(TICKS_PER_SECOND.into()) {
            return;
        }
        let used: BTreeSet<&WorldName> =
            self.members.values().filter_map(Member::away_in).collect();
        let copies = self.atlas.open.iter().filter(|name| name.is_copy());
        let empty: BTreeSet<&WorldName> = copies.filter(|name| !used.contains(name)).collect();
        let since = &mut self.copies.empty_since;
        since.retain(|name, _| empty.contains(name));
        for name in empty {
            if !since.contains_key(name) {
                since.insert(name.clone(), self.ticks);
            }
        }
        let is_old = |since: u64| self.ticks.saturating_sub(since) >= EMPTY_COPY_TICKS;
        let old = since.extract_if(.., |_, since| is_old(*since));
        let old: Vec<WorldName> = old.map(|(name, _)| name).collect();
        for name in old {
            self.close_world(&name);
        }
    }
}
