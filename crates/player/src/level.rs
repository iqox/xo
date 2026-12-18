use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use xo_protocol::{
    ACTOR_FLAG_ALWAYS_SHOW_NAME, ACTOR_FLAG_BREATHING, ACTOR_FLAG_CLIMB, ACTOR_FLAG_HAS_GRAVITY,
    ACTOR_FLAG_SHOW_NAME, ActorMetadata, AddPlayer, GameMode, GamePacket, METADATA_AIR_SUPPLY,
    METADATA_FLAGS_TWO, METADATA_HEIGHT, METADATA_MAX_AIR_SUPPLY, METADATA_NAME,
    METADATA_PLAYER_FLAGS, METADATA_WIDTH, MetadataValue, MoveActorAbsolute, PLAYER_EYE_HEIGHT,
    PlayerList, PlayerListEntry, RemoveActor, Skin, SpawnAction, SpawnCatalog, SpawnSequence,
    SpawnSettings,
};
use xo_world::World;

use crate::session::{
    MAX_AIR_SUPPLY, PLAYER_HALF_WIDTH, PLAYER_HEIGHT, PlaySession, PlaySettings, block_update,
};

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
        let mut moved = None;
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
                let before = (session.position(), session.rotation());
                let mut packets = Vec::new();
                changed = session.handle(&mut self.world, packet, &mut packets);
                out.extend(
                    packets
                        .into_iter()
                        .map(|packet| (id, LevelEvent::Packet(packet))),
                );
                if (session.position(), session.rotation()) != before {
                    moved = Some(movement(id, session));
                }
            }
        }
        self.members.insert(id, member);
        self.broadcast_blocks(id, &changed, out);
        if spawned {
            self.announce(id, out);
        }
        if let Some(movement) = moved {
            self.broadcast_movement(id, movement, out);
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
        let event = if should_see {
            packet(GamePacket::AddPlayer(Box::new(add_player(
                target,
                &target_member.profile,
                target_session,
            ))))
        } else {
            packet(GamePacket::RemoveActor(remove_actor(target)))
        };
        if let Some(viewer_member) = self.members.get_mut(&viewer) {
            if should_see {
                viewer_member.visible.insert(target);
            } else {
                viewer_member.visible.remove(&target);
            }
            out.push((viewer, event));
        }
    }

    fn broadcast_movement(
        &self,
        source: PlayerId,
        movement: MoveActorAbsolute,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        for (&viewer, member) in &self.members {
            if member.visible.contains(&source) {
                out.push((viewer, packet(GamePacket::MoveActorAbsolute(movement))));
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

fn add_player(id: PlayerId, profile: &PlayerProfile, session: &PlaySession) -> AddPlayer {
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
    metadata.0.extend([
        (METADATA_NAME, MetadataValue::String(profile.name.clone())),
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
        (METADATA_HEIGHT, MetadataValue::Float(PLAYER_HEIGHT)),
    ]);
    let [pitch, yaw, head_yaw] = session.rotation();
    AddPlayer {
        uuid: profile.uuid,
        name: profile.name.clone(),
        runtime_id: id,
        position: session.position(),
        pitch,
        yaw,
        head_yaw,
        game_mode: session.game_mode(),
        metadata,
        abilities: session.abilities(),
    }
}
