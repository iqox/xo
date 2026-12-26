use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use xo_command::{CommandSet, CommandSetError};
use xo_config::{AccessList, ListedPlayer, WorldName};
use xo_protocol::{
    ACTOR_FLAG_ALWAYS_SHOW_NAME, ACTOR_FLAG_BREATHING, ACTOR_FLAG_CLIMB, ACTOR_FLAG_HAS_GRAVITY,
    ACTOR_FLAG_SHOW_NAME, ANIMATE_SWING_ARM, ANIMATE_WAKE_UP, ActorMetadata, AddPlayer, Animate,
    BlockPalette, CollisionBox, DISCONNECT_BAD_PACKET, DISCONNECT_KICKED,
    DISCONNECT_LOGGED_IN_ELSEWHERE, DISCONNECT_NOT_ALLOWED, DISCONNECT_REASON_NO_REASON,
    DISCONNECT_SERVER_FULL, Disconnect, Emote, FormAnswer, FormRequest, FormResponse, GameMode,
    GamePacket, HeldItemUpdate, InventoryTransaction, ItemInstance, ItemStack, METADATA_AIR_SUPPLY,
    METADATA_ALWAYS_SHOW_NAME, METADATA_FLAGS_TWO, METADATA_HEIGHT, METADATA_MAX_AIR_SUPPLY,
    METADATA_NAME, METADATA_TEXT_BELOW_NAME, METADATA_VISIBLE_EFFECTS, METADATA_WIDTH,
    MetadataValue, MobArmourEquipment, MoveActorAbsolute, PLAYER_EYE_HEIGHT, PacketBudget,
    PlayerList, PlayerListEntry, RemoveActor, SetActorData, Skin, SpawnAction, SpawnCatalog,
    SpawnSequence, SpawnSettings, TakeItemActor, Text, Transfer,
};
use xo_world::{BlockUpgrades, Column, MIN_Y, SavedColumn, UnsavedColumn, World};

use crate::attempt::{Attempt, Surroundings};
use crate::blast::exposure;
use crate::camera::{Camera, camera_presets};
use crate::chat::{CHAT_BURST, CHAT_PER_SECOND, COMMAND_BURST, COMMANDS_PER_SECOND};
use crate::combat::{Combat, Harm};
use crate::connection::connected_block;
use crate::container::{ContainerKind, Containers};
use crate::display::{DisplayChange, Displays};
use crate::dropped_item::{DroppedItems, ItemChange, Terrain as SolidTerrain};
use crate::fact::{Fact, News};
use crate::falling::FallingBlocks;
use crate::form::FormQueue;
use crate::frame::{framed_stack, is_frame};
use crate::furnace::{Fires, Furnace, Heat};
use crate::interaction::{pressed_ticks, released_button};
use crate::inventory::ARMOUR_SLOTS;
use crate::map_picture::{MapPictures, SeenMaps};
use crate::mining::without_damage;
use crate::module::{Author, Decision, InstalledModules, Module};
use crate::options::ModuleOptions;
use crate::painting::Paintings;
use crate::projectile::{Projectiles, Target};
use crate::puppet::Strings;
use crate::recipe::RecipeBook;
use crate::record::{AccountKey, PlayerRecord};
use crate::schedule::{Schedule, Settling};
use crate::scores::Scores;
use crate::session::{
    BlockEffect, MAX_AIR_SUPPLY, PLAYER_HALF_WIDTH, PlaySession, PlaySettings, Pose,
    WINDOW_OFFHAND, actor_flags, bed_position, block_updates, neighbour, player_flags,
};
use crate::sign::shown_text;
use crate::weather::{FIRST_LIGHTNING_ID, Weather};

use crate::station::{Craft, Crafted, OpenStations, Station};
use crate::stored_item::item_named;
use crate::terrain::Terrain;
use atlas::Atlas;
use copies::Copies;
use data::Departed;
use halls::Halls;
use post::Post;
use replays::Replays;

mod admission;
mod atlas;
mod attack;
mod blocks;
mod camera;
mod control;
mod copies;
mod data;
mod gate;
mod halls;
mod hang;
mod harm;
mod maps;
mod operator;
mod orders;
mod paste;
mod post;
mod puppets;
mod replays;
mod sleep;
mod speech;
mod travel;

pub use admission::{LISTED_PLAYERS_SHOWN, MAX_RECENT_PLAYERS};
pub use atlas::{Dispatch, MAX_OTHER_WORLDS, Order, Report, ServerRequest, Stage, Traveller};
pub use blocks::MAX_CHANGED_BLOCKS;
pub(crate) use blocks::with_block_property;
pub(crate) use control::is_inside;
pub use control::{Control, EditError, MAX_FILLED_BLOCKS, MAX_KEPT_COLUMNS, PlayerControl};
pub use copies::{CopyError, CopyNumbers, EMPTY_COPY_TICKS};
pub(crate) use data::DataDesk;
pub use data::MAX_WAITING_DATA_REQUESTS;
pub use harm::VOID_DEPTH;
pub use orders::Caller;
pub use replays::{PlaybackId, RecordingId};
pub use speech::JournalEntry;

pub const TICKS_PER_SECOND: u32 = 20;
pub const MAX_BLOCK_UPDATES_PER_CHUNK: usize = 512;
pub const MAX_BLOCK_EFFECTS_PER_TICK: usize = 64;
pub const MAX_LOADING_COLUMNS: usize = 512;
pub const MAX_LOADING_PLAYERS: usize = 64;
const MAX_FAILED_COLUMNS: usize = 4_096;
pub const COLUMNS_LOADED_AHEAD: usize = 64;
const WATCH_INTERVAL_TICKS: u64 = 2;
const ITEMS_MOVED_PER_TICK: usize = 256;
pub const UNLOAD_INTERVAL_TICKS: u64 = 200;
pub const SAVE_INTERVAL_TICKS: u64 = 600;
pub const TIME_INTERVAL_TICKS: u64 = 200;
const TICKS_TO_LEAVE: u64 = 100;
const TICKS_BETWEEN_EMOTES: u64 = 20;
const EMOTE_ID_BYTES: usize = 36;
const MAX_ADDRESS_BYTES: usize = 255;
const MESSAGE_TRANSFERRED: &str = "You were sent to another server";
const MAX_ANSWERS_AT_ONCE: usize = 8;
const NAMESPACE: &str = "minecraft:";
const REFUSALS_PER_SECOND: u32 = 1;
const LUNAR_CYCLE_TICKS: i64 = 8 * 24_000;

const MESSAGE_WORLD_CLOSED: &str = "This world was closed, you can join again";
const MESSAGE_SERVER_FULL: &str = "The server is full";
const MESSAGE_UNREADABLE_PLAYER: &str =
    "Your player data could not be read. It has not been changed; contact the server owner.";
const MESSAGE_LOGGED_IN_ELSEWHERE: &str = "You logged in from another location";

pub type PlayerId = u64;

#[derive(Clone, Debug, PartialEq)]
pub enum LevelEvent {
    Packets(Vec<GamePacket>),
    Spawned,
    Kick(Disconnect),
}

#[derive(Clone, Debug, PartialEq)]
pub struct LevelSettings {
    pub game_mode: GameMode,
    pub position: [f32; 3],
    pub world_name: String,
    pub time: i64,
    pub daylight_cycle: bool,
    pub max_chunk_radius: i32,
    pub max_players: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerProfile {
    pub name: String,
    pub uuid: [u8; 16],
    pub xuid: String,
    pub play_fab_id: String,
    pub skin: Arc<Skin>,
}

impl PlayerProfile {
    #[must_use]
    pub fn account(&self) -> AccountKey {
        if self.xuid.is_empty() {
            AccountKey::Uuid(self.uuid)
        } else {
            AccountKey::Xuid(self.xuid.clone())
        }
    }

