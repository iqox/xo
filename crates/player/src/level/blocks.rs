use std::collections::BTreeMap;

use xo_protocol::{BlockPalette, CollisionBox, GamePacket, ItemStack, SpawnCatalog};
use xo_world::{BlockSet, MAX_Y, MIN_Y, WorldError, column_position};

use super::control::EditError;
use super::{JournalEntry, Level, LevelEvent, PlayerId, full_name, show_moving};
use crate::blast::Blast;
use crate::block_drops::{Harvest, drops_of, picked_item};
use crate::container::new_block_data;
use crate::dropped_item::Terrain;
use crate::fact::News;
use crate::falling::Landing;
use crate::module::Decision;
use crate::placement::{are_halves, integer, is_replaceable, retyped};
use crate::schedule::{Awaited, BUSY_TICKS, MAX_BLOCKS_PER_TICK};
use crate::session::{BlockEffect, neighbour};
use crate::terrain::Terrain as WorldTerrain;
use crate::zone::Zone;

pub const MAX_CHANGED_BLOCKS: usize = 65_536;

impl Level {
    #[must_use]
    pub fn blocks_named(&self, is_wanted: impl Fn(&str) -> bool) -> BlockSet {
        let blocks = &self.catalog.blocks;
        let is_wanted = |block: &u32| {
            let state = blocks.state(*block);
            state.is_some_and(|state| is_wanted(&state.name))
        };
        blocks.hashes().filter(is_wanted).collect()
    }

    #[must_use]
    pub fn block_property(&self, block: u32, name: &str) -> Option<i32> {
        integer(self.catalog.blocks.state(block)?.states.get(name)?)
    }

    #[must_use]
    pub fn with_block_property(&self, block: u32, name: &str, value: i32) -> Option<u32> {
        with_block_property(&self.catalog.blocks, block, name, value)
    }

    #[must_use]
    pub fn with_name(&self, block: u32, name: &str) -> Option<u32> {
        let palette = &self.catalog.blocks;
        palette.hash(&full_name(name), &palette.state(block)?.states)
    }

    #[must_use]
    pub fn is_full_block(&self, block: u32) -> bool {
        self.catalog.blocks.state(block).is_some()
            && self.catalog.collision.boxes(block) == [CollisionBox::CUBE]
    }

    #[must_use]
    pub fn has_collision(&self, block: u32) -> bool {
        self.catalog.blocks.state(block).is_some()
            && !self.catalog.collision.boxes(block).is_empty()
    }

