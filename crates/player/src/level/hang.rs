use xo_protocol::{GameMode, WORLD_EVENT_FRAME_BROKEN, WORLD_EVENT_FRAME_FILLED};
use xo_world::column_position;

use super::attack::{CREATIVE_REACH, REACH_MARGIN};
use super::{Level, PlayerId};
use crate::frame::is_frame;
use crate::painting::{Motive, Painting};
use crate::session::BlockEffect;
use crate::stored_item::item_named;

const PAINTING: &str = "minecraft:painting";

impl Level {
    #[must_use]
    pub fn painting(&self, id: u64) -> Option<&Painting> {
        self.paintings.get(id)
    }

    pub fn paintings(&self) -> impl Iterator<Item = (u64, &Painting)> {
        let hung = self.paintings.all().iter();
        hung.map(|(id, hung)| (*id, &hung.painting))
    }

    #[must_use]
    pub fn painting_at(&self, position: [i32; 3], face: u8, motive: Motive) -> Option<Painting> {
        let painting = Painting::around(position, face, motive)?;
        let is_known = |place: [i32; 3]| self.world.is_editable(column_position(place));
        let fits = painting
            .cells()
            .all(|cell| is_known(cell) && self.is_clear(cell))
            && painting
                .wall()
                .all(|wall| is_known(wall) && self.holds_painting(wall))
            && painting.cells().all(|cell| !self.paintings.covers(cell))
            && self.paintings.has_room(painting.chunk());
        fits.then_some(painting)
    }

    fn is_clear(&self, cell: [i32; 3]) -> bool {
        self.world.block(cell).is_some_and(|block| {
            let name = self.terrain().name_of(block);
            self.catalog.collision.boxes(block).is_empty()
                && name.is_some_and(|name| !is_frame(name))
        })
    }

    fn holds_painting(&self, wall: [i32; 3]) -> bool {
        let block = self.world.block(wall);
        block.is_some_and(|block| !self.catalog.collision.boxes(block).is_empty())
    }

    pub(super) fn hang(&mut self, position: [i32; 3], face: u8, motive: Motive) -> Option<u64> {
        let painting = self.painting_at(position, face, motive)?;
        let (id, entity) = self.paintings.hang(painting);
        self.dropped
            .keep_entity(&mut self.world, painting.chunk(), entity);
        self.show_painting_event(&painting, WORLD_EVENT_FRAME_FILLED);
        Some(id)
    }

    pub(super) fn take_down(&mut self, id: u64, drops: bool) -> bool {
        let Some(painting) = self.paintings.get(id).copied() else {
            return false;
        };
        let place = column_position(painting.corner);
        if drops && self.dropped.room(&self.world, place) == 0 {
            return false;
        }
        self.remove_painting(id, drops);
        true
    }

    fn remove_painting(&mut self, id: u64, drops: bool) {
        let Some(hung) = self.paintings.remove(id) else {
            return;
        };
        let painting = hung.painting;
        self.dropped
            .drop_entity(&mut self.world, painting.chunk(), &hung.entity);
        self.show_painting_event(&painting, WORLD_EVENT_FRAME_BROKEN);
        let item = item_named(PAINTING, &self.catalog).filter(|_| drops);
        self.dropped
            .scatter(painting.corner, item.into_iter().collect());
    }

    pub(super) fn tend_paintings(&mut self) {
        for id in self.paintings.take_stirred() {
            let Some(painting) = self.paintings.get(id).copied() else {
                continue;
            };
            let is_unloaded = |place: [i32; 3]| self.world.block(place).is_none();
            let stands = painting
                .cells()
                .all(|cell| is_unloaded(cell) || self.is_clear(cell))
                && painting
                    .wall()
                    .all(|wall| is_unloaded(wall) || self.holds_painting(wall));
            if !stands {
                self.remove_painting(id, true);
            }
        }
    }

    pub(super) fn reaches_painting(&self, id: PlayerId, target: u64) -> bool {
        let Some(member) = self.members.get(&id) else {
            return false;
        };
        let hung = self.paintings.get(target).zip(member.session());
        member.visible_things.contains(&target)
            && hung.is_some_and(|(painting, session)| {
                session.game_mode() != GameMode::Spectator
                    && session.is_alive()
                    && painting.distance_from(session.eye()) <= CREATIVE_REACH + REACH_MARGIN
            })
    }

    fn show_painting_event(&mut self, painting: &Painting, event: i32) {
        let position = painting.corner;
        self.effects
            .push((None, BlockEffect::Framed { position, event }));
    }
}
