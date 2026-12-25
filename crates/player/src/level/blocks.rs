use xo_world::{MAX_Y, MIN_Y, WorldError, column_position};

use super::control::EditError;
use super::{JournalEntry, Level, LevelEvent, PlayerId};
use crate::container::new_block_data;
use crate::fact::News;
use crate::schedule::{Awaited, BUSY_TICKS};
use crate::zone::Zone;

pub const MAX_CHANGED_BLOCKS: usize = 65_536;

impl Level {
    pub(super) fn tell_blocks(&mut self, out: &mut Vec<(PlayerId, LevelEvent)>) {
        let due = self.schedule.take_due(self.ticks, &self.world);
        let settled = self.settling.take();
        self.note_busy_blocks();
        if due.is_empty() && settled.is_empty() {
            return;
        }
        self.with_modules(out, |modules, level, out| {
            for awaited in due {
                modules.tell_due(level, out, awaited);
            }
            if !settled.is_empty() {
                modules.tell_settled(level, out, &settled);
            }
        });
    }

    fn note_busy_blocks(&mut self) {
        if self.schedule.is_late(self.ticks) || !self.settling.is_empty() {
            self.busy_ticks += 1;
        } else {
            self.busy_ticks = 0;
        }
        if self.busy_ticks == BUSY_TICKS {
            self.journal.push(JournalEntry::BlocksBusy);
        }
    }

    pub(super) fn schedule(&mut self, owner: usize, position: [i32; 3], ticks: u32) -> bool {
        let awaited = Awaited { owner, position };
        let tick = self.ticks.saturating_add(ticks.max(1).into());
        (MIN_Y..=MAX_Y).contains(&position[1]) && self.schedule.add(awaited, tick)
    }

    pub(super) fn set_blocks(&mut self, changes: &[([i32; 3], u32)]) -> Result<u32, EditError> {
        if changes.len() > MAX_CHANGED_BLOCKS {
            return Err(EditError::TooManyChanges(changes.len()));
        }
        for (position, block) in changes {
            self.check_position(*position)?;
            if self.catalog.blocks.state(*block).is_none() {
                return Err(EditError::UnknownBlock(*block));
            }
        }
        let mut changed = 0;
        for (position, block) in changes {
            if self.world.block(*position) == Some(*block) {
                continue;
            }
            let state = self.catalog.blocks.state(*block);
            let data = state.and_then(|state| new_block_data(&state.name));
            self.put_block(*position, *block, data)?;
            changed += 1;
            let zone = Zone::between(*position, *position);
            self.facts.push_back(News::Edited(zone));
        }
        if changed > 0 {
            self.show_containers();
        }
        Ok(changed)
    }

    fn check_position(&self, position: [i32; 3]) -> Result<(), WorldError> {
        let column = column_position(position);
        if !(MIN_Y..=MAX_Y).contains(&position[1]) {
            Err(WorldError::OutOfBounds(position))
        } else if !self.world.is_loaded(column) {
            Err(WorldError::NotLoaded(column))
        } else if !self.world.is_editable(column) {
            Err(WorldError::Protected(column))
        } else {
            Ok(())
        }
    }
}
