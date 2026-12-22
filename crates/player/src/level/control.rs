use std::collections::BTreeMap;
use std::ops::Deref;

use thiserror::Error;
use xo_protocol::{GameMode, GamePacket, ItemStack, Text};
use xo_world::{MIN_Y, WorldError, column_position};

use super::{Level, LevelEvent, Member, MemberState, PlayerId, PlayerProfile, push_packets};
use crate::container::new_block_data;
use crate::fact::Fact;
use crate::inventory::ItemPlace;
use crate::module::Module;
use crate::session::PlaySession;

const FARTHEST: f32 = 30_000_000.0;
const HIGHEST: f32 = 4_096.0;

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum EditError {
    #[error(transparent)]
    World(#[from] WorldError),
    #[error("{0} is not a block of the game")]
    UnknownBlock(u32),
}

pub struct Control<'a, M: Module> {
    pub(crate) level: &'a mut Level,
    pub(crate) out: &'a mut Vec<(PlayerId, LevelEvent)>,
    pub(crate) players: &'a mut BTreeMap<PlayerId, M::Player>,
}

impl<M: Module> Deref for Control<'_, M> {
    type Target = Level;

    fn deref(&self) -> &Level {
        self.level
    }
}

impl<M: Module> Control<'_, M> {
    #[must_use]
    pub fn players(&self) -> Vec<PlayerId> {
        self.level.playing().collect()
    }

    pub fn player(&mut self, id: PlayerId) -> Option<PlayerControl<'_>> {
        self.level.player(id)?;
        Some(PlayerControl {
            level: self.level,
            out: self.out,
            id,
        })
    }

    pub fn data(&mut self, id: PlayerId) -> Option<&mut M::Player> {
        if self.level.player(id).is_some() {
            return Some(self.players.entry(id).or_default());
        }
        self.players.get_mut(&id)
    }

    pub fn tell(&mut self, id: PlayerId, message: impl Into<String>) {
        if self.level.player(id).is_some() {
            self.level.tell(id, Text::System(message.into()), self.out);
        }
    }

    pub fn broadcast(&mut self, message: impl Into<String>) {
        self.level
            .broadcast(&Text::System(message.into()), self.out);
    }

    pub fn set_block(&mut self, position: [i32; 3], block: u32) -> Result<(), EditError> {
        self.level.put_block(position, block)
    }

    pub fn drop_item(&mut self, position: [i32; 3], stack: ItemStack) -> bool {
        self.level.drop_item(position, stack)
    }

    pub fn set_time(&mut self, time: i64) {
        self.level.set_time(time, self.out);
    }

    pub fn stop_server(&mut self) {
        self.level.stop_requested = true;
    }
}

pub struct PlayerControl<'a> {
    level: &'a mut Level,
    out: &'a mut Vec<(PlayerId, LevelEvent)>,
    id: PlayerId,
}

impl PlayerControl<'_> {
    #[must_use]
    pub fn id(&self) -> PlayerId {
        self.id
    }

    #[must_use]
    pub fn profile(&self) -> Option<&PlayerProfile> {
        self.level.profile(self.id)
    }

    #[must_use]
    pub fn session(&self) -> Option<&PlaySession> {
        self.level.player(self.id)
    }

    pub fn tell(&mut self, message: impl Into<String>) -> &mut Self {
        self.send(GamePacket::Text(Text::System(message.into())))
    }

    pub fn send(&mut self, packet: GamePacket) -> &mut Self {
        if self.session().is_some() {
            push_packets(self.id, vec![packet], self.out);
        }
        self
    }

    pub fn kick(&mut self, reason: &str) {
        self.level.expel(self.id, reason, self.out);
    }

    pub fn teleport(&mut self, position: [f32; 3]) -> bool {
        is_inside(position) && self.level.move_player(self.id, position, self.out)
    }

    pub fn set_game_mode(&mut self, mode: GameMode) -> &mut Self {
        self.level.set_mode(self.id, mode, self.out);
        self
    }

    pub fn allow_flight(&mut self, is_allowed: bool) -> &mut Self {
        self.change(|session, out| session.allow_flight(is_allowed, out))
    }

    pub fn set_walk_speed(&mut self, speed: f32) -> &mut Self {
        self.change(|session, out| session.set_walk_speed(speed, out))
    }

    pub fn set_fly_speed(&mut self, speed: f32) -> &mut Self {
        self.change(|session, out| session.set_fly_speed(speed, out))
    }

    pub fn give(&mut self, stack: ItemStack) -> u16 {
        self.level.give_item(self.id, stack)
    }

    pub fn set_item(&mut self, slot: usize, item: Option<ItemStack>) -> &mut Self {
        self.change(|session, _| session.set_item(ItemPlace::Slot(slot), item))
    }

    pub fn set_armour(&mut self, piece: usize, item: Option<ItemStack>) -> &mut Self {
        self.change(|session, _| session.set_item(ItemPlace::Armour(piece), item))
    }

    pub fn set_offhand(&mut self, item: Option<ItemStack>) -> &mut Self {
        self.change(|session, _| session.set_item(ItemPlace::Offhand, item))
    }

    pub fn clear_items(&mut self) -> &mut Self {
        self.change(|session, _| session.clear_items())
    }

    pub fn hold(&mut self, hotbar_slot: u8) -> &mut Self {
        self.change(|session, out| session.hold(hotbar_slot, out))
    }

    fn change(&mut self, change: impl FnOnce(&mut PlaySession, &mut Vec<GamePacket>)) -> &mut Self {
        if let Some(member) = self.level.members.get_mut(&self.id)
            && let MemberState::Playing(session) = &mut member.state
        {
            let mut packets = Vec::new();
            change(session, &mut packets);
            member.touched = true;
            push_packets(self.id, packets, self.out);
        }
        self
    }
}