    #[must_use]
    pub fn is_supported(&self, position: [i32; 3]) -> bool {
        self.stands(position)
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub(super) fn random_blocks(
        &mut self,
        per_sub_chunk: u8,
        wanted: &BlockSet,
    ) -> Vec<([i32; 3], u32)> {
        let dropped = &mut self.dropped;
        let next = &mut || (dropped.next_roll() * f64::from(u32::MAX)) as usize;
        self.world
            .pick_blocks(per_sub_chunk, wanted, MAX_BLOCKS_PER_TICK, next)
    }

    pub(super) fn tell_blocks(&mut self, out: &mut Vec<(PlayerId, LevelEvent)>) {
        let mut due = self.schedule.take_due(self.ticks, &self.world);
        due.retain(|awaited| !self.fires.is_paused(awaited.position));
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

    pub(super) fn set_second_layer(
        &mut self,
        position: [i32; 3],
        block: u32,
    ) -> Result<(), EditError> {
        self.check_position(position)?;
        if self.catalog.blocks.state(block).is_none() {
            return Err(EditError::UnknownBlock(block));
        }
        let air = self.world.air();
        if self.world.second_layer(position).unwrap_or(air) == block {
            return Ok(());
        }
        self.world.set_second_layer(position, block)?;
        self.record_change(position, None);
        Ok(())
    }

    pub(super) fn block_drops(&mut self, block: u32) -> Vec<ItemStack> {
        let Some(state) = self.catalog.blocks.state(block) else {
            return Vec::new();
        };
        let (mining, dropped) = (&self.catalog.mining, &mut self.dropped);
        drops_of(mining, state, Harvest::default(), &mut || {
            dropped.next_roll()
        })
    }

    pub(super) fn may_edit(&mut self, zone: Zone) -> bool {
        if self.check_editable(zone).is_err() {
            return false;
        }
        let terrain = WorldTerrain {
            world: &self.world,
            palette: &self.catalog.blocks,
        };
        let decision = self.modules.may_edit(&terrain, zone);
        self.note_failures();
        decision == Decision::Allow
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

    pub(super) fn drop_block(&mut self, position: [i32; 3], hardened: Option<u32>) -> Option<u64> {
        let block = self.world.block(position)?;
        let hardened_exists =
            hardened.is_none_or(|hardened| self.catalog.blocks.state(hardened).is_some());
        if is_replaceable(&self.catalog.blocks, block)
            || !hardened_exists
            || !self.falling.has_room()
            || self.world.block_data(position).is_some()
        {
            return None;
        }
        self.check_position(position).ok()?;
        self.world.set(position, self.world.air()).ok()?;
        self.note_change(position, block);
        self.falling
            .start(position, block, hardened, self.world.air())
    }

    fn note_change(&mut self, position: [i32; 3], previous: u32) {
        self.record_change(position, None);
        self.facts
            .push_back(News::Edited(Zone::between(position, position)));
        self.collapse(position, previous);
    }

    fn collapse(&mut self, position: [i32; 3], previous: u32) {
        let mut origins = vec![(position, previous)];
        while let Some((origin, removed)) = origins.pop() {
            for beside in (0..6).filter_map(|face| neighbour(origin, face)) {
                if self.stands(beside) {
                    self.reconnect(beside);
                    continue;
                }
                let mut fallen = Blast::default();
                self.clear(beside, &mut fallen);
                for (place, block) in &fallen.broken {
                    self.facts
                        .push_back(News::Edited(Zone::between(*place, *place)));
                    if !are_halves(&self.catalog.blocks, removed, *block) {
                        self.scatter_drops(*place, *block);
                    }
                }
                for (place, stack) in fallen.spilled {
                    self.dropped.scatter(place, vec![stack]);
                }
                origins.extend(fallen.broken);
            }
        }
        self.show_containers();
    }

    fn scatter_drops(&mut self, position: [i32; 3], block: u32) {
        let Some(state) = self.catalog.blocks.state(block) else {
            return;
        };
        let (mining, dropped) = (&self.catalog.mining, &mut self.dropped);
        let harvest = Harvest::default();
        let drops = drops_of(mining, state, harvest, &mut || dropped.next_roll());
        if self.dropped.room(&self.world, column_position(position)) >= drops.len() {
            self.dropped.scatter(position, drops);
        }
    }

    pub(super) fn tick_falling(&mut self, views: &mut BTreeMap<PlayerId, Vec<GamePacket>>) {
        if self.falling.has_changed() {
            self.advance_falls();
            let gone = self.falling.take_gone();
            show_moving(&mut self.members, &gone, self.falling.all(), views);
        }
    }

    pub(super) fn finish_falls(&mut self) {
        while !self.falling.is_empty() {
            self.advance_falls();
        }
    }

    fn advance_falls(&mut self) {
        for id in self.falling.ids() {
            let terrain = Terrain {
                world: &self.world,
                blocks: &self.catalog.blocks,
                collision: &self.catalog.collision,
            };
            if let Some(landing) = self.falling.advance(id, terrain) {
                if self.land_block(landing) {
                    self.falling.settle(id, landing);
                } else {
                    self.falling.remove(id);
                }
            }
        }
    }

    fn land_block(&mut self, Landing { position, block }: Landing) -> bool {
        let replaced = self.world.block(position);
        let replaced = replaced.filter(|block| is_replaceable(&self.catalog.blocks, *block));
        if let Some(replaced) = replaced
            && self.check_position(position).is_ok()
            && self.put_block(position, block, None).is_ok()
        {
            self.effects
                .push((None, BlockEffect::Placed { position, block }));
            self.note_change(position, replaced);
            return true;
        }
        let SpawnCatalog {
            blocks,
            mining,
            creative,
            ..
        } = &self.catalog;
        let item = picked_item(blocks, mining, creative, block);
        if let Some(item) = item
            && self.dropped.room(&self.world, column_position(position)) > 0
        {
            self.dropped.scatter(position, vec![item]);
        }
        false
    }
}

pub(crate) fn with_block_property(
    palette: &BlockPalette,
    block: u32,
    name: &str,
    value: i32,
) -> Option<u32> {
    let state = palette.state(block)?;
    let mut states = state.states.clone();
    let property = states.get_mut(name)?;
    let changed = retyped(property, value);
    if integer(&changed) != Some(value) {
        return None;
    }
    *property = changed;
    palette.hash(&state.name, &states)
}
