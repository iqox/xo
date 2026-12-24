use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use thiserror::Error;
use xo_command::CommandSetError;
use xo_config::{ConfigError, WorldName};
use xo_player::{
    AccountKey, Dispatch, Level, LevelEvent, LevelSettings, LoadedPlayer, Order, PlaySession,
    PlayerId, PlayerProfile, PlayerRecord, Report, vanilla_commands,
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
    #[error(transparent)]
    WorldName(#[from] ConfigError),
    #[error("the game commands are not valid: {0}")]
    Commands(#[from] CommandSetError),
}

pub fn catalog() -> Result<&'static SpawnCatalog, TestError> {
    CATALOG.as_ref().map_err(TestError::Catalog)
}

type Events = Vec<(PlayerId, LevelEvent)>;

#[derive(Debug)]
pub struct TestServer {
    pub(crate) level: Level,
    pub(crate) input_tick: u64,
    pub(crate) sent: BTreeMap<PlayerId, Vec<GamePacket>>,
    kicked: BTreeMap<PlayerId, Disconnect>,
    last_id: PlayerId,
    worlds: BTreeMap<WorldName, Level>,
    here: BTreeSet<PlayerId>,
    stored: BTreeMap<AccountKey, PlayerRecord>,
    asked: Vec<(WorldName, bool)>,
}

impl TestServer {
    pub fn new(game_mode: GameMode) -> Result<Self, TestError> {
        let level = flat_level(game_mode)?;
        Ok(Self {
            level,
            input_tick: 0,
            sent: BTreeMap::new(),
            kicked: BTreeMap::new(),
            last_id: 0,
            worlds: BTreeMap::new(),
            here: BTreeSet::new(),
            stored: BTreeMap::new(),
            asked: Vec::new(),
        })
    }

    pub fn add_world(&mut self, name: &str, game_mode: GameMode) -> Result<(), TestError> {
        self.add_world_with(name, game_mode, |_| Ok(()))
    }

    pub fn add_world_with(
        &mut self,
        name: &str,
        game_mode: GameMode,
        prepare: impl FnOnce(&mut Level) -> Result<(), CommandSetError>,
    ) -> Result<(), TestError> {
        let name = WorldName::parse(name)?;
        let mut level = flat_level(game_mode)?.named(name.clone());
        prepare(&mut level)?;
        self.worlds.insert(name.clone(), level);
        self.change(|level, out| level.add_world(name, out));
        Ok(())
    }

    #[must_use]
    pub fn world(&self, name: &str) -> Option<&Level> {
        let mut worlds = self.worlds.iter();
        let found = worlds.find(|(known, _)| known.as_str() == name);
        found.map(|(_, level)| level)
    }

    pub fn close_world(&mut self, name: &str) {
        self.worlds.retain(|known, _| known.as_str() != name);
        if let Ok(name) = WorldName::parse(name) {
            self.change(|level, out| level.forget_world(&name, out));
        }
    }

    pub fn asked_worlds(&mut self) -> Vec<(WorldName, bool)> {
        std::mem::take(&mut self.asked)
    }

    #[must_use]
    pub fn whereabouts(&self, id: PlayerId) -> Option<&str> {
        self.level.whereabouts(id).map(WorldName::as_str)
    }

    pub(crate) fn level_of(&self, id: PlayerId) -> &Level {
        let world = self.level.whereabouts(id);
        let world = world.and_then(|world| self.worlds.get(world));
        world.unwrap_or(&self.level)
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
        self.level_of(id).player(id)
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
        let id = self.begin_join(profile);
        self.connect(id);
        id
    }

    pub fn begin_join(&mut self, profile: PlayerProfile) -> PlayerId {
        self.last_id += 1;
        let id = self.last_id;
        self.here.insert(id);
        self.change(|level, out| level.join(id, profile, out));
        id
    }

    pub fn connect(&mut self, id: PlayerId) {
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
    }

    pub fn leave(&mut self, id: PlayerId) {
        self.change(|level, out| level.leave(id, out));
    }

    pub fn send(&mut self, id: PlayerId, packet: GamePacket) {
        let world = self.level.whereabouts(id).cloned();
        let world = world.filter(|world| self.worlds.contains_key(world));
        self.change_in(world.as_ref(), |level, out| level.handle(id, packet, out));
    }

    pub fn start(&mut self) {
        self.change(|level, out| level.start(out));
        let names: Vec<WorldName> = self.worlds.keys().cloned().collect();
        for name in &names {
            self.change_in(Some(name), |level, out| level.start(out));
        }
    }

    pub fn tick(&mut self) {
        self.change(|level, out| level.tick(out));
        let names: Vec<WorldName> = self.worlds.keys().cloned().collect();
        for name in &names {
            self.change_in(Some(name), |level, out| level.tick(out));
        }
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

    pub(crate) fn change<R: Default>(
        &mut self,
        change: impl FnOnce(&mut Level, &mut Events) -> R,
    ) -> R {
        self.change_in(None, change)
    }

    pub fn change_in<R: Default>(
        &mut self,
        world: Option<&WorldName>,
        change: impl FnOnce(&mut Level, &mut Events) -> R,
    ) -> R {
        let mut out = Vec::new();
        let level = match world {
            Some(name) => self.worlds.get_mut(name),
            None => Some(&mut self.level),
        };
        let Some(level) = level else {
            return R::default();
        };
        let result = change(level, &mut out);
        self.settle(world, out);
        result
    }

    fn settle(&mut self, world: Option<&WorldName>, mut out: Events) {
        let level = match world {
            Some(name) => self.worlds.get_mut(name),
            None => Some(&mut self.level),
        };
        let Some(level) = level else {
            return;
        };
        loop {
            for (id, account) in level.take_player_requests() {
                let stored = self.stored.get(&account).cloned();
                let loaded = stored.map_or(LoadedPlayer::New, |record| {
                    LoadedPlayer::Saved(Box::new(record))
                });
                level.load_player(id, loaded, &mut out);
            }
            let columns = level.take_column_requests();
            for position in &columns {
                let column = level.world().generate(*position);
                level.load(*position, column, &mut out);
            }
            if columns.is_empty() {
                break;
            }
        }
        let reports = level.take_reports();
        for (id, event) in out {
            if world.is_none() && !self.here.contains(&id) {
                if let Some(away) = self.level.whereabouts(id).cloned() {
                    self.order(&away, Order::Deliver(id, event));
                }
                continue;
            }
            self.receive(id, event);
        }
        if let Some(world) = world {
            for report in reports {
                if let Report::Returned(traveller) = &report {
                    self.here.insert(traveller.id);
                }
                self.change(|level, out| level.hear_from(world, report, out));
            }
            return;
        }
        for dispatch in self.level.take_dispatches() {
            match dispatch {
                Dispatch::To(world, order) => {
                    if let Order::Arrive(traveller) = &order {
                        self.here.remove(&traveller.id);
                    }
                    self.order(&world, order);
                }
                Dispatch::Open { name, is_new } => self.asked.push((name, is_new)),
            }
        }
    }

    fn order(&mut self, world: &WorldName, order: Order) {
        self.change_in(Some(world), |level, out| level.follow(order, out));
    }

    fn receive(&mut self, id: PlayerId, event: LevelEvent) {
        match event {
            LevelEvent::Packets(packets) => self.sent.entry(id).or_default().extend(packets),
            LevelEvent::Kick(reason) => {
                self.kicked.insert(id, reason);
            }
            LevelEvent::Spawned => {}
        }
    }

    pub fn save(&mut self) {
        for level in self.worlds.values_mut() {
            level.request_save();
        }
        let names: Vec<WorldName> = self.worlds.keys().cloned().collect();
        for name in &names {
            self.change_in(Some(name), |level, _| {
                if let Some(unsaved) = level.take_unsaved() {
                    let saved: Vec<_> = unsaved
                        .columns
                        .iter()
                        .map(|column| column.saved())
                        .collect();
                    level.finish_save(&saved, &[]);
                }
            });
        }
        self.level.request_save();
        if let Some(unsaved) = self.level.take_unsaved() {
            let saved: Vec<_> = unsaved
                .columns
                .iter()
                .map(|column| column.saved())
                .collect();
            let players: Vec<_> = unsaved
                .players
                .iter()
                .map(|player| player.saved())
                .collect();
            for player in unsaved.players {
                self.stored.insert(player.account, player.record);
            }
            self.level.finish_save(&saved, &players);
        }
    }

    #[must_use]
    pub fn stored(&self, account: &AccountKey) -> Option<&PlayerRecord> {
        self.stored.get(account)
    }

    pub fn store(&mut self, account: AccountKey, record: PlayerRecord) {
        self.stored.insert(account, record);
    }
}

fn flat_level(game_mode: GameMode) -> Result<Level, TestError> {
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
    Ok(level)
}