impl Level {
    pub(super) fn playing(&self) -> impl Iterator<Item = PlayerId> {
        let playing = |(id, member): (&PlayerId, &Member)| member.session().map(|_| *id);
        self.members.iter().filter_map(playing)
    }

    fn put_block(&mut self, position: [i32; 3], block: u32) -> Result<(), EditError> {
        let state = self.catalog.blocks.state(block);
        let name = &state.ok_or(EditError::UnknownBlock(block))?.name;
        let previous = self.world.block(position);
        self.world.set(position, block)?;
        if previous == Some(block) {
            return Ok(());
        }
        self.world.drain(position)?;
        if self.world.block_data(position).is_none()
            && let Some(data) = new_block_data(name)
        {
            self.world.set_block_data(position, data)?;
        }
        self.record_change(position, None);
        self.containers.refresh(&mut self.world, position);
        self.show_containers();
        Ok(())
    }

    fn drop_item(&mut self, position: [i32; 3], stack: ItemStack) -> bool {
        let has_room = self.dropped.room(&self.world, column_position(position)) > 0;
        let is_dropped = has_room && stack.count > 0;
        if is_dropped {
            self.dropped.scatter(position, vec![stack]);
        }
        is_dropped
    }

    pub(super) fn give_item(&mut self, id: PlayerId, stack: ItemStack) -> u16 {
        let Some(member) = self.members.get_mut(&id) else {
            return 0;
        };
        let MemberState::Playing(session) = &mut member.state else {
            return 0;
        };
        member.touched = true;
        session.receive(&self.world, &mut self.dropped, stack)
    }

    pub(super) fn move_player(
        &mut self,
        id: PlayerId,
        position: [f32; 3],
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) -> bool {
        let Some(member) = self.members.get_mut(&id) else {
            return false;
        };
        member.touched = true;
        let MemberState::Playing(session) = &mut member.state else {
            return false;
        };
        let mut packets = Vec::new();
        session.stop_digging();
        session.teleport(position, &mut packets);
        push_packets(id, packets, out);
        true
    }

    pub(super) fn set_mode(
        &mut self,
        id: PlayerId,
        mode: GameMode,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let MemberState::Playing(session) = &mut member.state else {
            return;
        };
        member.touched = true;
        member.shown = None;
        let is_new = session.game_mode() != mode;
        let mut packets = Vec::new();
        session.close_container(
            &mut self.world,
            &mut self.containers,
            &mut self.dropped,
            &mut packets,
        );
        session.stop_digging();
        session.set_game_mode(mode, &mut packets);
        push_packets(id, packets, out);
        if is_new {
            self.facts.push_back((id, Fact::ChangedMode(mode)));
        }
        self.show_containers();
    }
}

pub(super) fn is_inside([x, y, z]: [f32; 3]) -> bool {
    x.abs() <= FARTHEST && z.abs() <= FARTHEST && (MIN_Y as f32..=HIGHEST).contains(&y)
}
