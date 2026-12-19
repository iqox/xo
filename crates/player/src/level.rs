use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use xo_protocol::{
    ACTOR_FLAG_ALWAYS_SHOW_NAME, ACTOR_FLAG_BREATHING, ACTOR_FLAG_CLIMB, ACTOR_FLAG_CRAWLING,
    ACTOR_FLAG_GLIDING, ACTOR_FLAG_HAS_GRAVITY, ACTOR_FLAG_SHOW_NAME, ACTOR_FLAG_SNEAKING,
    ACTOR_FLAG_SPRINTING, ACTOR_FLAG_SWIMMING, ANIMATE_SWING_ARM, ActorMetadata, AddPlayer,
    Animate, GameMode, GamePacket, HeldItemUpdate, ItemInstance, METADATA_AIR_SUPPLY,
    METADATA_ALWAYS_SHOW_NAME, METADATA_FLAGS_TWO, METADATA_HEIGHT, METADATA_MAX_AIR_SUPPLY,
    METADATA_NAME, METADATA_PLAYER_FLAGS, METADATA_WIDTH, MetadataValue, MobArmourEquipment,
    MoveActorAbsolute, PLAYER_EYE_HEIGHT, PlayerList, PlayerListEntry, RemoveActor, SetActorData,
    Skin, SpawnAction, SpawnCatalog, SpawnSequence, SpawnSettings,
};
use xo_world::World;

use crate::session::{
    MAX_AIR_SUPPLY, PLAYER_HALF_WIDTH, PLAYER_HEIGHT, PlaySession, PlaySettings, Pose,
    WINDOW_OFFHAND, block_update,
};

pub const SNEAKING_HEIGHT: f32 = 1.49;
pub const LOW_POSE_HEIGHT: f32 = 0.6;

pub type PlayerId = u64;

