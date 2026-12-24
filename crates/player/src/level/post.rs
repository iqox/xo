use std::collections::BTreeMap;

use xo_config::WorldName;

use super::Level;
use super::atlas::{Dispatch, Order, Report};
use crate::fact::News;
use crate::note::Note;

pub(super) type Post = BTreeMap<WorldName, Vec<Note>>;

impl Level {
    pub(super) fn notify(&mut self, world: &WorldName, note: Note) {
        if *world == self.atlas.name {
            self.receive_notes(vec![note]);
        } else if self.is_main() {
            self.post.entry(world.clone()).or_default().push(note);
        } else {
            self.ask_to_notify(Some(world), note);
        }
    }

    pub(super) fn notify_all(&mut self, note: Note) {
        if self.is_main() {
            for world in &self.atlas.open {
                if *world != note.from {
                    let notes = self.post.entry(world.clone()).or_default();
                    notes.push(note.clone());
                }
            }
        } else {
            self.ask_to_notify(None, note.clone());
        }
        self.receive_notes(vec![note]);
    }

    fn ask_to_notify(&mut self, world: Option<&WorldName>, note: Note) {
        if let Some(Report::Notified(last, notes)) = self.atlas.reports.last_mut()
            && last.as_ref() == world
        {
            notes.push(note);
        } else {
            let report = Report::Notified(world.cloned(), vec![note]);
            self.atlas.reports.push(report);
        }
    }

    pub(super) fn pass_notes(&mut self, world: Option<&WorldName>, notes: Vec<Note>) {
        for note in notes {
            match world {
                Some(world) => self.notify(world, note),
                None => self.notify_all(note),
            }
        }
    }

    pub(super) fn receive_notes(&mut self, notes: Vec<Note>) {
        self.facts.extend(notes.into_iter().map(News::Heard));
    }

    pub(super) fn send_post(&mut self) {
        for (world, notes) in std::mem::take(&mut self.post) {
            if self.atlas.open.contains(&world) {
                let order = Order::Hear(notes);
                self.atlas.dispatches.push(Dispatch::To(world, order));
            } else if self.copies.is_ordered(&world) {
                self.post.insert(world, notes);
            }
        }
    }

    pub(super) fn send_post_to(&mut self, world: &WorldName) {
        if let Some(notes) = self.post.remove(world) {
            let order = Order::Hear(notes);
            self.atlas
                .dispatches
                .push(Dispatch::To(world.clone(), order));
        }
    }
}