    fn same_account(&self, other: &Self) -> bool {
        self.uuid == other.uuid || (!self.xuid.is_empty() && self.xuid == other.xuid)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum LoadedPlayer {
    New,
    Saved(Box<PlayerRecord>),
    Unreadable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UnsavedPlayer {
    pub account: AccountKey,
    pub revision: u64,
    pub record: PlayerRecord,
}

impl UnsavedPlayer {
    #[must_use]
    pub fn saved(&self) -> SavedPlayer {
        SavedPlayer {
            account: self.account.clone(),
            revision: self.revision,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedPlayer {
    pub account: AccountKey,
    pub revision: u64,
}

#[derive(Clone, Debug)]
pub struct UnsavedLevel {
    pub columns: Vec<UnsavedColumn>,
    pub players: Vec<UnsavedPlayer>,
    pub time: i64,
    pub spawn: Option<[i32; 3]>,
}

#[derive(Debug)]
enum MemberState {
    Loading,
    Spawning {
        sequence: Box<SpawnSequence>,
        actions: VecDeque<SpawnAction>,
        sent: BTreeSet<[i32; 2]>,
    },
    Playing(Box<PlaySession>),
    Away {
        world: WorldName,
        is_leaving: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    pose: Pose,
    shown_effects: i64,
    is_invisible: bool,
    bed: Option<[i32; 3]>,
}

impl Look {
    fn of(session: &PlaySession) -> Self {
        Self {
            pose: session.pose(),
            shown_effects: session.shown_effects(),
            is_invisible: session.is_invisible(),
            bed: session.bed(),
        }
    }
}

#[derive(Debug, PartialEq)]
struct Appearance {
    position: [f32; 3],
    rotation: [f32; 3],
    look: Look,
    held: (u8, Option<ItemInstance>),
    armour: [ItemInstance; ARMOUR_SLOTS],
    offhand: ItemInstance,
    view: ([i32; 2], i32),
}

impl Appearance {
    fn of(session: &PlaySession) -> Self {
        Self {
            position: session.position(),
            rotation: session.rotation(),
            look: Look::of(session),
            held: held_item(session),
            armour: session.inventory().armour(),
            offhand: session.inventory().offhand(),
            view: (session.chunks().center(), session.chunks().radius()),
        }
    }
}

#[derive(Debug, Default)]
struct NameTag {
    name: Option<String>,
    listed: Option<String>,
    below: String,
    has_changed: bool,
}

#[derive(Debug)]
struct Member {
    profile: PlayerProfile,
    record: Option<PlayerRecord>,
    state: MemberState,
    visible: BTreeSet<PlayerId>,
    hidden: BTreeSet<PlayerId>,
    visible_things: BTreeSet<u64>,
    shown: Option<Appearance>,
    touched: bool,
    reappears: bool,
    swung: bool,
    emoted_at: Option<u64>,
    chat: PacketBudget,
    orders: PacketBudget,
    refusals: PacketBudget,
    position: Option<[f32; 3]>,
    kept: Option<PlayerRecord>,
    kept_respawn: Option<[f32; 3]>,
    forms: FormQueue,
    leaves_at: Option<u64>,
    latency: Option<Duration>,
    name_tag: NameTag,
    camera: Camera,
    maps: SeenMaps,
}

impl Member {
    fn name_tag(&self) -> &str {
        self.name_tag.name.as_ref().unwrap_or(&self.profile.name)
    }

    fn has_chunk(&self, chunk: [i32; 2]) -> bool {
        match &self.state {
            MemberState::Loading | MemberState::Away { .. } => false,
            MemberState::Spawning { sent, .. } => sent.contains(&chunk),
            MemberState::Playing(session) => session.chunks().is_sent(chunk),
        }
    }

    fn missing_columns(&self, world: &World, failed: &BTreeSet<[i32; 2]>) -> Vec<[i32; 2]> {
        match &self.state {
            MemberState::Loading | MemberState::Away { .. } => Vec::new(),
            MemberState::Spawning { actions, .. } => {
                missing(world, failed, actions.iter().filter_map(chunk_to_send))
            }
            MemberState::Playing(session) => {
                missing(world, failed, session.chunks().pending().iter().copied())
            }
        }
    }

    fn used_columns(&self, used: &mut BTreeSet<[i32; 2]>) {
        match &self.state {
            MemberState::Loading | MemberState::Away { .. } => {}
            MemberState::Spawning { actions, sent, .. } => {
                used.extend(sent);
                used.extend(actions.iter().filter_map(chunk_to_send));
            }
            MemberState::Playing(session) => used.extend(session.chunks().chunks()),
        }
    }

    fn session(&self) -> Option<&PlaySession> {
        match &self.state {
            MemberState::Playing(session) => Some(session),
            MemberState::Loading | MemberState::Spawning { .. } | MemberState::Away { .. } => None,
        }
    }

    fn away_in(&self) -> Option<&WorldName> {
        match &self.state {
            MemberState::Away { world, .. } => Some(world),
            _ => None,
        }
    }

    fn is_reachable(&self) -> bool {
        self.session().is_some() || (self.away_in().is_some() && !self.is_leaving())
    }

    fn is_leaving(&self) -> bool {
        matches!(self.state, MemberState::Away { is_leaving, .. } if is_leaving)
    }
}

#[derive(Debug)]
pub struct Level {
    world: World,
    containers: Containers,
    dropped: DroppedItems,
    projectiles: Projectiles,
    falling: FallingBlocks,
    displays: Displays,
    paintings: Paintings,
    upgrades: Arc<BlockUpgrades>,
    catalog: SpawnCatalog,
    settings: LevelSettings,
    members: BTreeMap<PlayerId, Member>,
    changes: BTreeMap<[i32; 2], ChunkChanges>,
    effects: Vec<(Option<PlayerId>, BlockEffect)>,
    pressed: BTreeMap<[i32; 3], u64>,
    schedule: Schedule,
    settling: Settling,
    busy_ticks: u64,
    loading: BTreeSet<[i32; 2]>,
    failed_columns: BTreeSet<[i32; 2]>,
    requests: Vec<[i32; 2]>,
    waiting: VecDeque<PlayerId>,
    loading_players: usize,
    unsaved: BTreeMap<AccountKey, (u64, PlayerRecord)>,
    revision: u64,
    ticks: u64,
    save_due: bool,
    time_changed: bool,
    moved_spawn: Option<[i32; 3]>,
    saving: bool,
    closed: bool,
    journal: Vec<JournalEntry>,
    commands: CommandSet,
    item_names: Arc<[String]>,
    access: Option<AccessList>,
    access_changed: bool,
    recent: VecDeque<ListedPlayer>,
    stop_requested: bool,
    pub(crate) modules: InstalledModules,
    facts: VecDeque<News>,
    post: Post,
    kept: BTreeMap<[i32; 2], usize>,
    last_form: u32,
    next_lightning_id: u64,
    pub(crate) answers_an_edit: bool,
    pasted_this_tick: usize,
    weather: Weather,
    combat: Option<Combat>,
    scores: Scores,
    harms: Vec<(PlayerId, Harm)>,
    puppets: BTreeMap<PlayerId, Strings>,
    replays: Replays,
    last_puppet: PlayerId,
    atlas: Atlas,
    copies: Copies,
    data: DataDesk,
    departed: Departed,
    halls: Halls,
    pictures: MapPictures,
    recipes: Arc<RecipeBook>,
    options: ModuleOptions,
    stations: OpenStations,
    has_frames: bool,
    fires: Fires,
}

#[derive(Debug)]
enum ChunkChanges {
    Few(BTreeMap<[i32; 3], Option<PlayerId>>),
    Many(Option<PlayerId>),
}

pub(crate) trait Moving {
    fn position(&self) -> [f32; 3];
    fn appearance(&self, id: u64) -> GamePacket;
    fn movement(&self, id: u64) -> Option<GamePacket>;

    fn is_new(&self) -> bool {
        false
    }
}

struct Scene<'a> {
    id: PlayerId,
    profile: &'a PlayerProfile,
    is_operator: bool,
    tick: u64,
    palette: &'a BlockPalette,
    others: &'a BTreeMap<PlayerId, Member>,
    modules: &'a mut InstalledModules,
    recipes: &'a RecipeBook,
    stations: &'a OpenStations,
    has_frames: bool,
    refusal: Option<String>,
}

impl<'a> Scene<'a> {
    fn author<'b>(&self, session: &'b PlaySession) -> Author<'b>
    where
        'a: 'b,
    {
        Author {
            id: self.id,
            profile: self.profile,
            session,
            is_operator: self.is_operator,
            tick: self.tick,
            palette: self.palette,
        }
    }
}

impl Surroundings for Scene<'_> {
    fn is_occupied(&self, block: [i32; 3], boxes: &[CollisionBox]) -> bool {
        let mut others = self.others.values().filter_map(Member::session);
        others.any(|other| other.occupies(block, boxes))
    }

    fn allows(&mut self, session: &PlaySession, world: &World, attempt: Attempt<'_>) -> bool {
        let author = self.author(session);
        match self.modules.decide(author, world, attempt) {
            Decision::Allow => true,
            Decision::Refuse(reason) => {
                self.refusal = Some(reason);
                false
            }
        }
    }

    fn has_frames(&self) -> bool {
        self.has_frames
    }

    fn has_station(&self, station: Station) -> bool {
        self.stations.contains_key(&station)
    }

    fn craft(
        &mut self,
        session: &PlaySession,
        station: Station,
        craft: &Craft,
        inputs: &[ItemStack],
    ) -> Option<Crafted> {
        if let Some(id) = craft.recipe()
            && !self.recipes.get(id)?.fits(station)
        {
            return None;
        }
        let author = self.author(session);
        self.modules.craft(author, station, craft, inputs)
    }
}

impl Level {
    #[must_use]
    pub fn new(world: World, catalog: SpawnCatalog, settings: LevelSettings) -> Self {
        let mut dropped = DroppedItems::new(catalog.clone());
        let mut paintings = Paintings::default();
        for chunk in world.positions() {
            dropped.load(&world, chunk);
            paintings.load(&world, chunk);
        }
        Self {
            world,
            containers: Containers::new(catalog.clone()),
            dropped,
            projectiles: Projectiles::new(),
            falling: FallingBlocks::default(),
            displays: Displays::new(),
            paintings,
            upgrades: Arc::default(),
            catalog,
            settings,
            members: BTreeMap::new(),
            changes: BTreeMap::new(),
            effects: Vec::new(),
            pressed: BTreeMap::new(),
            schedule: Schedule::default(),
            settling: Settling::default(),
            busy_ticks: 0,
            loading: BTreeSet::new(),
            failed_columns: BTreeSet::new(),
            requests: Vec::new(),
            waiting: VecDeque::new(),
            loading_players: 0,
            unsaved: BTreeMap::new(),
            revision: 0,
            ticks: 0,
            save_due: false,
            time_changed: false,
            moved_spawn: None,
            saving: false,
            closed: false,
            journal: Vec::new(),
            commands: CommandSet::default(),
            item_names: Arc::default(),
            access: None,
            access_changed: false,
            recent: VecDeque::new(),
            stop_requested: false,
            modules: InstalledModules::default(),
            facts: VecDeque::new(),
            post: Post::new(),
            kept: BTreeMap::new(),
            last_form: 0,
            weather: Weather::default(),
            next_lightning_id: FIRST_LIGHTNING_ID,
            answers_an_edit: false,
            pasted_this_tick: 0,
            combat: None,
            scores: Scores::default(),
            harms: Vec::new(),
            puppets: BTreeMap::new(),
            replays: Replays::default(),
            last_puppet: 0,
            atlas: Atlas::default(),
            copies: Copies::default(),
            data: DataDesk::default(),
            departed: Departed::default(),
            halls: Halls::default(),
            pictures: MapPictures::default(),
            recipes: Arc::default(),
            options: ModuleOptions::default(),
            stations: OpenStations::new(),
            has_frames: false,
            fires: Fires::default(),
        }
    }

    #[must_use]
    pub fn with_upgrades(self, upgrades: Arc<BlockUpgrades>) -> Self {
        Self { upgrades, ..self }
    }

    pub fn share_options(&mut self, options: ModuleOptions) {
        self.options = options;
    }

    #[must_use]
    pub fn options(&self) -> &ModuleOptions {
        &self.options
    }

    pub fn teach(&mut self, recipes: Arc<RecipeBook>) {
        self.catalog.crafting = Arc::clone(recipes.packet());
        self.recipes = recipes;
    }

    #[must_use]
    pub fn recipes(&self) -> &Arc<RecipeBook> {
        &self.recipes
    }

    pub fn install<M: Module>(&mut self, module: M) -> Result<(), CommandSetError> {
        let commands = module.commands();
        self.commands = self.commands.with(commands.clone())?;
        self.modules.add(module, commands);
        Ok(())
    }

    #[must_use]
    pub fn world(&self) -> &World {
        &self.world
    }

    #[must_use]
    pub fn dropped_items(&self) -> &DroppedItems {
        &self.dropped
    }

    #[must_use]
    pub fn len(&self) -> usize {
        let staying = self.members.values().filter(|member| !member.is_leaving());
        staying.count().saturating_sub(self.puppets.len())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[must_use]
    pub fn now(&self) -> u64 {
        self.ticks
    }

    #[must_use]
    pub fn terrain(&self) -> Terrain<'_> {
        Terrain {
            world: &self.world,
            palette: &self.catalog.blocks,
        }
    }

    #[must_use]
    pub fn weather(&self) -> Weather {
        self.weather
    }

    #[must_use]
    pub fn spawn(&self) -> [f32; 3] {
        self.settings.position
    }

    #[must_use]
    pub fn time(&self) -> i64 {
        self.settings.time
    }

    #[must_use]
    pub fn has_daylight_cycle(&self) -> bool {
        self.settings.daylight_cycle
    }

    #[must_use]
    pub fn player(&self, id: PlayerId) -> Option<&PlaySession> {
        self.members.get(&id)?.session()
    }

    fn session_mut(&mut self, id: PlayerId) -> Option<&mut PlaySession> {
        match &mut self.members.get_mut(&id)?.state {
            MemberState::Playing(session) => Some(session),
            MemberState::Loading | MemberState::Spawning { .. } | MemberState::Away { .. } => None,
        }
    }

    #[must_use]
    pub fn profile(&self, id: PlayerId) -> Option<&PlayerProfile> {
        self.members.get(&id).map(|member| &member.profile)
    }

    #[must_use]
    pub fn name_of(&self, id: PlayerId) -> Option<&str> {
        self.profile(id).map(|profile| profile.name.as_str())
    }

    #[must_use]
    pub fn position(&self, id: PlayerId) -> Option<[f32; 3]> {
        self.player(id).map(PlaySession::position)
    }

    #[must_use]
    pub fn ping(&self, id: PlayerId) -> Option<Duration> {
        self.members.get(&id)?.latency
    }

    pub fn set_ping(&mut self, id: PlayerId, latency: Duration) {
        if let Some(member) = self.members.get_mut(&id) {
            member.latency = Some(latency);
        }
    }

    #[must_use]
    pub fn block(&self, name: &str) -> Option<u32> {
        self.catalog.blocks.default_state(&full_name(name))
    }

    pub fn allow_chunks(&mut self, id: PlayerId, allowance: usize) {
        if let Some(Member {
            state: MemberState::Playing(session),
            ..
        }) = self.members.get_mut(&id)
        {
            session.allow_chunks(allowance);
        }
    }

    #[must_use]
    pub fn item(&self, name: &str, count: u16) -> Option<ItemStack> {
        let stack = item_named(&full_name(name), &self.catalog)?;
        Some(ItemStack { count, ..stack })
    }

    #[must_use]
    pub fn item_name(&self, stack: &ItemStack) -> Option<&str> {
        let mut items = self.catalog.items.iter();
        let entry = items.find(|item| i32::from(item.runtime_id) == stack.network_id)?;
        Some(&entry.name)
    }

    pub fn items(&self) -> impl Iterator<Item = (&str, i32)> {
        let items = self.catalog.items.iter();
        items.map(|item| (item.name.as_str(), item.runtime_id.into()))
    }

    #[must_use]
    pub fn durability(&self, network_id: i32) -> Option<u16> {
        let tool = self.catalog.mining.tool(network_id);
        let piece = self.catalog.armour.piece(network_id);
        tool.map(|tool| tool.durability)
            .or(piece.map(|piece| piece.durability))
    }

    #[must_use]
    pub fn chest_items(&self, position: [i32; 3]) -> Option<Vec<Option<ItemStack>>> {
        self.containers.items(&self.world, position)
    }

    #[must_use]
    pub fn framed_item(&self, position: [i32; 3]) -> Option<ItemStack> {
        let name = self.terrain().name_at(position)?;
        let data = self.world.block_data(position).filter(|_| is_frame(name))?;
        framed_stack(data, &self.catalog).ok()?
    }

    #[must_use]
    pub fn sign_text(&self, position: [i32; 3]) -> Option<String> {
        shown_text(self.world.block_data(position)?)
    }

    #[must_use]
    pub fn sees(&self, viewer: PlayerId, target: PlayerId) -> bool {
        self.members
            .get(&viewer)
            .is_some_and(|member| member.visible.contains(&target))
    }

    pub fn take_column_requests(&mut self) -> Vec<[i32; 2]> {
        std::mem::take(&mut self.requests)
    }

    pub fn fail_column(&mut self, position: [i32; 2]) {
        if !self.loading.remove(&position) {
            return;
        }
        if self.failed_columns.len() < MAX_FAILED_COLUMNS {
            self.failed_columns.insert(position);
        }
    }

    pub fn take_player_requests(&mut self) -> Vec<(PlayerId, AccountKey)> {
        let mut requests = Vec::new();
        while self.loading_players < MAX_LOADING_PLAYERS {
            let Some(id) = self.waiting.pop_front() else {
                break;
            };
            if let Some(member) = self.members.get(&id) {
                requests.push((id, member.profile.account()));
                self.loading_players += 1;
            }
        }
        requests
    }

    fn add_record(
        &mut self,
        id: PlayerId,
        loaded: LoadedPlayer,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        self.loading_players = self.loading_players.saturating_sub(1);
        let loading = |member: &mut Member| matches!(member.state, MemberState::Loading);
        let Some((_, mut member)) = self.members.extract_if(id..=id, |_, m| loading(m)).next()
        else {
            return;
        };
        member.record = match loaded {
            LoadedPlayer::New => None,
            LoadedPlayer::Saved(record) => Some(*record),
            LoadedPlayer::Unreadable => {
                let reason =
                    Disconnect::new(DISCONNECT_REASON_NO_REASON, MESSAGE_UNREADABLE_PLAYER);
                out.push((id, LevelEvent::Kick(reason)));
                return;
            }
        };
        self.let_in(id, member, out);
    }

    pub fn take_unsaved(&mut self) -> Option<UnsavedLevel> {
        let is_due = !self.saving && std::mem::take(&mut self.save_due);
        if !is_due || self.atlas.name.is_copy() {
            return None;
        }
        let mut members = std::mem::take(&mut self.members);
        for (id, member) in &mut members {
            self.keep_record(*id, member);
        }
        self.members = members;
        self.finish_falls();
        self.fires.store(&mut self.world, self.ticks);
        self.dropped.store_unsaved(&mut self.world);
        self.store_pending();
        let columns = self.world.unsaved_columns();
        let players: Vec<UnsavedPlayer> = self
            .unsaved
            .iter()
            .map(|(account, (revision, record))| UnsavedPlayer {
                account: account.clone(),
                revision: *revision,
                record: record.clone(),
            })
            .collect();
        let time_changed = std::mem::take(&mut self.time_changed);
        self.saving = self.closed || time_changed || !columns.is_empty() || !players.is_empty();
        self.saving.then_some(UnsavedLevel {
            columns,
            players,
            time: self.settings.time,
            spawn: self.moved_spawn,
        })
    }

    fn store_pending(&mut self) {
        let mut pending = self.schedule.by_column();
        let columns: Vec<[i32; 2]> = self.world.positions().collect();
        for column in columns {
            let pending = pending.remove(&column).unwrap_or_default();
            let _ = self.world.set_pending(column, pending);
        }
    }

    pub fn finish_save(&mut self, columns: &[SavedColumn], players: &[SavedPlayer]) {
        self.saving = false;
        self.world.mark_saved(columns);
        for SavedPlayer { account, revision } in players {
            if self.unsaved.get(account).map(|(latest, _)| latest) == Some(revision) {
                self.unsaved.remove(account);
            }
        }
    }

    pub fn fail_save(&mut self) {
        self.saving = false;
        self.time_changed = true;
    }

    fn keep_record(&mut self, id: PlayerId, member: &mut Member) {
        let is_kept = !Self::is_puppet(id) && !self.atlas.name.is_copy();
        let Some(session) = member.session().filter(|_| is_kept) else {
            return;
        };
        let kept = member.kept.clone();
        let mut record = kept.unwrap_or_else(|| session.record());
        record.world = (!self.is_main()).then(|| self.atlas.name.clone());
        if member.record.as_ref() == Some(&record) {
            return;
        }
        if self.is_main() {
            self.revision += 1;
            self.unsaved
                .insert(member.profile.account(), (self.revision, record.clone()));
        } else {
            let kept = Report::Kept(id, Box::new(record.clone()));
            self.atlas.reports.push(kept);
        }
        member.record = Some(record);
    }

    fn starting_record(&self, member: &Member) -> PlayerRecord {
        let mut record = member.record.clone().unwrap_or(PlayerRecord {
            position: self.settings.position,
            ..PlayerRecord::default()
        });
        if record.position[1] < MIN_Y as f32 || !self.is_home(&record) {
            record.position = self.settings.position;
        }
        record
    }

    pub fn request_save(&mut self) {
        self.save_due = true;
    }

    pub const fn limit_players(&mut self, limit: usize) {
        self.settings.max_players = limit;
    }

    #[must_use]
    pub fn is_saving(&self) -> bool {
        self.saving || self.save_due
    }

    fn add_column(
        &mut self,
        position: [i32; 2],
        column: Column,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        if !self.loading.remove(&position) {
            return;
        }
        self.failed_columns.remove(&position);
        self.world.load(position, column);
        self.dropped.load(&self.world, position);
        self.paintings.load(&self.world, position);
        self.schedule.wake(position, self.ticks);
        for pending in self.world.pending(position).into_iter().flatten() {
            self.settling.add(*pending);
        }
        self.stir_column(position);
        self.connect_old_blocks(position);
        let waiting: Vec<PlayerId> = self
            .members
            .iter()
            .filter(|(_, member)| match &member.state {
                MemberState::Spawning { actions, .. } => {
                    actions.front().and_then(chunk_to_send) == Some(position)
                }
                MemberState::Loading | MemberState::Playing(_) | MemberState::Away { .. } => false,
            })
            .map(|(id, _)| *id)
            .collect();
        for id in waiting {
            if let Some(member) = self.members.remove(&id) {
                self.continue_spawn(id, member, out);
            }
        }
    }

    fn admit(
        &mut self,
        id: PlayerId,
        profile: PlayerProfile,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        if self.members.contains_key(&id) {
            return;
        }
        if let Some(reason) = self.refusal(&profile) {
            out.push((id, LevelEvent::Kick(reason)));
            return;
        }
        let decision = self.modules.admit(&profile);
        self.note_failures();
        if let Decision::Refuse(reason) = decision {
            let reason = Disconnect::new(DISCONNECT_NOT_ALLOWED, &reason);
            out.push((id, LevelEvent::Kick(reason)));
            return;
        }
        let replaced: Vec<PlayerId> = self
            .members
            .iter()
            .filter(|(id, member)| !Self::is_puppet(**id) && !member.is_leaving())
            .filter(|(_, member)| member.profile.same_account(&profile))
            .map(|(other, _)| *other)
            .collect();
        for other in replaced {
            let reason =
                Disconnect::new(DISCONNECT_LOGGED_IN_ELSEWHERE, MESSAGE_LOGGED_IN_ELSEWHERE);
            out.push((other, LevelEvent::Kick(reason)));
            self.remove(other, out);
        }
        if self.len() >= self.settings.max_players {
            let reason = Disconnect::new(DISCONNECT_SERVER_FULL, MESSAGE_SERVER_FULL);
            out.push((id, LevelEvent::Kick(reason)));
            return;
        }
        let member = self.member(profile, None);
        self.members.insert(id, member);
        self.seat(id, out);
    }

    fn member(&self, profile: PlayerProfile, record: Option<PlayerRecord>) -> Member {
        Member {
            record,
            profile,
            state: MemberState::Loading,
            visible: BTreeSet::new(),
            hidden: BTreeSet::new(),
            visible_things: BTreeSet::new(),
            shown: None,
            touched: false,
            reappears: false,
            swung: false,
            emoted_at: None,
            chat: PacketBudget::new(CHAT_BURST, CHAT_PER_SECOND, self.now_millis()),
            orders: PacketBudget::new(COMMAND_BURST, COMMANDS_PER_SECOND, self.now_millis()),
            refusals: PacketBudget::new(1, REFUSALS_PER_SECOND, self.now_millis()),
            position: None,
            kept: None,
            kept_respawn: None,
            forms: FormQueue::default(),
            leaves_at: None,
            latency: None,
            name_tag: NameTag::default(),
            camera: Camera::default(),
            maps: SeenMaps::default(),
        }
    }

    fn start_spawn(
        &mut self,
        id: PlayerId,
        mut member: Member,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        let PlayerRecord {
            position,
            rotation: [pitch, yaw, _],
            game_mode,
            ..
        } = self.starting_record(&member);
        let mut sequence = Box::new(SpawnSequence::new(SpawnSettings {
            runtime_id: id,
            game_mode: game_mode.unwrap_or(self.settings.game_mode),
            position,
            pitch,
            yaw,
            world_spawn: self.settings.position,
            world_name: self.settings.world_name.clone(),
            time: self.settings.time,
            daylight_cycle: self.settings.daylight_cycle,
            max_chunk_radius: self.settings.max_chunk_radius,
            catalog: self.catalog.clone(),
        }));
        let mut actions = Vec::new();
        sequence.start(&mut actions);
        member.state = MemberState::Spawning {
            sequence,
            actions: actions.into(),
            sent: BTreeSet::new(),
        };
        self.continue_spawn(id, member, out);
    }

    fn remove(&mut self, id: PlayerId, out: &mut Vec<(PlayerId, LevelEvent)>) -> bool {
        if let Some(member) = self.members.get_mut(&id)
            && let MemberState::Away { world, is_leaving } = &mut member.state
        {
            if !std::mem::replace(is_leaving, true) {
                let world = world.clone();
                self.dispatch(world, Order::Leave(id));
            }
            return true;
        }
        if !self.members.contains_key(&id) {
            return false;
        }
        self.vacate(id, true, out);
        if !self.is_main() && !Self::is_puppet(id) {
            self.request_save();
            self.atlas.reports.push(Report::Left(id));
        }
        true
    }

    fn vacate(
        &mut self,
        id: PlayerId,
        says_goodbye: bool,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) -> Option<PlayerRecord> {
        let mut member = self.members.remove(&id)?;
        self.puppets.remove(&id);
        self.leave_container(id, &member);
        self.scores.forget(id);
        self.displays.forget_viewer(id);
        if let MemberState::Playing(session) = &mut member.state {
            let mended = session.stop_digging().map(|effect| (None, effect));
            self.effects.extend(mended);
        }
        self.keep_record(id, &mut member);
        let record = member.record.clone();
        let was_playing = member.session().is_some();
        for (&viewer, other) in &mut self.members {
            let mut packets = Vec::new();
            other.hidden.remove(&id);
            if other.visible.remove(&id) {
                packets.push(GamePacket::RemoveActor(remove_actor(id)));
            }
            if was_playing && other.session().is_some() {
                let list = PlayerList::Remove(vec![member.profile.uuid]);
                packets.push(GamePacket::PlayerList(list));
            }
            push_packets(viewer, packets, out);
        }
        if was_playing {
            if says_goodbye && !Self::is_puppet(id) {
                self.tell_left(&member.profile.name, out);
            }
            self.record_exit(id, member);
        }
        record
    }

    pub(crate) fn transfer(
        &mut self,
        id: PlayerId,
        transfer: Transfer,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) -> bool {
        let is_valid = !transfer.address.is_empty()
            && transfer.address.len() <= MAX_ADDRESS_BYTES
            && transfer.address.chars().all(|sign| sign.is_ascii_graphic())
            && transfer.port != 0;
        let Some(mut member) = self.members.remove(&id) else {
            return false;
        };
        let may_leave = is_valid && member.session().is_some();
        if may_leave {
            self.keep_record(id, &mut member);
            self.request_save();
            member.leaves_at = Some(self.ticks + TICKS_TO_LEAVE);
            push_packets(id, vec![GamePacket::Transfer(transfer)], out);
        }
        self.members.insert(id, member);
        may_leave
    }

    fn expel_transferred(&mut self, out: &mut Vec<(PlayerId, LevelEvent)>) {
        let is_late = |member: &Member| member.leaves_at.is_some_and(|tick| tick <= self.ticks);
        let late: Vec<PlayerId> = self
            .members
            .iter()
            .filter(|(_, member)| is_late(member))
            .map(|(id, _)| *id)
            .collect();
        for id in late {
            self.expel(id, MESSAGE_TRANSFERRED, out);
        }
    }

    pub(crate) fn expel(
        &mut self,
        id: PlayerId,
        reason: &str,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        if self.members.contains_key(&id) {
            let reason = Disconnect::new(DISCONNECT_KICKED, reason);
            out.push((id, LevelEvent::Kick(reason)));
            self.remove(id, out);
        }
    }

    fn with_modules(
        &mut self,
        out: &mut Vec<(PlayerId, LevelEvent)>,
        run: impl FnOnce(&mut InstalledModules, &mut Self, &mut Vec<(PlayerId, LevelEvent)>),
    ) {
        let mut modules = std::mem::take(&mut self.modules);
        run(&mut modules, self, out);
        self.modules = modules;
        self.note_failures();
        self.deal_harm(out);
    }

    fn report(&mut self, out: &mut Vec<(PlayerId, LevelEvent)>) {
        if self.modules.is_empty() {
            self.facts.clear();
            return;
        }
        for _ in 0..MAX_ANSWERS_AT_ONCE {
            if self.facts.is_empty() {
                return;
            }
            let facts = std::mem::take(&mut self.facts);
            self.with_modules(out, |modules, level, out| {
                for news in &facts {
                    modules.tell(level, out, news);
                }
            });
        }
    }

    fn record_exit(&mut self, id: PlayerId, member: Member) {
        let MemberState::Playing(mut session) = member.state else {
            return;
        };
        let closed = session.open_container().map(Fact::Closed);
        self.departed.remember(&member.profile);
        let left = Fact::Left(Box::new(member.profile));
        let facts = session.take_facts().into_iter().chain(closed);
        self.facts
            .extend(facts.chain([left]).map(|fact| News::Of(id, fact)));
    }

    fn collect_facts(&mut self) {
        for (&id, member) in &mut self.members {
            let MemberState::Playing(session) = &mut member.state else {
                continue;
            };
            let position = session.position();
            if let Some(previous) = member.position.replace(position)
                && previous != position
            {
                self.facts.push_back(News::Of(id, Fact::Moved(previous)));
            }
            let facts = session.take_facts().into_iter();
            let swung = member.swung.then_some(Fact::Swung);
            let facts = facts.chain(swung);
            self.facts.extend(facts.map(|fact| News::Of(id, fact)));
        }
    }

    fn shut(&mut self, reason: Option<&Disconnect>, out: &mut Vec<(PlayerId, LevelEvent)>) {
        self.with_modules(out, |modules, level, out| modules.stopping(level, out));
        self.end_replays();
        if reason.is_none() {
            let playing: Vec<PlayerId> = self.playing().collect();
            for id in playing {
                self.depart(id, WorldName::main(), out);
            }
        }
        let closed = Disconnect::new(DISCONNECT_KICKED, MESSAGE_WORLD_CLOSED);
        let reason = reason.unwrap_or(&closed);
        self.save_due = true;
        self.closed = true;
        self.release_buttons(u64::MAX);
        for (id, mut member) in std::mem::take(&mut self.members) {
            self.leave_container(id, &member);
            self.keep_record(id, &mut member);
            out.push((id, LevelEvent::Kick(reason.clone())));
            if !self.is_main() && !Self::is_puppet(id) {
                self.atlas.reports.push(Report::Left(id));
            }
            self.record_exit(id, member);
        }
        self.puppets.clear();
        self.pictures.clear();
        self.dropped.store_chunks(&mut self.world, |_| true);
        self.changes.clear();
        self.effects.clear();
    }

    fn leave_container(&mut self, id: PlayerId, member: &Member) {
        if let Some(container) = member.session().and_then(PlaySession::open_container) {
            self.containers.leave(&mut self.world, container, id);
            self.show_containers();
        }
    }

    pub(super) fn show_containers(&mut self) {
        for position in self.containers.take_changed() {
            self.record_change(position, None);
        }
        let effects = self.containers.take_effects();
        self.effects
            .extend(effects.into_iter().map(|effect| (None, effect)));
        for (station, position) in self.containers.take_stirred() {
            self.stir(station, position);
        }
    }

    fn stir(&mut self, station: Station, position: [i32; 3]) {
        if let Some(owner) = self.stations.get(&station).copied() {
            self.fires.resume(position);
            self.schedule(owner, position, 1);
        }
    }

    pub(super) fn stir_column(&mut self, column: [i32; 2]) {
        if !self.stations.keys().any(|station| station.is_furnace()) {
            return;
        }
        let palette = &self.catalog.blocks;
        let furnaces = self
            .world
            .block_data_in(column)
            .filter_map(|(position, _)| {
                let kind = ContainerKind::at(palette, &self.world, position)?;
                Some((kind.station()?, position))
            });
        let furnaces: Vec<(Station, [i32; 3])> = furnaces.collect();
        for (station, position) in furnaces {
            self.stir(station, position);
        }
    }

    #[must_use]
    pub fn furnace(&self, position: [i32; 3]) -> Option<Furnace> {
        let furnace = self.containers.furnace(&self.world, position)?;
        let stored = Heat {
            burn_left: furnace.burn_left,
            burn_total: furnace.burn_total,
            cooked: furnace.cooked,
        };
        let (heat, is_cooking) = self.fires.heat(position, stored, self.ticks);
        Some(Furnace {
            burn_left: heat.burn_left,
            burn_total: heat.burn_total,
            cooked: heat.cooked,
            is_cooking,
            ..furnace
        })
    }

    fn set_furnace(&mut self, position: [i32; 3], furnace: &Furnace) -> bool {
        let containers = &mut self.containers;
        if !containers.set_furnace(&mut self.world, position, furnace) {
            return false;
        }
        self.show_containers();
        self.fires.put_out(position);
        if furnace.burn_left > 0 {
            self.fires.light(position, self.ticks, furnace.is_cooking);
        }
        true
    }

    fn show_heat(&mut self, views: &mut BTreeMap<PlayerId, Vec<GamePacket>>) {
        let (world, fires, now) = (&self.world, &self.fires, self.ticks);
        let shown = self.containers.show_heat(|position| {
            let data = world.block_data(position);
            let stored = data.map(|data| Heat::read(data)).unwrap_or_default();
            fires.heat(position, stored, now).0
        });
        for (viewer, container, heat, last) in shown {
            if let Some(session) = self.members.get(&viewer).and_then(Member::session) {
                let packets = views.entry(viewer).or_default();
                session.show_heat(container, heat, last, packets);
            }
        }
    }

    fn receive(&mut self, id: PlayerId, packet: GamePacket, out: &mut Vec<(PlayerId, LevelEvent)>) {
        match self.ask(id, Attempt::Receive(&packet)) {
            Decision::Allow => {}
            Decision::Refuse(reason) => {
                if let GamePacket::FormResponse(FormResponse { id: form, .. }) = packet {
                    let answer = FormAnswer::Closed;
                    self.answer_form(id, FormResponse { id: form, answer }, out);
                }
                return self.tell_refusal(id, Some(reason), out);
            }
        }
        if let GamePacket::FormResponse(response) = packet {
            self.answer_form(id, response, out);
            return;
        }
        if let GamePacket::Text(text) = packet {
            self.hear(id, text, out);
            return;
        }
        if let GamePacket::CommandRequest(request) = packet {
            self.obey(id, *request, out);
            return;
        }
        if self.answer_dead(id, &packet, out) {
            return;
        }
        if let GamePacket::Emote(emote) = packet {
            return self.show_emote(id, emote, out);
        }
        if let GamePacket::MapInfoRequest(map) = packet {
            self.ask_map(id, map);
            return;
        }
        if let GamePacket::InventoryTransaction(InventoryTransaction::Attack {
            target,
            hotbar_slot,
        }) = packet
        {
            return self.attack(id, target, hotbar_slot, out);
        }
        if let GamePacket::InventoryTransaction(InventoryTransaction::ClickActor {
            target,
            hotbar_slot,
        }) = packet
        {
            return self.click_player(id, target, hotbar_slot);
        }
        let Some(mut member) = self.members.remove(&id) else {
            return;
        };
        member.touched = true;
        let is_operator = self.is_operator(&member);
        match &mut member.state {
            MemberState::Loading | MemberState::Away { .. } => {
                self.members.insert(id, member);
            }
            MemberState::Spawning {
                sequence, actions, ..
            } => {
                let mut next = Vec::new();
                if let Err(err) = sequence.handle(packet, &mut next) {
                    let reason = Disconnect::new(DISCONNECT_BAD_PACKET, &err.to_string());
                    out.push((id, LevelEvent::Kick(reason)));
                    self.members.insert(id, member);
                    self.remove(id, out);
                    return;
                }
                actions.extend(next);
                self.continue_spawn(id, member, out);
            }
            MemberState::Playing(session) => {
                let mut packets = Vec::new();
                let mut scene = Scene {
                    id,
                    profile: &member.profile,
                    is_operator,
                    tick: self.ticks,
                    palette: &self.catalog.blocks,
                    others: &self.members,
                    modules: &mut self.modules,
                    recipes: &self.recipes,
                    stations: &self.stations,
                    has_frames: self.has_frames,
                    refusal: None,
                };
                let outcome = session.handle(
                    &mut self.world,
                    &mut self.containers,
                    &mut self.dropped,
                    &mut scene,
                    packet,
                    &mut packets,
                );
                let refusal = scene.refusal;
                let facts = session.take_facts().into_iter();
                self.facts.extend(facts.map(|fact| News::Of(id, fact)));
                push_packets(id, packets, out);
                for position in outcome.changed {
                    self.record_change(position, Some(id));
                    self.containers.refresh(&mut self.world, position);
                }
                self.show_containers();
                self.effects
                    .extend(outcome.effects.into_iter().map(|effect| (Some(id), effect)));
                member.swung |= outcome.swung;
                self.request_columns(&member);
                self.members.insert(id, member);
                self.tell_refusal(id, refusal, out);
                self.land(id, out);
            }
        }
        self.note_failures();
    }

    fn show_emote(&mut self, id: PlayerId, emote: Emote, out: &mut Vec<(PlayerId, LevelEvent)>) {
        let now = self.ticks;
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let is_early = member
            .emoted_at
            .is_some_and(|last| now < last + TICKS_BETWEEN_EMOTES);
        let is_known = is_emote(&emote.emote);
        if member.session().is_none() || is_early || !is_known {
            return;
        }
        member.emoted_at = Some(now);
        let fact = Fact::Emoted(emote.emote.clone());
        self.facts.push_back(News::Of(id, fact));
        let shown = Emote {
            runtime_id: id,
            ..emote
        };
        self.show_to_viewers(id, &GamePacket::Emote(shown), out);
    }

    #[must_use]
    pub fn open_form(&self, id: PlayerId) -> Option<&FormRequest> {
        self.members.get(&id)?.forms.open()
    }

    fn answer_form(
        &mut self,
        id: PlayerId,
        response: FormResponse,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let mut packets = Vec::new();
        if let Some((form, answer)) = member.forms.answer(response, self.ticks, &mut packets) {
            self.facts
                .push_back(News::Of(id, Fact::Answered(form, answer)));
        }
        push_packets(id, packets, out);
    }

    fn tell_refusal(
        &mut self,
        id: PlayerId,
        refusal: Option<String>,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        let now = self.now_millis();
        let Some(reason) = refusal.filter(|reason| !reason.is_empty()) else {
            return;
        };
        let member = self.members.get_mut(&id);
        if member.is_some_and(|member| member.refusals.admit(now, 1)) {
            self.tell(id, Text::System(reason), out);
        }
    }

    fn note_failures(&mut self) {
        for name in self.modules.take_failures() {
            if self.is_main() {
                self.stop_requested = true;
            } else {
                self.atlas.reports.push(Report::Failed);
            }
            self.journal.push(JournalEntry::ModuleFailed { name });
        }
    }

    fn ask(&mut self, id: PlayerId, attempt: Attempt<'_>) -> Decision {
        let member = self.members.get(&id);
        let Some(member) = member.filter(|_| !self.modules.is_empty()) else {
            return Decision::Allow;
        };
        let Some(session) = member.session() else {
            return Decision::Allow;
        };
        let author = Author {
            id,
            profile: &member.profile,
            session,
            is_operator: self.is_operator(member),
            tick: self.ticks,
            palette: &self.catalog.blocks,
        };
        let mut modules = std::mem::take(&mut self.modules);
        let decision = modules.decide(author, &self.world, attempt);
        self.modules = modules;
        self.note_failures();
        decision
    }

    fn pass_tick(&mut self, out: &mut Vec<(PlayerId, LevelEvent)>) {
        let mut views: BTreeMap<PlayerId, Vec<GamePacket>> = BTreeMap::new();
        let mut relocated = BTreeSet::new();
        self.ticks += 1;
        self.pasted_this_tick = 0;
        self.release_buttons(self.ticks);
        self.tell_refused_requests(out);
        self.note_departures();
        if self.modules.is_empty() {
            self.settling.clear();
        } else {
            self.collect_facts();
            self.report(out);
            self.tell_blocks(out);
            self.with_modules(out, |modules, level, out| modules.ticked(level, out));
        }
        self.tend_beds(out);
        self.tend_paintings();
        self.move_puppets(out);
        self.pass_harm(out);
        self.pass_sickness(out);
        self.tick_replays();
        for (&id, member) in &mut self.members {
            if let MemberState::Playing(session) = &mut member.state {
                let mut packets = Vec::new();
                let chunks = session.pass_tick(&self.world, &mut packets);
                if !chunks.is_empty() {
                    relocated.insert(id);
                }
                if !Self::is_puppet(id) {
                    let chunks = chunks.into_iter();
                    let chunks = chunks.filter_map(|chunk| self.world.packet(chunk));
                    packets.extend(chunks.map(GamePacket::LevelChunk));
                    if !packets.is_empty() {
                        views.insert(id, packets);
                    }
                }
                let mut windows = Vec::new();
                member.forms.retry(self.ticks, &mut windows);
                member.touched |= session.tick_effects(&mut windows);
                session.tick_fire(&self.world, &mut windows);
                session.step_on_terrain(&mut windows);
                session.tick_menu(&mut windows);
                session.check_container(
                    &mut self.world,
                    &mut self.containers,
                    &mut self.dropped,
                    &mut windows,
                );
                session.resend_inventory(&self.containers, &mut windows);
                if !windows.is_empty() {
                    views.entry(id).or_default().extend(windows);
                }
            }
        }
        self.show_containers();
        for (viewer, container, update) in self.containers.take_updates() {
            let session = self.members.get(&viewer).and_then(Member::session);
            if let Some(packet) = session.and_then(|session| session.show_slot(container, update)) {
                views.entry(viewer).or_default().push(packet);
            }
        }
        self.show_heat(&mut views);
        self.tick_cameras(&mut views, out);
        self.show_players(&mut relocated, &mut views);
        let refused = self.tick_items(&relocated, &mut views);
        self.tick_projectiles(&mut views);
        self.tick_falling(&mut views);
        self.show_displays(&relocated, &mut views);
        if self.paintings.has_changed() || !relocated.is_empty() {
            let gone = self.paintings.take_gone();
            show_moving(&mut self.members, &gone, self.paintings.all(), &mut views);
        }
        self.show_gestures(&mut views);
        for id in relocated {
            self.refresh_visibility(id, &mut views);
        }
        self.show_blocks(&mut views);
        self.show_effects(&mut views);
        let playing = |(id, member): (&PlayerId, &Member)| Some((*id, member.session()?.health()));
        let playing: Vec<_> = self.members.iter().filter_map(playing).collect();
        self.scores.show(&playing, &mut views);
        self.show_maps(&mut views);
        self.pass_time(&mut views);
        for (id, packets) in views {
            push_packets(id, packets, out);
        }
        for (id, reason) in refused {
            self.tell_refusal(id, Some(reason), out);
        }
        self.note_failures();
        self.expel_transferred(out);
        self.request_missing_columns();
        self.close_empty_copies();
        self.send_post();
        if self.ticks.is_multiple_of(UNLOAD_INTERVAL_TICKS) {
            self.unload_columns();
        }
        if self.ticks.is_multiple_of(SAVE_INTERVAL_TICKS) {
            self.save_due = true;
        }
    }

    fn tick_items(
        &mut self,
        relocated: &BTreeSet<PlayerId>,
        views: &mut BTreeMap<PlayerId, Vec<GamePacket>>,
    ) -> Vec<(PlayerId, String)> {
        let members = &self.members;
        self.dropped.tick(&self.world, &|chunk| {
            members.values().any(|member| member.has_chunk(chunk))
        });
        let access = self.access.as_ref();
        let mut refused = Vec::new();
        for (&id, member) in &mut self.members {
            if Self::is_puppet(id) {
                continue;
            }
            let MemberState::Playing(session) = &mut member.state else {
                continue;
            };
            let Some(area) = session.pickup_area() else {
                continue;
            };
            let mut packets = Vec::new();
            self.dropped.pick_up(id, area, |stack| {
                if !session.inventory().has_room_for_some(stack) {
                    return 0;
                }
                let author = Author {
                    id,
                    profile: &member.profile,
                    session,
                    is_operator: is_operator(access, &member.profile),
                    tick: self.ticks,
                    palette: &self.catalog.blocks,
                };
                let attempt = Attempt::PickUp(stack);
                match self.modules.decide(author, &self.world, attempt) {
                    Decision::Allow => {
                        let count = session.pick_up(stack, &mut packets);
                        let picked = ItemStack {
                            count,
                            ..stack.clone()
                        };
                        self.facts.push_back(News::Of(id, Fact::PickedUp(picked)));
                        count
                    }
                    Decision::Refuse(reason) => {
                        refused.push((id, reason));
                        0
                    }
                }
            });
            if !packets.is_empty() {
                member.touched = true;
                views.entry(id).or_default().extend(packets);
            }
        }
        let changes = self.dropped.take_changes();
        for (&id, member) in &mut self.members {
            if member.session().is_none() {
                continue;
            }
            let mut packets = Vec::new();
            if relocated.contains(&id) {
                show_items(member, &self.dropped, &mut packets);
            }
            let turns = turns_to_move(member, &changes);
            for change in &changes {
                if let ItemChange::Moved(item) = change
                    && !(item + self.ticks).is_multiple_of(turns)
                    && member.visible_things.contains(item)
                    && self
                        .dropped
                        .get(*item)
                        .is_some_and(|item| !item.is_resting() && member.has_chunk(item.chunk()))
                {
                    continue;
                }
                show_item_change(id, member, &self.dropped, *change, &mut packets);
            }
            if !packets.is_empty() {
                views.entry(id).or_default().extend(packets);
            }
        }
        refused
    }

    fn show_displays(
        &mut self,
        relocated: &BTreeSet<PlayerId>,
        views: &mut BTreeMap<PlayerId, Vec<GamePacket>>,
    ) {
        if self.ticks.is_multiple_of(WATCH_INTERVAL_TICKS) && self.displays.has_watchers() {
            let seen = |(&id, member): (&PlayerId, &Member)| {
                let session = member.session().filter(|session| session.is_alive())?;
                let is_seen = session.game_mode() != GameMode::Spectator && !Self::is_puppet(id);
                is_seen.then(|| (id, session.eye()))
            };
            let players: Vec<_> = self.members.iter().filter_map(seen).collect();
            self.displays.watch(&players);
        }
        let changes = self.displays.take_changes();
        if changes.is_empty() && relocated.is_empty() {
            return;
        }
        let air = self.world.air();
        let shield = self.dropped.shield_runtime_id();
        for (&id, member) in &mut self.members {
            if member.session().is_none() {
                continue;
            }
            let mut packets = Vec::new();
            let mut show = |display, change: DisplayChange| {
                let shown = self.displays.get(display);
                let shown = shown.filter(|shown| {
                    shown.is_for(id) && member.has_chunk(chunk_of(shown.position()))
                });
                if shown.is_none() || change.is_new {
                    hide_thing(member, display, &mut packets);
                }
                let Some(shown) = shown else {
                    return;
                };
                if member.visible_things.insert(display) {
                    packets.extend(shown.appearance(display, air, shield));
                    return;
                }
                packets.extend(change.has_moved.then(|| shown.movement(display)));
                packets.extend(change.is_relabelled.then(|| shown.relabel(display)));
                packets.extend(change.is_resized.then(|| shown.resize(display)));
                packets.extend(change.is_dressed.then(|| shown.dress(display, shield)));
                packets.extend(
                    change
                        .is_armed
                        .then(|| shown.arm(display, shield))
                        .flatten(),
                );
            };
            for (display, change) in &changes {
                show(*display, *change);
            }
            if relocated.contains(&id) {
                for (display, _) in self.displays.iter() {
                    show(display, DisplayChange::default());
                }
            }
            if !packets.is_empty() {
                views.entry(id).or_default().extend(packets);
            }
        }
    }

    #[must_use]
    pub fn blast_exposure(&self, center: [f32; 3], id: PlayerId) -> f32 {
        if !center.iter().all(|axis| axis.is_finite()) {
            return 0.0;
        }
        let Some(body) = self.player(id).and_then(PlaySession::target) else {
            return 0.0;
        };
        let terrain = SolidTerrain {
            world: &self.world,
            blocks: &self.catalog.blocks,
            collision: &self.catalog.collision,
        };
        #[allow(clippy::cast_possible_truncation)]
        {
            exposure(terrain, center.map(f64::from), body) as f32
        }
    }

    fn bodies(&self) -> Vec<Target> {
        let members = self.members.iter();
        let targets = members.filter_map(|(id, member)| {
            let body = member.session()?.target()?;
            Some(Target { id: *id, body })
        });
        targets.collect()
    }

    fn tick_projectiles(&mut self, views: &mut BTreeMap<PlayerId, Vec<GamePacket>>) {
        if self.projectiles.is_empty() {
            return;
        }
        let targets = self.bodies();
        let terrain = SolidTerrain {
            world: &self.world,
            blocks: &self.catalog.blocks,
            collision: &self.catalog.collision,
        };
        let members = &self.members;
        let hidden_from = |id| members.get(&id).map(|member| &member.hidden);
        let impacts = self.projectiles.tick(terrain, &targets, hidden_from);
        self.facts.extend(impacts.into_iter().map(News::Landed));
        let gone = self.projectiles.take_gone();
        for (rocket, flying) in self.projectiles.take_bursts() {
            for (&id, member) in &self.members {
                if member.visible_things.contains(&rocket) {
                    views.entry(id).or_default().extend(flying.burst(rocket));
                }
            }
        }
        show_moving(&mut self.members, &gone, self.projectiles.all(), views);
    }

    fn pass_time(&mut self, views: &mut BTreeMap<PlayerId, Vec<GamePacket>>) {
        if !self.settings.daylight_cycle {
            return;
        }
        self.settings.time = self.settings.time.wrapping_add(1);
        if !self.ticks.is_multiple_of(TIME_INTERVAL_TICKS) {
            return;
        }
        for (&id, member) in &self.members {
            if member.session().is_some() {
                views.entry(id).or_default().push(self.shown_time());
            }
        }
    }

    fn shown_time(&self) -> GamePacket {
        let time = self.settings.time.rem_euclid(LUNAR_CYCLE_TICKS);
        GamePacket::SetTime(i32::try_from(time).unwrap_or_default())
    }

    fn connect_old_blocks(&mut self, [x, z]: [i32; 2]) {
        let beside = |[x, z]: [i32; 2]| {
            [[-1, 0], [1, 0], [0, -1], [0, 1]]
                .map(|[dx, dz]| [x.wrapping_add(dx), z.wrapping_add(dz)])
        };
        for chunk in [[x, z]].into_iter().chain(beside([x, z])) {
            if !beside(chunk)
                .into_iter()
                .all(|chunk| self.world.is_loaded(chunk))
            {
                continue;
            }
            for position in self.world.take_unconnected(chunk) {
                let Some(block) = self.world.block(position) else {
                    continue;
                };
                let SpawnCatalog {
                    blocks, collision, ..
                } = &self.catalog;
                let connected = connected_block(blocks, collision, block, &|face| {
                    self.world.block(neighbour(position, face)?)
                });
                if connected != block && self.world.set(position, connected).is_ok() {
                    self.record_change(position, None);
                }
            }
        }
    }

    fn share_block(&mut self, position: [i32; 3], author: Option<PlayerId>) {
        let changes = self.changes.entry(block_chunk(position));
        let changes = changes.or_insert_with(|| ChunkChanges::Few(BTreeMap::new()));
        match changes {
            ChunkChanges::Few(positions) => {
                positions.insert(position, author);
                if positions.len() > MAX_BLOCK_UPDATES_PER_CHUNK {
                    let is_alone = positions.values().all(|other| *other == author);
                    *changes = ChunkChanges::Many(author.filter(|_| is_alone));
                }
            }
            ChunkChanges::Many(only) => *only = only.filter(|only| Some(*only) == author),
        }
    }

    fn record_change(&mut self, position: [i32; 3], author: Option<PlayerId>) {
        self.dropped.wake(position);
        self.paintings.stir(position);
        self.settling.add(position);
        self.replays.note_block(position);
        self.projectiles.release_at(position);
        if self.containers.furnace(&self.world, position).is_none() {
            self.fires.put_out(position);
        }
        self.share_block(position, author);
        let block = self.world.block(position);
        match block.and_then(|block| pressed_ticks(&self.catalog.blocks, block)) {
            Some(ticks) => {
                self.pressed.entry(position).or_insert(self.ticks + ticks);
            }
            None => {
                self.pressed.remove(&position);
            }
        }
    }

    fn release_buttons(&mut self, now: u64) {
        let due: Vec<[i32; 3]> = self
            .pressed
            .extract_if(.., |_, release| *release <= now)
            .map(|(position, _)| position)
            .collect();
        for position in due {
            let block = self.world.block(position);
            if let Some(released) =
                block.and_then(|block| released_button(&self.catalog.blocks, block))
                && self.world.set(position, released.block).is_ok()
            {
                self.record_change(position, None);
                self.effects.push((
                    None,
                    BlockEffect::Used {
                        position,
                        sound: released.sound,
                        data: released.data,
                    },
                ));
            }
        }
    }

    fn request_missing_columns(&mut self) {
        let members = std::mem::take(&mut self.members);
        for member in members.values() {
            self.request_columns(member);
        }
        self.members = members;
        let kept = self.kept.keys().copied();
        let missing = kept.filter(|column| !self.world.is_loaded(*column));
        let missing: Vec<[i32; 2]> = missing.collect();
        self.request_all(missing);
    }

    fn request_columns(&mut self, member: &Member) {
        self.request_all(member.missing_columns(&self.world, &self.failed_columns));
    }

    fn request_all(&mut self, missing: impl IntoIterator<Item = [i32; 2]>) {
        for position in missing {
            if self.failed_columns.contains(&position) {
                continue;
            }
            if self.loading.len() >= MAX_LOADING_COLUMNS {
                return;
            }
            if self.loading.insert(position) {
                self.requests.push(position);
            }
        }
    }

    fn unload_columns(&mut self) {
        let mut used = BTreeSet::new();
        for member in self.members.values() {
            member.used_columns(&mut used);
        }
        used.extend(self.kept.keys().copied());
        used.extend(self.containers.blocks().map(block_chunk));
        used.extend(self.pressed.keys().copied().map(block_chunk));
        used.extend(self.settling.columns());
        used.extend(self.falling.columns());
        used.extend(self.replays.columns());
        let is_used = |position| used.contains(&block_chunk(position));
        for position in self.fires.pause(&mut self.world, self.ticks, is_used) {
            let kind = ContainerKind::at(&self.catalog.blocks, &self.world, position);
            if let Some(station) = kind.and_then(ContainerKind::station) {
                self.stir(station, position);
            }
        }
        self.dropped.store_unsaved(&mut self.world);
        self.dropped
            .store_chunks(&mut self.world, |chunk| !used.contains(&chunk));
        self.world.unload_unused(&used);
        self.dropped.forget_unloaded(&self.world);
        self.paintings.forget_unloaded(&self.world);
        self.failed_columns
            .retain(|position| used.contains(position));
        let world = &self.world;
        self.fires
            .forget(|position| !world.is_loaded(block_chunk(position)));
    }

    fn show_players(
        &mut self,
        relocated: &mut BTreeSet<PlayerId>,
        views: &mut BTreeMap<PlayerId, Vec<GamePacket>>,
    ) {
        let mut updates = Vec::new();
        for (&id, member) in &mut self.members {
            if !std::mem::take(&mut member.touched) {
                continue;
            }
            let MemberState::Playing(session) = &member.state else {
                continue;
            };
            let swung = std::mem::take(&mut member.swung);
            let current = Appearance::of(session);
            let reappears = std::mem::take(&mut member.reappears);
            if reappears || member.shown.as_ref().map(|shown| shown.view) != Some(current.view) {
                relocated.insert(id);
            }
            if let Some(shown) = &member.shown {
                let mut changes = appearance_updates(id, session, shown, &current, swung);
                if member.name_tag.has_changed || current.look != shown.look {
                    changes.push(GamePacket::SetActorData(SetActorData {
                        runtime_id: id,
                        metadata: player_metadata(member, current.look),
                        tick: 0,
                    }));
                }
                if shown.look.bed.is_some() && current.look.bed.is_none() {
                    changes.push(GamePacket::Animate(Animate {
                        action: ANIMATE_WAKE_UP,
                        runtime_id: id,
                        data: 0,
                    }));
                }
                if !changes.is_empty() {
                    updates.push((id, changes));
                }
            }
            member.shown = Some(current);
            member.name_tag.has_changed = false;
        }
        for (id, changes) in updates {
            for (&viewer, member) in &self.members {
                if member.visible.contains(&id) {
                    views
                        .entry(viewer)
                        .or_default()
                        .extend(changes.iter().cloned());
                }
            }
        }
    }

    fn show_blocks(&mut self, views: &mut BTreeMap<PlayerId, Vec<GamePacket>>) {
        for position in self.falling.take_confirmed() {
            self.share_block(position, None);
        }
        let veiled = self.falling.veiled();
        for turned in self.falling.take_turned() {
            for (&viewer, member) in &self.members {
                if member.visible_things.contains(&turned.actor) {
                    let view = views.entry(viewer).or_default();
                    view.push(GamePacket::UpdateBlockSynced(turned));
                }
            }
        }
        for (chunk, changes) in std::mem::take(&mut self.changes) {
            for (&viewer, member) in &self.members {
                if !member.has_chunk(chunk) {
                    continue;
                }
                let view = views.entry(viewer).or_default();
                match &changes {
                    ChunkChanges::Many(only) if *only == Some(viewer) => {}
                    ChunkChanges::Many(_) => {
                        view.extend(self.world.packet(chunk).map(GamePacket::LevelChunk));
                    }
                    ChunkChanges::Few(positions) => {
                        let unseen = positions.iter();
                        let unseen = unseen.filter(|(_, author)| **author != Some(viewer));
                        view.extend(
                            unseen
                                .flat_map(|(position, _)| block_updates(&self.world, *position))
                                .filter(|packet| !is_veiled(packet, &veiled, member)),
                        );
                    }
                }
            }
        }
    }

    fn show_effects(&mut self, views: &mut BTreeMap<PlayerId, Vec<GamePacket>>) {
        let effects = std::mem::take(&mut self.effects);
        if effects.is_empty() {
            return;
        }
        for (&viewer, member) in &self.members {
            let Some(session) = member.session() else {
                continue;
            };
            let mut seen = effects
                .iter()
                .filter(|(author, effect)| {
                    *author != Some(viewer)
                        && session.chunks().is_sent(block_chunk(effect.position()))
                })
                .take(MAX_BLOCK_EFFECTS_PER_TICK)
                .flat_map(|(_, effect)| effect.packets())
                .peekable();
            if seen.peek().is_some() {
                views.entry(viewer).or_default().extend(seen);
            }
        }
    }

    fn continue_spawn(
        &mut self,
        id: PlayerId,
        mut member: Member,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        let spawned = self.run_spawn(id, &mut member, out);
        self.request_columns(&member);
        self.members.insert(id, member);
        if spawned {
            self.announce(id, true, out);
            self.facts.push_back(News::Of(id, Fact::Joined));
            self.note_arrival(id);
        }
    }

    fn run_spawn(
        &self,
        id: PlayerId,
        member: &mut Member,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) -> bool {
        let mut spawned = false;
        let mut packets = Vec::new();
        while let MemberState::Spawning { actions, sent, .. } = &mut member.state {
            let Some(action) = actions.pop_front() else {
                break;
            };
            match action {
                SpawnAction::Send(packet) => packets.push(packet),
                SpawnAction::SendChunk { x, z } => {
                    let Some(packet) = self.world.packet([x, z]) else {
                        actions.push_front(action);
                        break;
                    };
                    sent.insert([x, z]);
                    packets.push(GamePacket::LevelChunk(packet));
                }
                SpawnAction::Spawned => {
                    let MemberState::Spawning { sequence, .. } = &member.state else {
                        continue;
                    };
                    let mut session = PlaySession::with_record(
                        PlaySettings {
                            runtime_id: id,
                            game_mode: self.settings.game_mode,
                            position: self.settings.position,
                            chunk_radius: sequence.chunk_radius(),
                            max_chunk_radius: self.settings.max_chunk_radius,
                        },
                        &self.catalog,
                        self.starting_record(member),
                    );
                    push_packets(id, std::mem::take(&mut packets), out);
                    out.push((id, LevelEvent::Spawned));
                    let is_operator = self.is_operator(member);
                    session.set_operator(is_operator);
                    session.ask_radius(sequence.later_radius());
                    session.start(&mut packets);
                    let commands = self.command_list(is_operator);
                    if !commands.is_empty() {
                        packets.push(GamePacket::AvailableCommands(commands));
                    }
                    packets.push(self.shown_time());
                    packets.push(camera_presets());
                    packets.extend(self.weather.packets());
                    member.state = MemberState::Playing(Box::new(session));
                    spawned = true;
                }
            }
        }
        push_packets(id, packets, out);
        spawned
    }

    fn announce(&self, id: PlayerId, says_hello: bool, out: &mut Vec<(PlayerId, LevelEvent)>) {
        let Some(newcomer) = self.members.get(&id) else {
            return;
        };
        let entry = list_entry(id, newcomer);
        let mut known = Vec::new();
        for (&other, member) in &self.members {
            if member.session().is_none() {
                continue;
            }
            if other != id {
                let list = PlayerList::Add(vec![entry.clone()]);
                push_packets(other, vec![GamePacket::PlayerList(list)], out);
            }
            let list = PlayerList::Add(vec![list_entry(other, member)]);
            known.push(GamePacket::PlayerList(list));
        }
        push_packets(id, known, out);
        if says_hello && !Self::is_puppet(id) {
            self.tell_joined(&newcomer.profile.name, out);
        }
    }

    fn list_as(
        &mut self,
        id: PlayerId,
        name: Option<String>,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        if member.name_tag.listed == name {
            return;
        }
        member.name_tag.listed = name;
        let entry = list_entry(id, member);
        for (&viewer, member) in &self.members {
            if member.session().is_some() {
                let list = PlayerList::Add(vec![entry.clone()]);
                push_packets(viewer, vec![GamePacket::PlayerList(list)], out);
            }
        }
    }

    fn refresh_visibility(
        &mut self,
        id: PlayerId,
        views: &mut BTreeMap<PlayerId, Vec<GamePacket>>,
    ) {
        let others: Vec<PlayerId> = self
            .members
            .iter()
            .filter(|(other, member)| **other != id && member.session().is_some())
            .map(|(other, _)| *other)
            .collect();
        for other in others {
            self.update_view(id, other, views);
            self.update_view(other, id, views);
        }
    }

    fn update_view(
        &mut self,
        viewer: PlayerId,
        target: PlayerId,
        views: &mut BTreeMap<PlayerId, Vec<GamePacket>>,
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
            && target_session.game_mode() != GameMode::Spectator
            && !self.is_gone(target)
            && !viewer_member.hidden.contains(&target)
            && viewer_member.camera.watched() != Some(target)
            && viewer_member.has_chunk(chunk_of(target_session.position()));
        let sees = viewer_member.visible.contains(&target);
        if should_see == sees {
            return;
        }
        let events = if should_see {
            let mut events = vec![GamePacket::AddPlayer(Box::new(add_player(
                target,
                target_member,
                target_session,
            )))];
            let inventory = target_session.inventory();
            if inventory.armour() != [const { ItemInstance::empty() }; ARMOUR_SLOTS] {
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
            views.entry(viewer).or_default().extend(events);
        }
    }
}

pub fn keep_last_movements(packets: &mut Vec<GamePacket>) {
    let mut seen = BTreeSet::new();
    let mut kept: Vec<bool> = packets
        .iter()
        .rev()
        .map(|packet| match packet {
            GamePacket::MoveActorAbsolute(movement) => seen.insert((movement.runtime_id, false)),
            GamePacket::SetActorMotion(motion) => seen.insert((motion.runtime_id, true)),
            _ => true,
        })
        .collect();
    packets.retain(|_| kept.pop().unwrap_or(true));
}

fn show_items(member: &mut Member, dropped: &DroppedItems, out: &mut Vec<GamePacket>) {
    let hidden: Vec<u64> = member
        .visible_things
        .iter()
        .copied()
        .filter(|id| {
            dropped
                .get(*id)
                .is_some_and(|item| !member.has_chunk(item.chunk()))
        })
        .collect();
    for id in hidden {
        hide_thing(member, id, out);
    }
    let shown: Vec<u64> = dropped
        .in_chunks(|chunk| member.has_chunk(chunk))
        .map(|(id, _)| id)
        .collect();
    for id in shown {
        show_item(member, dropped, id, out);
    }
}

fn show_item(member: &mut Member, dropped: &DroppedItems, id: u64, out: &mut Vec<GamePacket>) {
    if let Some(item) = dropped.get(id)
        && member.visible_things.insert(id)
    {
        out.push(item.appearance(id, dropped.shield_runtime_id()));
    }
}

fn hide_thing(member: &mut Member, id: u64, out: &mut Vec<GamePacket>) {
    if member.visible_things.remove(&id) {
        out.push(GamePacket::RemoveActor(remove_actor(id)));
    }
}

fn turns_to_move(member: &Member, changes: &[ItemChange]) -> u64 {
    if changes.len() <= ITEMS_MOVED_PER_TICK {
        return 1;
    }
    let moved = changes.iter().filter(
        |change| matches!(change, ItemChange::Moved(id) if member.visible_things.contains(id)),
    );
    moved.count().div_ceil(ITEMS_MOVED_PER_TICK).max(1) as u64
}

fn show_item_change(
    viewer: PlayerId,
    member: &mut Member,
    dropped: &DroppedItems,
    change: ItemChange,
    out: &mut Vec<GamePacket>,
) {
    match change {
        ItemChange::Removed(id) => hide_thing(member, id, out),
        ItemChange::Taken { id, taker } => {
            let sees_taker = taker == viewer || member.visible.contains(&taker);
            if sees_taker && member.visible_things.contains(&id) {
                out.push(GamePacket::TakeItemActor(TakeItemActor {
                    item_runtime_id: id,
                    taker_runtime_id: taker,
                }));
            }
            hide_thing(member, id, out);
        }
        ItemChange::Added(id) | ItemChange::Moved(id) | ItemChange::Resized(id) => {
            let Some(item) = dropped.get(id) else {
                return;
            };
            if !member.has_chunk(item.chunk()) {
                hide_thing(member, id, out);
            } else if !member.visible_things.contains(&id) {
                show_item(member, dropped, id, out);
            } else {
                match change {
                    ItemChange::Moved(_) => out.extend(item.movement(id)),
                    ItemChange::Resized(_) => out.push(item.resize(id)),
                    _ => {}
                }
            }
        }
    }
}

fn is_veiled(
    packet: &GamePacket,
    veiled: &BTreeMap<[i32; 3], (u64, u32)>,
    member: &Member,
) -> bool {
    let GamePacket::UpdateBlock(update) = packet else {
        return false;
    };
    veiled.get(&update.position).is_some_and(|(actor, block)| {
        update.layer == 0 && update.block == *block && member.visible_things.contains(actor)
    })
}

fn show_moving<T: Moving>(
    members: &mut BTreeMap<PlayerId, Member>,
    gone: &[u64],
    moving: &BTreeMap<u64, T>,
    views: &mut BTreeMap<PlayerId, Vec<GamePacket>>,
) {
    for (&id, member) in members {
        if member.session().is_none() {
            continue;
        }
        let mut packets = Vec::new();
        for thing in gone {
            hide_thing(member, *thing, &mut packets);
        }
        for (&thing, moving) in moving {
            if !member.has_chunk(chunk_of(moving.position())) {
                hide_thing(member, thing, &mut packets);
            } else if member.visible_things.insert(thing) {
                packets.push(moving.appearance(thing));
                packets.extend(moving.movement(thing).filter(|_| moving.is_new()));
            } else if let Some(packet) = moving.movement(thing) {
                packets.push(packet);
            }
        }
        if !packets.is_empty() {
            views.entry(id).or_default().extend(packets);
        }
    }
}

fn chunk_to_send(action: &SpawnAction) -> Option<[i32; 2]> {
    match action {
        SpawnAction::SendChunk { x, z } => Some([*x, *z]),
        SpawnAction::Send(_) | SpawnAction::Spawned => None,
    }
}

fn missing(
    world: &World,
    failed: &BTreeSet<[i32; 2]>,
    columns: impl Iterator<Item = [i32; 2]>,
) -> Vec<[i32; 2]> {
    columns
        .filter(|position| !world.is_loaded(*position) && !failed.contains(position))
        .take(COLUMNS_LOADED_AHEAD)
        .collect()
}

pub(crate) fn full_name(name: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("{NAMESPACE}{name}")
    }
}

fn is_operator(access: Option<&AccessList>, profile: &PlayerProfile) -> bool {
    let xuid = &profile.xuid;
    !xuid.is_empty() && access.is_some_and(|access| access.operators.contains_key(xuid))
}

#[must_use]
pub fn join_packets(events: Vec<(PlayerId, LevelEvent)>) -> Vec<(PlayerId, LevelEvent)> {
    let mut joined: Vec<(PlayerId, LevelEvent)> = Vec::with_capacity(events.len());
    let mut last: BTreeMap<PlayerId, usize> = BTreeMap::new();
    for (id, event) in events {
        let previous = last.get(&id).and_then(|index| joined.get_mut(*index));
        match (previous, event) {
            (Some((_, LevelEvent::Packets(sent))), LevelEvent::Packets(packets)) => {
                sent.extend(packets);
            }
            (_, event) => {
                last.insert(id, joined.len());
                joined.push((id, event));
            }
        }
    }
    joined
}

fn push_packets(id: PlayerId, packets: Vec<GamePacket>, out: &mut Vec<(PlayerId, LevelEvent)>) {
    if !packets.is_empty() {
        out.push((id, LevelEvent::Packets(packets)));
    }
}

fn is_emote(name: &str) -> bool {
    let is_part = |letter: u8| letter == b'-' || letter.is_ascii_hexdigit();
    name.len() == EMOTE_ID_BYTES && name.bytes().all(is_part)
}

fn compass_packet(position: [f32; 3]) -> GamePacket {
    GamePacket::SetSpawnPosition(position.map(|axis| axis.floor() as i32))
}

fn appearance_updates(
    id: PlayerId,
    session: &PlaySession,
    shown: &Appearance,
    current: &Appearance,
    swung: bool,
) -> Vec<GamePacket> {
    let mut updates = Vec::new();
    if (current.position, current.rotation) != (shown.position, shown.rotation) {
        updates.push(GamePacket::MoveActorAbsolute(movement(id, session)));
    }
    if swung {
        updates.push(GamePacket::Animate(Animate {
            action: ANIMATE_SWING_ARM,
            runtime_id: id,
            data: 0,
        }));
    }
    if current.held != shown.held {
        updates.push(GamePacket::HeldItemUpdate(Box::new(held_update(
            id, session,
        ))));
    }
    if current.armour != shown.armour {
        updates.push(armour_update(id, session));
    }
    if current.offhand != shown.offhand {
        updates.push(offhand_update(id, session));
    }
    updates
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
pub(crate) fn chunk_of(position: [f32; 3]) -> [i32; 2] {
    let block = |axis: f32| axis.floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32;
    [block(position[0]) >> 4, block(position[2]) >> 4]
}

fn list_entry(id: PlayerId, member: &Member) -> PlayerListEntry {
    let profile = &member.profile;
    let listed = member.name_tag.listed.as_ref();
    PlayerListEntry {
        uuid: profile.uuid,
        unique_id: unique_id(id),
        name: listed.unwrap_or(&profile.name).clone(),
        xuid: profile.xuid.clone(),
        play_fab_id: profile.play_fab_id.clone(),
        skin: Arc::clone(&profile.skin),
    }
}

fn eyes([x, y, z]: [f32; 3]) -> [f32; 3] {
    [x, y + PLAYER_EYE_HEIGHT, z]
}

fn movement(id: PlayerId, session: &PlaySession) -> MoveActorAbsolute {
    MoveActorAbsolute {
        runtime_id: id,
        flags: 0,
        position: eyes(session.position()),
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

fn shown(mut item: ItemInstance) -> ItemInstance {
    without_damage(&mut item.stack);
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

fn player_metadata(member: &Member, look: Look) -> ActorMetadata {
    let name = member.name_tag();
    let below = &member.name_tag.below;
    let mut metadata = ActorMetadata::default();
    metadata
        .0
        .insert(METADATA_FLAGS_TWO, MetadataValue::Long(0));
    for flag in [
        ACTOR_FLAG_HAS_GRAVITY,
        ACTOR_FLAG_CLIMB,
        ACTOR_FLAG_BREATHING,
    ] {
        metadata.set_flag(flag);
    }
    if !look.is_invisible {
        metadata.set_flag(ACTOR_FLAG_SHOW_NAME);
        metadata.set_flag(ACTOR_FLAG_ALWAYS_SHOW_NAME);
    }
    for flag in actor_flags(look.pose, look.is_invisible) {
        metadata.set_flag(flag);
    }
    metadata.0.extend([
        (METADATA_NAME, MetadataValue::String(name.to_owned())),
        (
            METADATA_ALWAYS_SHOW_NAME,
            MetadataValue::Byte(u8::from(!look.is_invisible)),
        ),
        (
            METADATA_VISIBLE_EFFECTS,
            MetadataValue::Long(look.shown_effects),
        ),
        (METADATA_AIR_SUPPLY, MetadataValue::Short(MAX_AIR_SUPPLY)),
        player_flags(look.bed),
        (
            METADATA_MAX_AIR_SUPPLY,
            MetadataValue::Short(MAX_AIR_SUPPLY),
        ),
        (
            METADATA_WIDTH,
            MetadataValue::Float(PLAYER_HALF_WIDTH * 2.0),
        ),
        (METADATA_HEIGHT, MetadataValue::Float(look.pose.height())),
    ]);
    metadata.0.extend(look.bed.map(bed_position));
    if member.name_tag.has_changed || !below.is_empty() {
        let below = MetadataValue::String(below.clone());
        metadata.0.insert(METADATA_TEXT_BELOW_NAME, below);
    }
    metadata
}

fn add_player(id: PlayerId, member: &Member, session: &PlaySession) -> AddPlayer {
    let [pitch, yaw, head_yaw] = session.rotation();
    let held = held_update(id, session);
    AddPlayer {
        uuid: member.profile.uuid,
        name: member.profile.name.clone(),
        runtime_id: id,
        position: session.position(),
        pitch,
        yaw,
        head_yaw,
        held: held.item,
        shield_runtime_id: held.shield_runtime_id,
        game_mode: session.game_mode(),
        metadata: player_metadata(member, Look::of(session)),
        abilities: session.abilities(),
    }
}

const fn block_chunk(position: [i32; 3]) -> [i32; 2] {
    let [x, _, z] = position;
    [x >> 4, z >> 4]
}
