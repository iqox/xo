use std::collections::{BTreeMap, BTreeSet};

use xo_config::WorldName;
use xo_protocol::Text;

use super::atlas::{Dispatch, Report};
use super::copies::{Asker, CopyNumbers};
use super::orders::Events;
use super::{Level, PlayerId};
use crate::hall::{Hall, HallDoors, HallError, HallNews, HallOrder};

#[derive(Debug)]
struct Errand {
    hall: usize,
    world: String,
    has_left: bool,
}

#[derive(Debug, Default)]
pub(super) struct Halls {
    pub(super) doors: Option<HallDoors>,
    errands: BTreeMap<PlayerId, Errand>,
    present: BTreeSet<PlayerId>,
}

impl Level {
    pub fn open_halls(&mut self, doors: HallDoors) -> CopyNumbers {
        self.halls.doors = Some(doors);
        self.copies.numbers()
    }

    pub(super) fn tell_hall<H: Hall>(
        &self,
        message: H::Message,
    ) -> Result<(), HallError<H::Message>> {
        match &self.halls.doors {
            Some(doors) => doors.tell::<H>(&self.atlas.name, message),
            None => Err(HallError::Unknown(message)),
        }
    }

    pub fn follow_hall(&mut self, hall: usize, order: HallOrder, out: &mut Events) {
        self.settle(out, |level, out| match order {
            HallOrder::OpenCopy(copy) => {
                level.copies.ask(copy.clone());
                level.order_copy(copy, Asker::Hall(hall));
            }
            HallOrder::CloseWorld(copy) => {
                level.close_copy(&copy);
            }
            HallOrder::SendPlayer(id, world) => level.send_for_hall(hall, id, world),
            HallOrder::Tell(id, text) => level.tell(id, Text::System(text), out),
            HallOrder::Notify(world, note) => {
                if let Some(world) = level.world_called(&world) {
                    level.notify(&world, note);
                }
            }
            HallOrder::NotifyAll(note) => level.notify_all(note),
            HallOrder::StopServer => level.stop_requested = true,
        });
    }

    fn send_for_hall(&mut self, hall: usize, id: PlayerId, world: String) {
        let known = self.world_called(&world);
        if !known.is_some_and(|known| self.send_to(id, &known)) {
            return self.tell_one_hall(hall, HallNews::NotSent(id, world));
        }
        self.fail_errand(id);
        let errand = Errand {
            hall,
            world,
            has_left: false,
        };
        self.halls.errands.insert(id, errand);
    }

    pub(super) fn tell_one_hall(&mut self, hall: usize, news: HallNews) {
        let dispatch = Dispatch::ToHalls(Some(hall), news);
        self.atlas.dispatches.push(dispatch);
    }

    pub(super) fn fail_errand(&mut self, id: PlayerId) {
        if let Some(errand) = self.halls.errands.remove(&id) {
            self.tell_one_hall(errand.hall, HallNews::NotSent(id, errand.world));
        }
    }

    pub(super) fn start_errand(&mut self, id: PlayerId) {
        if let Some(errand) = self.halls.errands.get_mut(&id) {
            errand.has_left = true;
        }
    }

    pub(super) fn note_arrival(&mut self, id: PlayerId) {
        if self.halls.doors.is_none() || Self::is_puppet(id) {
            return;
        }
        if self.is_main() {
            self.hear_of_arrival(id, &WorldName::main());
        } else {
            self.atlas.reports.push(Report::Arrived(id));
        }
    }

    pub(super) fn hear_of_arrival(&mut self, id: PlayerId, world: &WorldName) {
        if !self.members.contains_key(&id) {
            return;
        }
        let errand = self.halls.errands.get(&id);
        if errand.is_some_and(|errand| errand.world == world.as_str()) {
            self.halls.errands.remove(&id);
        } else if errand.is_some_and(|errand| errand.has_left) {
            self.fail_errand(id);
        }
        self.halls.present.insert(id);
        let news = HallNews::Moved(id, Some(world.clone()));
        self.atlas.dispatches.push(Dispatch::ToHalls(None, news));
    }

    pub(super) fn note_departures(&mut self) {
        let gone = |id: &PlayerId| !self.members.contains_key(id);
        let gone: Vec<PlayerId> = self.halls.present.extract_if(.., gone).collect();
        for id in gone {
            self.halls.errands.remove(&id);
            let news = HallNews::Moved(id, None);
            self.atlas.dispatches.push(Dispatch::ToHalls(None, news));
        }
    }
}
