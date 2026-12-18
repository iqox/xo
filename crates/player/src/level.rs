use std::collections::{BTreeMap, BTreeSet};

use xo_protocol::{GameMode, GamePacket, SpawnAction, SpawnCatalog, SpawnSequence, SpawnSettings};
use xo_world::World;

use crate::session::{PlaySession, PlaySettings, block_update};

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

#[derive(Debug)]
enum Member {
    Spawning {
        sequence: SpawnSequence,
        sent: BTreeSet<[i32; 2]>,
    },
    Playing(Box<PlaySession>),
}

impl Member {
    fn has_chunk(&self, chunk: [i32; 2]) -> bool {
        match self {
            Self::Spawning { sent, .. } => sent.contains(&chunk),
            Self::Playing(session) => session.chunks().is_sent(chunk),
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
        match self.members.get(&id)? {
            Member::Playing(session) => Some(session),
            Member::Spawning { .. } => None,
        }
    }

    pub fn join(&mut self, id: PlayerId, out: &mut Vec<(PlayerId, LevelEvent)>) {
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
        let mut member = Member::Spawning {
            sequence,
            sent: BTreeSet::new(),
        };
        self.run_spawn(id, &mut member, actions, out);
        self.members.insert(id, member);
    }

    pub fn leave(&mut self, id: PlayerId) -> bool {
        self.members.remove(&id).is_some()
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
        match &mut member {
            Member::Spawning { sequence, .. } => {
                let mut actions = Vec::new();
                if let Err(err) = sequence.handle(packet, &mut actions) {
                    out.push((id, LevelEvent::Kick(err.to_string())));
                    return;
                }
                self.run_spawn(id, &mut member, actions, out);
            }
            Member::Playing(session) => {
                let mut packets = Vec::new();
                let changed = session.handle(&mut self.world, packet, &mut packets);
                out.extend(
                    packets
                        .into_iter()
                        .map(|packet| (id, LevelEvent::Packet(packet))),
                );
                self.broadcast_blocks(id, &changed, out);
            }
        }
        self.members.insert(id, member);
    }

    fn run_spawn(
        &self,
        id: PlayerId,
        member: &mut Member,
        actions: Vec<SpawnAction>,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        for action in actions {
            match action {
                SpawnAction::Send(packet) => out.push((id, LevelEvent::Packet(packet))),
                SpawnAction::SendChunk { x, z } => {
                    if let Member::Spawning { sent, .. } = member {
                        sent.insert([x, z]);
                    }
                    let chunk = GamePacket::LevelChunk(self.world.column(x, z));
                    out.push((id, LevelEvent::Packet(chunk)));
                }
                SpawnAction::Spawned => {
                    let Member::Spawning { sequence, .. } = member else {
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
                    *member = Member::Playing(Box::new(session));
                }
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
                    out.push((
                        viewer,
                        LevelEvent::Packet(block_update(&self.world, position)),
                    ));
                }
            }
        }
    }
}
