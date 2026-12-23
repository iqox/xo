use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use thiserror::Error;
use xo_command::CommandSetError;
use xo_player::{
    Level, LevelEvent, LevelSettings, LoadedPlayer, PlaySession, PlayerId, PlayerProfile,
    vanilla_commands,
};
use xo_protocol::{
    Disconnect, GameMode, GamePacket, PackResponse, RequestChunkRadius, ResourcePackClientResponse,
    SetLocalPlayerAsInitialised, Skin, SpawnCatalog,
};
use xo_vanilla::VanillaError;
use xo_world::{MIN_Y, World};

pub const SPAWN: [f32; 3] = [0.5, 64.0, 0.5];
pub const GROUND: i32 = 63;

const CHUNK_RADIUS: i32 = 4;
const MAX_PLAYERS: usize = 100;
const NOON: i64 = 6_000;
const AIR: &str = "minecraft:air";
const STONE: &str = "minecraft:stone";

static CATALOG: LazyLock<Result<SpawnCatalog, VanillaError>> = LazyLock::new(xo_vanilla::load);

#[derive(Debug, Error)]
pub enum TestError {
    #[error("the game data cannot be read: {0}")]
    Catalog(&'static VanillaError),
    #[error("the game commands are not valid: {0}")]
    Commands(#[from] CommandSetError),
}

pub fn catalog() -> Result<&'static SpawnCatalog, TestError> {
    CATALOG.as_ref().map_err(TestError::Catalog)
}

#[derive(Debug)]
pub struct TestServer {
    pub(crate) level: Level,
    pub(crate) input_tick: u64,
    pub(crate) sent: BTreeMap<PlayerId, Vec<GamePacket>>,
    kicked: BTreeMap<PlayerId, Disconnect>,
    last_id: PlayerId,
}

impl TestServer {
    pub fn new(game_mode: GameMode) -> Result<Self, TestError> {
        let catalog = catalog()?;
        let block = |name| catalog.blocks.default_state(name).unwrap_or_default();
        let ground = (MIN_Y..=GROUND).map(|y| if y == GROUND { STONE } else { AIR });
        let layers: Vec<u32> = ground.map(block).collect();
        let world = World::flat(block(AIR), &layers);
        let settings = LevelSettings {
            game_mode,
            position: SPAWN,
            world_name: String::new(),
            time: NOON,
            daylight_cycle: false,
            max_chunk_radius: CHUNK_RADIUS,
            max_players: MAX_PLAYERS,
        };
        let mut level = Level::new(world, catalog.clone(), settings);
        level.set_commands(vanilla_commands()?);
        Ok(Self {
            level,
            input_tick: 0,
            sent: BTreeMap::new(),
            kicked: BTreeMap::new(),
            last_id: 0,
        })
    }

    #[must_use]
    pub fn level(&self) -> &Level {
        &self.level
    }

    pub fn level_mut(&mut self) -> &mut Level {
        &mut self.level
    }

    #[must_use]
    pub fn player(&self, id: PlayerId) -> Option<&PlaySession> {
        self.level.player(id)
    }

    pub fn join(&mut self, name: &str) -> PlayerId {
        let number = self.last_id + 1;
        let mut uuid = [0; 16];
        uuid[..8].copy_from_slice(&number.to_be_bytes());
        self.join_as(PlayerProfile {
            name: name.to_owned(),
            uuid,
            xuid: number.to_string(),
            play_fab_id: String::new(),
            skin: Arc::new(Skin::default()),
        })
    }

    pub fn join_as(&mut self, profile: PlayerProfile) -> PlayerId {
        self.last_id += 1;
        let id = self.last_id;
        self.change(|level, out| level.join(id, profile, out));
        for response in [PackResponse::HaveAllPacks, PackResponse::Completed] {
            let response = ResourcePackClientResponse { response };
            self.send(id, GamePacket::ResourcePackClientResponse(response));
        }
        let radius = RequestChunkRadius {
            radius: CHUNK_RADIUS,
            max_radius: 4,
        };
        self.send(id, GamePacket::RequestChunkRadius(radius));
        let initialised = SetLocalPlayerAsInitialised { runtime_id: id };
        self.send(id, GamePacket::SetLocalPlayerAsInitialised(initialised));
        id
    }

    pub fn leave(&mut self, id: PlayerId) {
        self.change(|level, out| level.leave(id, out));
    }

    pub fn send(&mut self, id: PlayerId, packet: GamePacket) {
        self.change(|level, out| level.handle(id, packet, out));
    }

    pub fn start(&mut self) {
        self.change(|level, out| level.start(out));
    }

    pub fn tick(&mut self) {
        self.change(|level, out| level.tick(out));
    }

    pub fn ticks(&mut self, count: u32) {
        for _ in 0..count {
            self.tick();
        }
    }

    pub fn console(&mut self, line: &str) -> Vec<String> {
        let replies = self.change(|level, out| level.run_console(line, out));
        replies.iter().map(|reply| reply.in_english()).collect()
    }

    pub fn packets(&mut self, id: PlayerId) -> Vec<GamePacket> {
        self.sent.remove(&id).unwrap_or_default()
    }

    #[must_use]
    pub fn kicked(&self, id: PlayerId) -> Option<&Disconnect> {
        self.kicked.get(&id)
    }

    #[must_use]
    pub fn block_at(&self, position: [i32; 3]) -> Option<&'static str> {
        let blocks = &catalog().ok()?.blocks;
        let state = blocks.state(self.level.world().block(position)?)?;
        Some(&state.name)
    }

    pub(crate) fn change<R>(
        &mut self,
        change: impl FnOnce(&mut Level, &mut Vec<(PlayerId, LevelEvent)>) -> R,
    ) -> R {
        let mut out = Vec::new();
        let result = change(&mut self.level, &mut out);
        loop {
            for (id, _) in self.level.take_player_requests() {
                self.level.load_player(id, LoadedPlayer::New, &mut out);
            }
            let columns = self.level.take_column_requests();
            for position in &columns {
                let column = self.level.world().generate(*position);
                self.level.load(*position, column, &mut out);
            }
            if columns.is_empty() {
                break;
            }
        }
        for (id, event) in out {
            match event {
                LevelEvent::Packets(packets) => self.sent.entry(id).or_default().extend(packets),
                LevelEvent::Kick(reason) => {
                    self.kicked.insert(id, reason);
                }
                LevelEvent::Spawned => {}
            }
        }
        result
    }
}