#[derive(Clone, Debug, PartialEq)]
pub enum LevelEvent {
    Packet(GamePacket),
    Spawned,
    Kick(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct LevelSettings {
    pub game_mode: GameMode,
    pub position: [f32; 3],
    pub world_name: String,
    pub max_chunk_radius: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerProfile {
    pub name: String,
    pub uuid: [u8; 16],
    pub xuid: String,
    pub play_fab_id: String,
    pub skin: Arc<Skin>,
}

#[derive(Debug)]
enum MemberState {
    Spawning {
        sequence: SpawnSequence,
        sent: BTreeSet<[i32; 2]>,
    },
    Playing(Box<PlaySession>),
}

#[derive(Debug)]
struct Member {
    profile: PlayerProfile,
    state: MemberState,
    visible: BTreeSet<PlayerId>,
}

impl Member {
    fn has_chunk(&self, chunk: [i32; 2]) -> bool {
        match &self.state {
            MemberState::Spawning { sent, .. } => sent.contains(&chunk),
            MemberState::Playing(session) => session.chunks().is_sent(chunk),
        }
    }

    fn session(&self) -> Option<&PlaySession> {
        match &self.state {
            MemberState::Playing(session) => Some(session),
            MemberState::Spawning { .. } => None,
        }
    }
}

#[derive(Debug)]
pub struct Level {
    world: World,
    catalog: SpawnCatalog,
    settings: LevelSettings,
    members: BTreeMap<PlayerId, Member>,
}

impl Level {
    #[must_use]
    pub fn new(world: World, catalog: SpawnCatalog, settings: LevelSettings) -> Self {
        Self {
            world,
            catalog,
            settings,
            members: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn world(&self) -> &World {
        &self.world
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.members.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    #[must_use]
    pub fn player(&self, id: PlayerId) -> Option<&PlaySession> {
        self.members.get(&id)?.session()
    }

    #[must_use]
    pub fn sees(&self, viewer: PlayerId, target: PlayerId) -> bool {
        self.members
            .get(&viewer)
            .is_some_and(|member| member.visible.contains(&target))
    }

    pub fn join(
        &mut self,
        id: PlayerId,
        profile: PlayerProfile,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        if self.members.contains_key(&id) {
            return;
        }
        let mut sequence = SpawnSequence::new(SpawnSettings {
            runtime_id: id,
            game_mode: self.settings.game_mode,
            position: self.settings.position,
            world_name: self.settings.world_name.clone(),
            max_chunk_radius: self.settings.max_chunk_radius,
            catalog: self.catalog.clone(),
        });
        let mut actions = Vec::new();
        sequence.start(&mut actions);
        let mut member = Member {
            profile,
            state: MemberState::Spawning {
                sequence,
                sent: BTreeSet::new(),
            },
            visible: BTreeSet::new(),
        };
        let spawned = self.run_spawn(id, &mut member, actions, out);
        self.members.insert(id, member);
        if spawned {
            self.announce(id, out);
        }
    }

    pub fn leave(&mut self, id: PlayerId, out: &mut Vec<(PlayerId, LevelEvent)>) -> bool {
        let Some(member) = self.members.remove(&id) else {
            return false;
        };
        let was_playing = member.session().is_some();
        for (&viewer, other) in &mut self.members {
            if other.visible.remove(&id) {
                out.push((viewer, packet(GamePacket::RemoveActor(remove_actor(id)))));
            }
            if was_playing && other.session().is_some() {
                let list = PlayerList::Remove(vec![member.profile.uuid]);
                out.push((viewer, packet(GamePacket::PlayerList(list))));
            }
        }
        true
    }

    pub fn handle(
        &mut self,
        id: PlayerId,
        packet: GamePacket,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        let Some(mut member) = self.members.remove(&id) else {
            return;
        };
        let mut spawned = false;
        let mut updates = Vec::new();
        let mut changed = Vec::new();
        match &mut member.state {
            MemberState::Spawning { sequence, .. } => {
                let mut actions = Vec::new();
                if let Err(err) = sequence.handle(packet, &mut actions) {
                    out.push((id, LevelEvent::Kick(err.to_string())));
                    return;
                }
                spawned = self.run_spawn(id, &mut member, actions, out);
            }
            MemberState::Playing(session) => {
                let place = (session.position(), session.rotation());
                let pose = session.pose();
                let held = held_item(session);
                let armour = session.inventory().armour();
                let offhand = session.inventory().offhand();
                let mut packets = Vec::new();
                let outcome = session.handle(&mut self.world, packet, &mut packets);
                out.extend(
                    packets
                        .into_iter()
                        .map(|packet| (id, LevelEvent::Packet(packet))),
                );
                changed = outcome.changed;
                if (session.position(), session.rotation()) != place {
                    updates.push(GamePacket::MoveActorAbsolute(movement(id, session)));
                }
                if outcome.swung {
                    updates.push(GamePacket::Animate(Animate {
                        action: ANIMATE_SWING_ARM,
                        runtime_id: id,
                    }));
                }
                if session.pose() != pose {
                    updates.push(GamePacket::SetActorData(SetActorData {
                        runtime_id: id,
                        metadata: player_metadata(&member.profile.name, session.pose()),
                        tick: 0,
                    }));
                }
                if held_item(session) != held {
                    updates.push(GamePacket::HeldItemUpdate(Box::new(held_update(
                        id, session,
                    ))));
                }
                if session.inventory().armour() != armour {
                    updates.push(armour_update(id, session));
                }
                if session.inventory().offhand() != offhand {
                    updates.push(offhand_update(id, session));
                }
            }
        }
        self.members.insert(id, member);
        self.broadcast_blocks(id, &changed, out);
        if spawned {
            self.announce(id, out);
        }
        for update in updates {
            self.broadcast(id, &update, out);
        }
        if self.player(id).is_some() {
            self.refresh_visibility(id, out);
        }
    }

    fn run_spawn(
        &self,
        id: PlayerId,
        member: &mut Member,
        actions: Vec<SpawnAction>,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) -> bool {
        let mut spawned = false;
        for action in actions {
            match action {
                SpawnAction::Send(packet) => out.push((id, LevelEvent::Packet(packet))),
                SpawnAction::SendChunk { x, z } => {
                    if let MemberState::Spawning { sent, .. } = &mut member.state {
                        sent.insert([x, z]);
                    }
                    let chunk = GamePacket::LevelChunk(self.world.column(x, z));
                    out.push((id, LevelEvent::Packet(chunk)));
                }
                SpawnAction::Spawned => {
                    let MemberState::Spawning { sequence, .. } = &member.state else {
                        continue;
                    };
                    let session = PlaySession::new(
                        PlaySettings {
                            runtime_id: id,
                            game_mode: self.settings.game_mode,
                            position: self.settings.position,
                            chunk_radius: sequence.chunk_radius(),
                            max_chunk_radius: self.settings.max_chunk_radius,
                        },
                        &self.catalog,
                    );
                    out.push((id, LevelEvent::Spawned));
                    let mut packets = Vec::new();
                    session.start(&mut packets);
                    out.extend(
                        packets
                            .into_iter()
                            .map(|packet| (id, LevelEvent::Packet(packet))),
                    );
                    member.state = MemberState::Playing(Box::new(session));
                    spawned = true;
                }
            }
        }
        spawned
    }

    fn announce(&self, id: PlayerId, out: &mut Vec<(PlayerId, LevelEvent)>) {
        let Some(newcomer) = self.members.get(&id) else {
            return;
        };
        let entry = list_entry(id, &newcomer.profile);
        let mut known = Vec::new();
        for (&other, member) in &self.members {
            if member.session().is_none() {
                continue;
            }
            if other != id {
                let list = PlayerList::Add(vec![entry.clone()]);
                out.push((other, packet(GamePacket::PlayerList(list))));
            }
            known.push(list_entry(other, &member.profile));
        }
        out.push((id, packet(GamePacket::PlayerList(PlayerList::Add(known)))));
    }

    fn refresh_visibility(&mut self, id: PlayerId, out: &mut Vec<(PlayerId, LevelEvent)>) {
        let others: Vec<PlayerId> = self
            .members
            .iter()
            .filter(|(other, member)| **other != id && member.session().is_some())
            .map(|(other, _)| *other)
            .collect();
        for other in others {
            self.update_view(id, other, out);
            self.update_view(other, id, out);
        }
    }

    fn update_view(
        &mut self,
        viewer: PlayerId,
        target: PlayerId,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        let (Some(viewer_member), Some(target_member)) =
            (self.members.get(&viewer), self.members.get(&target))
        else {
            return;
        };
        let Some(target_session) = target_member.session() else {
            return;
        };
        let should_see = viewer_member.session().is_some()
            && viewer_member.has_chunk(chunk_of(target_session.position()));
        let sees = viewer_member.visible.contains(&target);
        if should_see == sees {
            return;
        }
        let events = if should_see {
            let mut events = vec![GamePacket::AddPlayer(Box::new(add_player(
                target,
                &target_member.profile,
                target_session,
            )))];
            let inventory = target_session.inventory();
            if inventory.armour() != [const { ItemInstance::empty() }; 4] {
                events.push(armour_update(target, target_session));
            }
            if inventory.offhand() != ItemInstance::empty() {
                events.push(offhand_update(target, target_session));
            }
            events
        } else {
            vec![GamePacket::RemoveActor(remove_actor(target))]
        };
        if let Some(viewer_member) = self.members.get_mut(&viewer) {
            if should_see {
                viewer_member.visible.insert(target);
            } else {
                viewer_member.visible.remove(&target);
            }
            out.extend(events.into_iter().map(|event| (viewer, packet(event))));
        }
    }

    fn broadcast(
        &self,
        source: PlayerId,
        update: &GamePacket,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        for (&viewer, member) in &self.members {
            if member.visible.contains(&source) {
                out.push((viewer, packet(update.clone())));
            }
        }
    }

    fn broadcast_blocks(
        &self,
        source: PlayerId,
        changed: &[[i32; 3]],
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        for &position in changed {
            let chunk = [position[0] >> 4, position[2] >> 4];
            for (&viewer, member) in &self.members {
                if viewer != source && member.has_chunk(chunk) {
                    out.push((viewer, packet(block_update(&self.world, position))));
                }
            }
        }
    }
}

fn packet(packet: GamePacket) -> LevelEvent {
    LevelEvent::Packet(packet)
}

fn unique_id(id: PlayerId) -> i64 {
    i64::try_from(id).unwrap_or(i64::MAX)
}

fn remove_actor(id: PlayerId) -> RemoveActor {
    RemoveActor {
        unique_id: unique_id(id),
    }
}

#[allow(clippy::cast_possible_truncation)]
fn chunk_of(position: [f32; 3]) -> [i32; 2] {
    let block = |axis: f32| axis.floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32;
    [block(position[0]) >> 4, block(position[2]) >> 4]
}

fn list_entry(id: PlayerId, profile: &PlayerProfile) -> PlayerListEntry {
    PlayerListEntry {
        uuid: profile.uuid,
        unique_id: unique_id(id),
        name: profile.name.clone(),
        xuid: profile.xuid.clone(),
        play_fab_id: profile.play_fab_id.clone(),
        skin: Arc::clone(&profile.skin),
    }
}

fn movement(id: PlayerId, session: &PlaySession) -> MoveActorAbsolute {
    let [x, y, z] = session.position();
    MoveActorAbsolute {
        runtime_id: id,
        flags: 0,
        position: [x, y + PLAYER_EYE_HEIGHT, z],
        rotation: session.rotation(),
    }
}

fn held_item(session: &PlaySession) -> (u8, Option<ItemInstance>) {
    let item = session.inventory().held().map(|stack| ItemInstance {
        stack: stack.clone(),
        stack_id: 0,
    });
    (session.inventory().held_slot(), item)
}

fn held_update(id: PlayerId, session: &PlaySession) -> HeldItemUpdate {
    let (hotbar_slot, item) = held_item(session);
    HeldItemUpdate {
        runtime_id: id,
        item: item.unwrap_or_else(ItemInstance::empty),
        shield_runtime_id: session.inventory().shield_runtime_id(),
        hotbar_slot,
        window: 0,
    }
}

fn shown(item: ItemInstance) -> ItemInstance {
    ItemInstance {
        stack_id: 0,
        ..item
    }
}

fn armour_update(id: PlayerId, session: &PlaySession) -> GamePacket {
    GamePacket::MobArmourEquipment(Box::new(MobArmourEquipment {
        runtime_id: id,
        armour: session.inventory().armour().map(shown),
        shield_runtime_id: session.inventory().shield_runtime_id(),
    }))
}

#[allow(clippy::cast_possible_truncation)]
fn offhand_update(id: PlayerId, session: &PlaySession) -> GamePacket {
    GamePacket::HeldItemUpdate(Box::new(HeldItemUpdate {
        runtime_id: id,
        item: shown(session.inventory().offhand()),
        shield_runtime_id: session.inventory().shield_runtime_id(),
        hotbar_slot: 0,
        window: WINDOW_OFFHAND as u8,
    }))
}

fn player_metadata(name: &str, pose: Pose) -> ActorMetadata {
    let mut metadata = ActorMetadata::default();
    metadata
        .0
        .insert(METADATA_FLAGS_TWO, MetadataValue::Long(0));
    for flag in [
        ACTOR_FLAG_HAS_GRAVITY,
        ACTOR_FLAG_CLIMB,
        ACTOR_FLAG_BREATHING,
        ACTOR_FLAG_SHOW_NAME,
        ACTOR_FLAG_ALWAYS_SHOW_NAME,
    ] {
        metadata.set_flag(flag);
    }
    for (active, flag) in [
        (pose.sneaking, ACTOR_FLAG_SNEAKING),
        (pose.sprinting, ACTOR_FLAG_SPRINTING),
        (pose.swimming, ACTOR_FLAG_SWIMMING),
        (pose.gliding, ACTOR_FLAG_GLIDING),
        (pose.crawling, ACTOR_FLAG_CRAWLING),
    ] {
        if active {
            metadata.set_flag(flag);
        }
    }
    let height = if pose.swimming || pose.gliding || pose.crawling {
        LOW_POSE_HEIGHT
    } else if pose.sneaking {
        SNEAKING_HEIGHT
    } else {
        PLAYER_HEIGHT
    };
    metadata.0.extend([
        (METADATA_NAME, MetadataValue::String(name.to_owned())),
        (METADATA_ALWAYS_SHOW_NAME, MetadataValue::Byte(1)),
        (METADATA_AIR_SUPPLY, MetadataValue::Short(MAX_AIR_SUPPLY)),
        (METADATA_PLAYER_FLAGS, MetadataValue::Byte(0)),
        (
            METADATA_MAX_AIR_SUPPLY,
            MetadataValue::Short(MAX_AIR_SUPPLY),
        ),
        (
            METADATA_WIDTH,
            MetadataValue::Float(PLAYER_HALF_WIDTH * 2.0),
        ),
        (METADATA_HEIGHT, MetadataValue::Float(height)),
    ]);
    metadata
}

fn add_player(id: PlayerId, profile: &PlayerProfile, session: &PlaySession) -> AddPlayer {
    let [pitch, yaw, head_yaw] = session.rotation();
    let held = held_update(id, session);
    AddPlayer {
        uuid: profile.uuid,
        name: profile.name.clone(),
        runtime_id: id,
        position: session.position(),
        pitch,
        yaw,
        head_yaw,
        held: held.item,
        shield_runtime_id: held.shield_runtime_id,
        game_mode: session.game_mode(),
        metadata: player_metadata(&profile.name, session.pose()),
        abilities: session.abilities(),
    }
}
