use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use xo_config::WorldName;
use xo_nbt::NbtTag;
use xo_protocol::{
    ABILITY_ALL, ABILITY_ATTACK_MOBS, ABILITY_ATTACK_PLAYERS, ABILITY_BUILD,
    ABILITY_DOORS_AND_SWITCHES, ABILITY_FLYING, ABILITY_INSTANT_BUILD, ABILITY_INVULNERABLE,
    ABILITY_LAYER_BASE, ABILITY_MAY_FLY, ABILITY_MINE, ABILITY_NO_CLIP, ABILITY_OPEN_CONTAINERS,
    ABILITY_OPERATOR_COMMANDS, ABILITY_TELEPORT, ACTOR_FLAG_BREATHING, ACTOR_FLAG_CLIMB,
    ACTOR_FLAG_CRAWLING, ACTOR_FLAG_GLIDING, ACTOR_FLAG_HAS_GRAVITY, ACTOR_FLAG_IMMOBILE,
    ACTOR_FLAG_INVISIBLE, ACTOR_FLAG_ON_FIRE, ACTOR_FLAG_SNEAKING, ACTOR_FLAG_SPRINTING,
    ACTOR_FLAG_SWIMMING, ACTOR_FLAG_USING_ITEM, ANIMATE_WAKE_UP, ATTRIBUTE_MOVEMENT, AbilityLayer,
    ActorMetadata, Animate, ArmourTable, Attribute, BASE_FLY_SPEED, BASE_VERTICAL_FLY_SPEED,
    BASE_WALK_SPEED, BLOCK_ACTION_ABORT_BREAK, BLOCK_ACTION_CONTINUE_DESTROY,
    BLOCK_ACTION_PREDICT_DESTROY, BLOCK_ACTION_START_BREAK, BLOCK_ACTION_STOP_BREAK,
    BLOCK_EVENT_LID, BlockAction, BlockActorData, BlockEvent, BlockPalette, COMMAND_PERMISSION_ANY,
    COMMAND_PERMISSION_GAME_DIRECTORS, CONTAINER_TYPE_CHEST, CONTAINER_TYPE_INVENTORY,
    ChunkRadiusUpdated, CollisionBox, CollisionShapes, ContainerClose, ContainerOpen, EffectChange,
    EnchantOption, Enchantment, GameMode, GamePacket, HeldItemUpdate, HudElement,
    INPUT_MISSED_SWING, INPUT_START_CRAWLING, INPUT_START_FLYING, INPUT_START_GLIDING,
    INPUT_START_JUMPING, INPUT_START_SNEAKING, INPUT_START_SPRINTING, INPUT_START_SWIMMING,
    INPUT_STOP_CRAWLING, INPUT_STOP_FLYING, INPUT_STOP_GLIDING, INPUT_STOP_SNEAKING,
    INPUT_STOP_SPRINTING, INPUT_STOP_SWIMMING, INTERACT_OPEN_INVENTORY, InventoryContent,
    InventorySlot, InventoryTransaction, ItemCooldown, ItemDrop, ItemEntry, ItemInstance,
    ItemStack, METADATA_AIR_SUPPLY, METADATA_BED_POSITION, METADATA_FLAGS_TWO, METADATA_HEIGHT,
    METADATA_MAX_AIR_SUPPLY, METADATA_PLAYER_FLAGS, METADATA_WIDTH, MOVE_MODE_RESET, MetadataValue,
    MiningTable, MovePlayer, NetworkChunkPublisherUpdate, OpenSign, PERMISSION_MEMBER,
    PERMISSION_OPERATOR, PLAYER_ACTION_STOP_SLEEPING, PLAYER_EYE_HEIGHT, PLAYER_FLAG_SLEEPING,
    PlayerAuthInput, RequestChunkRadius, SOUND_HIT, SOUND_PLACE, SOUND_TOOL_BREAK,
    SPAWN_CHUNK_RADIUS, SetActorData, SetActorMotion, SetHud, SpawnCatalog, StackAction,
    StackOutcome, StackRequest, StackResponse, TRIGGER_SIMULATION_TICK, ToolKind,
    UPDATE_BLOCK_NETWORK, USE_ITEM_BREAK_BLOCK, USE_ITEM_CLICK_AIR, USE_ITEM_CLICK_BLOCK,
    UpdateAbilities, UpdateAttributes, UpdateBlock, UseItem, WORLD_EVENT_DESTROY_BLOCK,
    WORLD_EVENT_FRAME_EMPTIED, WORLD_EVENT_FRAME_FILLED, WORLD_EVENT_FRAME_TURNED,
    WORLD_EVENT_HIT_BLOCK, WORLD_EVENT_START_CRACKS, WORLD_EVENT_STOP_CRACKS,
    WORLD_EVENT_UPDATE_CRACKS, WorldEvent, WorldSound, clamp_chunk_radius,
};
use xo_world::{World, column_position, visible_block_data};

use crate::attempt::{Attempt, BlockBreak, BlockPlacement, Surroundings};
use crate::bed::{BED, Bedroom, bed_data, head_of_bed, lying_on};
use crate::block_drops::{Harvest, drops_of, picked_item, with_design};
use crate::chest_menu::ChestContent;
use crate::chunks::ChunkView;
use crate::combat::{Cause, POISON, WITHER, blunted, warded};
use crate::connection::connected_block;
use crate::consumable::{EARLIEST_TICKS, consumable, is_releasable, needs_hunger};
use crate::container::{
    ContainerKind, Containers, box_data, holds_items, is_marked, join_chest, name_container,
    new_block_data, partner, separate_chest, skull_data,
};
use crate::dropped_item::{Body, DROPPED_ITEM_SIZE, DroppedItems, Terrain};
use crate::effect::{ActiveEffect, Effect, Effects, LONGEST_EFFECT_TICKS, effect_packet};
use crate::experience::Experience;
use crate::fact::{Click, Fact};
use crate::fall::{Fall, is_held, softness};
use crate::frame::{framed, framed_stack, is_frame, showing, turned, with_framed};
use crate::furnace::Heat;
use crate::health::{DEFAULT_MAX_HEALTH, Health};
use crate::hit::Strike;
use crate::hunger::{FULL_FOOD, Hunger};
use crate::interaction::{is_berry_bush, is_other_half, opened_like, used_block};
use crate::inventory::{ARMOUR_SLOTS, GRID_SLOTS, InventoryItems, ItemPlace, PlayerInventory};
use crate::level::chunk_of;
use crate::menu_window::{MenuWindow, clicked_slot};
use crate::mining::{
    Dig, Digging, MiningConditions, Prediction, Target, blows_of_fighting, blows_of_mining,
    efficiency, has_aqua_affinity, progress_per_tick, vanishes, wear, wear_of_armour, wear_of_tool,
};
use crate::placement::Direction;
use crate::placement::{
    Placing, are_halves, completed_slab, hinged_door, is_door, is_replaceable, is_skull, is_water,
    merged_slab, oriented_block, other_half_of_bed, stacked_snow, upper_half,
};
use crate::record::{Home, PlayerRecord};
use crate::screen::{BossBar, Screen, Sidebar};
use crate::sign::{faces_front, is_sign, is_waxed, sign_block, with_text, written_text};
use crate::station::{Craftwork, EnchantOffer, MAX_ENCHANT_OFFERS, Offers, PlayerBench, Station};
use crate::stored_item::item_named;
use crate::stored_item::write_item;
use crate::support::holds_bed;
use crate::support::{attached_block, is_supported};

pub const WINDOW_INVENTORY: u32 = 0;
pub const WINDOW_OFFHAND: u32 = 119;
pub const WINDOW_ARMOUR: u32 = 120;
pub const WINDOW_INTERFACE: u32 = 124;
pub const INTERFACE_SLOTS: usize = 54;
pub const TICKS_BETWEEN_RADIUS_CHANGES: u32 = 20;
pub const MAX_REACH: f32 = 12.0;
pub const MAX_SURVIVAL_REACH: f32 = 7.0;
pub const PLAYER_HALF_WIDTH: f32 = 0.3;
pub const PLAYER_HEIGHT: f32 = 1.8;
pub const SNEAKING_HEIGHT: f32 = 1.49;
pub const LOW_POSE_HEIGHT: f32 = 0.6;
pub const MAX_MOVE_DISTANCE: f32 = 15.0;
const ELYTRA: &str = "minecraft:elytra";
pub const MOVE_BLOCKS_PER_TICK: f32 = 6.0;
pub const MAX_SAVED_MOVE_BLOCKS: f32 = 200.0;
pub const RESYNC_DISTANCE: f32 = 1.0;
const FROZEN_DISTANCE: f32 = 1.0;
pub const INPUTS_BEFORE_ANOTHER_CORRECTION: u8 = 60;
pub const MAX_AIR_SUPPLY: i16 = 300;
pub const FULL_AIR: u16 = MAX_AIR_SUPPLY.unsigned_abs();
const AIR_PER_BUBBLE: u16 = 30;
const TICKS_BETWEEN_BURNS: u32 = 20;
const PUT_OUT_PER_LEVEL: f32 = 0.15;
pub const TICKS_BETWEEN_USES: u8 = 2;
pub const MAX_CLICK_DRIFT: f32 = 1.0;
pub const REMEMBERED_POSITIONS: usize = 10;
const DAMAGE_PER_ARMOUR_BLOW: f32 = 4.0;
const HEALED_BY_REGENERATION: f32 = 1.0;
const CAKE: &str = "minecraft:cake";
const JUMP_RISE: f32 = 0.5;
const JUMP_RISE_PER_LEVEL: f32 = 0.1;
const HURT_BY_SICKNESS: f32 = 1.0;
const LEFT_BY_POISON: f32 = 1.0;
const WINDOW_NOT_OPENED: u8 = 0xff;
const MAX_WINDOW: u8 = 99;
const THROW_HEIGHT: f32 = 1.3;
const PICKUP_MARGIN: f32 = 1.0;
const PICKUP_MARGIN_UP: f32 = 0.5;
const BODY_MARGIN: f32 = 1e-4;
const FACE_UP: u8 = 1;
const PREDICTED_SUCCESS: u8 = 1;
const EYE_HEIGHT_RATIO: f32 = PLAYER_EYE_HEIGHT / PLAYER_HEIGHT;
const STACK_REQUESTS_PER_TICK: u16 = 8;
const MAX_SAVED_STACK_REQUESTS: u16 = 128;
const SMALLEST_FALL: f32 = 0.5;
const BONE_MEAL: &str = "minecraft:bone_meal";
const WHOLE_BLOCK_CRACKED: f64 = 65_535.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaySettings {
    pub runtime_id: u64,
    pub game_mode: GameMode,
    pub position: [f32; 3],
    pub chunk_radius: i32,
    pub max_chunk_radius: i32,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Pose {
    pub sneaking: bool,
    pub sprinting: bool,
    pub swimming: bool,
    pub gliding: bool,
    pub crawling: bool,
    pub using_item: bool,
    pub burning: bool,
}

impl Pose {
    #[must_use]
    pub fn height(self) -> f32 {
        if self.swimming || self.gliding || self.crawling {
            LOW_POSE_HEIGHT
        } else if self.sneaking {
            SNEAKING_HEIGHT
        } else {
            PLAYER_HEIGHT
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlockEffect {
    Placed {
        position: [i32; 3],
        block: u32,
    },
    Broken {
        position: [i32; 3],
        block: u32,
    },
    Used {
        position: [i32; 3],
        sound: &'static str,
        data: i32,
    },
    Lid {
        position: [i32; 3],
        is_open: bool,
    },
    Cracking {
        position: [i32; 3],
        progress_per_tick: f64,
        is_start: bool,
    },
    Mended {
        position: [i32; 3],
    },
    Hit {
        position: [i32; 3],
        block: u32,
        face: u8,
    },
    Framed {
        position: [i32; 3],
        event: i32,
    },
}

impl BlockEffect {
    #[must_use]
    pub const fn position(self) -> [i32; 3] {
        match self {
            Self::Placed { position, .. }
            | Self::Broken { position, .. }
            | Self::Used { position, .. }
            | Self::Lid { position, .. }
            | Self::Cracking { position, .. }
            | Self::Mended { position }
            | Self::Framed { position, .. }
            | Self::Hit { position, .. } => position,
        }
    }

    #[must_use]
    pub fn packets_for_author(self) -> Vec<GamePacket> {
        let mut packets = self.packets();
        if matches!(self, Self::Hit { .. }) {
            packets.retain(|packet| matches!(packet, GamePacket::WorldSound(_)));
        }
        packets
    }

    #[must_use]
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    pub fn packets(self) -> Vec<GamePacket> {
        let packet = match self {
            Self::Placed { position, block } => GamePacket::WorldSound(WorldSound {
                sound: SOUND_PLACE,
                position: position.map(|axis| axis as f32),
                data: block.cast_signed(),
                is_from_player: false,
            }),
            Self::Broken { position, block } => GamePacket::WorldEvent(WorldEvent {
                event: WORLD_EVENT_DESTROY_BLOCK,
                position: position.map(|axis| axis as f32 + 0.5),
                data: block.cast_signed(),
            }),
            Self::Used {
                position,
                sound,
                data,
            } => GamePacket::WorldSound(WorldSound {
                sound,
                position: position.map(|axis| axis as f32 + 0.5),
                data,
                is_from_player: false,
            }),
            Self::Lid { position, is_open } => GamePacket::BlockEvent(BlockEvent {
                position,
                event: BLOCK_EVENT_LID,
                data: i32::from(is_open),
            }),
            Self::Cracking {
                position,
                progress_per_tick,
                is_start,
            } => GamePacket::WorldEvent(WorldEvent {
                event: if is_start {
                    WORLD_EVENT_START_CRACKS
                } else {
                    WORLD_EVENT_UPDATE_CRACKS
                },
                position: position.map(|axis| axis as f32),
                data: (WHOLE_BLOCK_CRACKED * progress_per_tick) as i32,
            }),
            Self::Mended { position } => GamePacket::WorldEvent(WorldEvent {
                event: WORLD_EVENT_STOP_CRACKS,
                position: position.map(|axis| axis as f32),
                data: 0,
            }),
            Self::Framed { position, event } => GamePacket::WorldEvent(WorldEvent {
                event,
                position: position.map(|axis| axis as f32 + 0.5),
                data: 0,
            }),
            Self::Hit {
                position,
                block,
                face,
            } => {
                let position = position.map(|axis| axis as f32);
                let data = block.cast_signed();
                let sound = GamePacket::WorldSound(WorldSound {
                    sound: SOUND_HIT,
                    position,
                    data,
                    is_from_player: false,
                });
                let particles = WORLD_EVENT_HIT_BLOCK.get(usize::from(face)).map(|event| {
                    GamePacket::WorldEvent(WorldEvent {
                        event: *event,
                        position,
                        data,
                    })
                });
                return [Some(sound), particles].into_iter().flatten().collect();
            }
        };
        vec![packet]
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayOutcome {
    pub changed: Vec<[i32; 3]>,
    pub effects: Vec<BlockEffect>,
    pub swung: bool,
}

#[derive(Clone, Copy, Debug)]
struct OpenWindow {
    container: [i32; 3],
    window: u8,
    station: Option<Station>,
}

impl OpenWindow {
    fn bench(&self) -> Option<Station> {
        self.station.filter(|station| !station.is_furnace())
    }

    fn kind(&self) -> u8 {
        self.station
            .map_or(CONTAINER_TYPE_CHEST, Station::window_type)
    }
}

#[derive(Debug)]
pub struct PlaySession {
    runtime_id: u64,
    game_mode: GameMode,
    default_mode: GameMode,
    is_operator: bool,
    position: [f32; 3],
    rotation: [f32; 3],
    resync: Option<[f32; 3]>,
    ignored_inputs: u8,
    awaits_terrain: bool,
    frozen_at: Option<[f32; 3]>,
    flying: bool,
    pose: Pose,
    swung: bool,
    max_chunk_radius: i32,
    asked_radius: Option<RequestChunkRadius>,
    ticks_to_radius: u32,
    move_blocks: f32,
    elytra: Option<i32>,
    blocks: Arc<BlockPalette>,
    collision: Arc<CollisionShapes>,
    inventory: PlayerInventory,
    inventory_open: bool,
    inventory_outdated: bool,
    container: Option<OpenWindow>,
    laid: Option<[ItemInstance; GRID_SLOTS]>,
    offers: Offers,
    last_window: u8,
    chunks: ChunkView,
    chunk_allowance: usize,
    changed: Vec<[i32; 3]>,
    effects: Vec<BlockEffect>,
    last_use: Option<([i32; 3], u8)>,
    items: Arc<[ItemEntry]>,
    written_sign: Option<OpenSign>,
    set_aside: Vec<NbtTag>,
    mining: Arc<MiningTable>,
    digging: Digging,
    fallen: Vec<([i32; 3], u32)>,
    spilled: Vec<([i32; 3], ItemStack)>,
    catalog: SpawnCatalog,
    predicted_damage: Option<(u8, i32)>,
    worn: Option<(u8, i32)>,
    facts: Vec<Fact>,
    last_click: u8,
    is_click_refused: bool,
    last_actor_click: u8,
    using: Option<(i32, u8)>,
    cooldowns: BTreeMap<i32, (String, u32)>,
    hunger: Hunger,
    keeps_hunger: bool,
    is_hunger_paused: bool,
    stack_requests: u16,
    burning: bool,
    fire_ticks: u32,
    air: u16,
    experience: Experience,
    shown_experience: Experience,
    hidden_hud: BTreeSet<HudElement>,
    is_flight_allowed: bool,
    walk_speed: f32,
    fly_speed: f32,
    screen: Screen,
    menu: Option<MenuWindow>,
    armour: Arc<ArmourTable>,
    health: Health,
    active: Effects,
    fall: Fall,
    landing: Option<f32>,
    trail: VecDeque<[f32; 3]>,
    last_strike: Option<u64>,
    respawn_point: Option<[f32; 3]>,
    home: Option<Home>,
    bed: Option<[i32; 3]>,
    returns_to_bed: bool,
    respawn_place: [f32; 3],
    sees_death_screen: bool,
}

impl PlaySession {
    #[must_use]
    pub fn new(settings: PlaySettings, catalog: &SpawnCatalog) -> Self {
        let mut session = Self {
            runtime_id: settings.runtime_id,
            game_mode: settings.game_mode,
            default_mode: settings.game_mode,
            is_operator: false,
            position: settings.position,
            rotation: [0.0; 3],
            resync: None,
            ignored_inputs: 0,
            awaits_terrain: false,
            frozen_at: None,
            flying: false,
            pose: Pose::default(),
            swung: false,
            max_chunk_radius: settings.max_chunk_radius,
            asked_radius: None,
            ticks_to_radius: 0,
            move_blocks: MAX_SAVED_MOVE_BLOCKS,
            elytra: item_named(ELYTRA, catalog).map(|item| item.network_id),
            blocks: Arc::clone(&catalog.blocks),
            collision: Arc::clone(&catalog.collision),
            inventory: PlayerInventory::new(catalog, settings.game_mode),
            inventory_open: false,
            inventory_outdated: false,
            container: None,
            laid: None,
            offers: Offers::default(),
            last_window: 0,
            chunks: ChunkView::new([0, 0], 0, 0),
            chunk_allowance: usize::MAX,
            changed: Vec::new(),
            effects: Vec::new(),
            last_use: None,
            items: Arc::clone(&catalog.items),
            written_sign: None,
            set_aside: Vec::new(),
            mining: Arc::clone(&catalog.mining),
            digging: Digging::new(),
            fallen: Vec::new(),
            spilled: Vec::new(),
            catalog: catalog.clone(),
            predicted_damage: None,
            worn: None,
            facts: Vec::new(),
            last_click: 0,
            is_click_refused: false,
            last_actor_click: 0,
            using: None,
            cooldowns: BTreeMap::new(),
            hunger: Hunger::default(),
            keeps_hunger: false,
            is_hunger_paused: false,
            stack_requests: MAX_SAVED_STACK_REQUESTS,
            burning: false,
            fire_ticks: 0,
            air: FULL_AIR,
            experience: Experience::default(),
            shown_experience: Experience::default(),
            hidden_hud: BTreeSet::new(),
            is_flight_allowed: false,
            walk_speed: BASE_WALK_SPEED,
            fly_speed: BASE_FLY_SPEED,
            screen: Screen::default(),
            menu: None,
            armour: Arc::clone(&catalog.armour),
            health: Health::new(None, None),
            active: Effects::default(),
            fall: Fall::from(settings.position[1]),
            landing: None,
            trail: VecDeque::new(),
            last_strike: None,
            respawn_point: None,
            home: None,
            bed: None,
            returns_to_bed: false,
            respawn_place: settings.position,
            sees_death_screen: false,
        };
        session.chunks = ChunkView::new(
            session.chunk_position(),
            settings.chunk_radius,
            SPAWN_CHUNK_RADIUS,
        );
        session
    }

    #[must_use]
    pub fn with_record(
        settings: PlaySettings,
        catalog: &SpawnCatalog,
        record: PlayerRecord,
    ) -> Self {
        let position = record.position;
        let mut session = Self::new(
            PlaySettings {
                position,
                ..settings
            },
            catalog,
        );
        session.rotation = record.rotation;
        session.health = Health::new(record.health, record.max_health);
        session.active = Effects::with(&record.effects);
        session
            .health
            .absorb_up_to(record.absorption.unwrap_or(0.0));
        session.keeps_hunger = record.hunger.is_some();
        session.hunger = record.hunger.unwrap_or_default().bounded();
        session.experience = record.experience.unwrap_or_default().bounded();
        session.shown_experience = session.experience;
        session.set_aside = record.set_aside;
        session.home = record.home;
        let grid = &record.items.grid;
        session.inventory_outdated =
            record.items.cursor.is_some() || grid.iter().any(Option::is_some);
        session.game_mode = record.game_mode.unwrap_or(settings.game_mode);
        session.flying = session.game_mode == GameMode::Spectator;
        session.inventory = PlayerInventory::with_items(catalog, session.game_mode, record.items);
        session
    }

    #[must_use]
    pub fn record(&self) -> PlayerRecord {
        let (health, max) = (self.health.value(), self.health.max());
        PlayerRecord {
            world: None,
            position: if self.is_alive() {
                self.position
            } else {
                self.respawn_place
            },
            health: (self.is_alive() && health < max).then_some(health),
            effects: self.active.iter().collect(),
            hunger: (self.keeps_hunger && self.is_alive()).then_some(self.hunger),
            experience: Some(self.experience).filter(|held| *held != Experience::default()),
            max_health: (max != DEFAULT_MAX_HEALTH).then_some(max),
            absorption: Some(self.health.absorption()).filter(|absorption| *absorption > 0.0),
            rotation: self.rotation,
            items: self.inventory.items(),
            set_aside: self.set_aside.clone(),
            home: self.home.clone(),
            game_mode: (self.game_mode != self.default_mode).then_some(self.game_mode),
        }
    }

    #[must_use]
    pub fn health(&self) -> f32 {
        self.health.value()
    }

    #[must_use]
    pub fn absorption(&self) -> f32 {
        self.health.absorption()
    }

    #[must_use]
    pub fn max_health(&self) -> f32 {
        self.health.max()
    }

    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.health.died_at().is_none()
    }

    #[must_use]
    pub fn fallen_distance(&self) -> f32 {
        self.fall.distance()
    }

    pub(crate) fn lift(&mut self) {
        self.fall = Fall::lifted_from(self.position[1]);
    }

    pub(crate) fn vitals(&self) -> &Health {
        &self.health
    }

    pub(crate) fn vitals_mut(&mut self) -> &mut Health {
        &mut self.health
    }

    pub(crate) fn is_vulnerable(&self) -> bool {
        self.is_alive() && !self.is_invulnerable()
    }

    pub(crate) fn health_attribute(&self) -> GamePacket {
        self.attributes(self.health.attributes().into())
    }

    pub(crate) fn heal(&mut self, amount: f32, out: &mut Vec<GamePacket>) {
        if self.health.heal(amount) {
            out.push(self.health_attribute());
        }
    }

    pub(crate) fn set_max_health(&mut self, max: f32, out: &mut Vec<GamePacket>) {
        if max.is_finite() {
            self.health.set_max(max);
            out.push(self.health_attribute());
        }
    }

    pub(crate) fn restore_health(&mut self, record: &PlayerRecord, out: &mut Vec<GamePacket>) {
        self.health = Health::new(record.health, record.max_health);
        self.clear_effects(out);
        for active in &record.effects {
            self.add_effect(*active, out);
        }
        self.health.absorb_up_to(record.absorption.unwrap_or(0.0));
        out.push(self.health_attribute());
    }

    #[must_use]
    pub fn effect_level(&self, effect: Effect) -> u8 {
        let mut effects = self.active.iter();
        effects
            .find(|active| active.effect == effect)
            .map_or(0, |active| active.level)
    }

    #[must_use]
    pub fn effect(&self, effect: Effect) -> Option<ActiveEffect> {
        self.active.get(effect)
    }

    pub(crate) fn sickness(&self) -> Option<(f32, Cause)> {
        let (amount, cause) = if self.active.withers_now() {
            (HURT_BY_SICKNESS, WITHER)
        } else if self.active.poisons_now() {
            let spare = self.health.value() - LEFT_BY_POISON;
            (HURT_BY_SICKNESS.min(spare), POISON)
        } else {
            return None;
        };
        let amount = amount * self.active.resistance_factor();
        (amount > 0.0).then_some((amount, cause))
    }

    pub(crate) fn shown_effects(&self) -> i64 {
        self.active.shown()
    }

    pub(crate) fn is_invisible(&self) -> bool {
        self.active.has(Effect::Invisibility)
    }

    pub(crate) fn add_effect(&mut self, active: ActiveEffect, out: &mut Vec<GamePacket>) {
        if active.level == 0 || active.ticks == 0 {
            return self.remove_effect(active.effect, out);
        }
        let active = ActiveEffect {
            ticks: active.ticks.min(LONGEST_EFFECT_TICKS),
            ..active
        };
        let change = self.active.add(active);
        if active.effect == Effect::Absorption {
            self.health.absorb_for(active.level);
        }
        out.push(effect_packet(self.runtime_id, change, active));
        self.follow_effect(active.effect, out);
    }

    pub(crate) fn remove_effect(&mut self, effect: Effect, out: &mut Vec<GamePacket>) {
        if self.active.remove(effect) {
            let over = ActiveEffect {
                effect,
                level: 1,
                ticks: 0,
            };
            out.push(effect_packet(self.runtime_id, EffectChange::Removed, over));
            if effect == Effect::Absorption {
                self.health.absorb_up_to(0.0);
            }
            self.follow_effect(effect, out);
        }
    }

    pub(crate) fn end_spent_absorption(&mut self, out: &mut Vec<GamePacket>) {
        if self.health.absorption() <= 0.0 {
            self.remove_effect(Effect::Absorption, out);
        }
    }

    pub(crate) fn has_effect(&self, effect: Effect) -> bool {
        self.active.has(effect)
    }

    pub(crate) fn clear_effects(&mut self, out: &mut Vec<GamePacket>) {
        for effect in Effect::ALL {
            self.remove_effect(effect, out);
        }
    }

    fn follow_effect(&self, effect: Effect, out: &mut Vec<GamePacket>) {
        match effect {
            Effect::Speed | Effect::Slowness => {
                out.push(self.attributes(vec![self.speed_attribute()]));
            }
            Effect::Absorption => out.push(self.health_attribute()),
            Effect::Invisibility => out.push(GamePacket::SetActorData(self.actor_data())),
            _ => {}
        }
    }

    pub(crate) fn tick_effects(&mut self, out: &mut Vec<GamePacket>) -> bool {
        if self.active.heals_now() {
            self.heal(HEALED_BY_REGENERATION, out);
        }
        let over = self.active.pass_tick();
        for effect in &over {
            self.remove_effect(*effect, out);
        }
        !over.is_empty()
    }

    pub(crate) fn push(&self, velocity: [f32; 3], out: &mut Vec<GamePacket>) {
        if velocity.iter().all(|axis| axis.is_finite()) {
            out.push(GamePacket::SetActorMotion(SetActorMotion {
                runtime_id: self.runtime_id,
                velocity,
            }));
        }
    }

    #[must_use]
    pub fn resist(&self, amount: f32, cause: Cause) -> f32 {
        let armour = self.inventory.armour();
        let pieces = armour.iter().map(|piece| &piece.stack);
        self.ward(blunted(amount, cause, pieces, &self.armour), cause)
    }

    pub(crate) fn ward(&self, amount: f32, cause: Cause) -> f32 {
        let armour = self.inventory.armour();
        let pieces = armour.iter().map(|piece| &piece.stack);
        let resistance = if cause.is_resisted() {
            self.active.resistance_factor()
        } else {
            1.0
        };
        warded(amount, cause, pieces, &self.armour) * resistance
    }

    pub(crate) fn respawn_point(&self) -> Option<[f32; 3]> {
        self.respawn_point
    }

    pub(crate) fn home_in(&self, world: &WorldName) -> Option<&Home> {
        self.home.as_ref().filter(|home| home.world == *world)
    }

    pub(crate) fn settle_at(&mut self, home: impl Into<Option<Home>>) {
        self.home = home.into();
    }

    pub(crate) fn return_to_bed(&mut self, returns: bool) {
        self.returns_to_bed = returns;
    }

    pub(crate) fn returns_to_bed(&self) -> bool {
        self.returns_to_bed
    }

    #[must_use]
    pub fn bed(&self) -> Option<[i32; 3]> {
        self.bed
    }

    pub(crate) fn lie_down(&mut self, head: [i32; 3], out: &mut Vec<GamePacket>) {
        self.stop_digging();
        self.using = None;
        self.position = lying_on(head);
        self.fall = Fall::from(self.position[1]);
        self.resync = None;
        self.trail.clear();
        self.bed = Some(head);
        out.push(GamePacket::SetActorData(self.actor_data()));
    }

    pub(crate) fn get_up(&mut self, world: &World, out: &mut Vec<GamePacket>) {
        let Some(head) = self.bed else {
            return;
        };
        let bedroom = Bedroom {
            world,
            palette: &self.blocks,
            shapes: &self.collision,
        };
        let bed = bedroom.bed(head);
        let place = bed.and_then(|bed| bedroom.place_beside(bed));
        self.teleport(place.unwrap_or(self.position), MOVE_MODE_RESET, out);
    }

    fn leave_bed(&mut self, out: &mut Vec<GamePacket>) {
        if self.bed.take().is_some() {
            out.push(GamePacket::SetActorData(self.actor_data()));
            out.push(GamePacket::Animate(Animate {
                action: ANIMATE_WAKE_UP,
                runtime_id: self.runtime_id,
                data: 0,
            }));
        }
    }

    pub(crate) fn set_respawn_point(&mut self, position: Option<[f32; 3]>) {
        self.respawn_point = position;
    }

    pub(crate) fn respawn_place(&self) -> [f32; 3] {
        self.respawn_place
    }

    pub(crate) fn take_landing(&mut self) -> Option<f32> {
        self.landing.take()
    }

    pub(crate) fn items_to_lose(&self) -> Vec<ItemStack> {
        let items = self.inventory.items();
        let stacks = items.slots.into_iter().chain(items.armour);
        stacks
            .chain([items.offhand, items.cursor])
            .chain(items.grid)
            .flatten()
            .filter(|stack| !vanishes(stack))
            .collect()
    }

    pub(crate) fn die(&mut self, now: u64, respawn: [f32; 3], out: &mut Vec<GamePacket>) {
        self.clear_effects(out);
        self.health.die(now);
        self.using = None;
        self.burning = false;
        self.fire_ticks = 0;
        self.air = FULL_AIR;
        self.respawn_place = respawn;
        self.inventory_open = false;
        self.pose = Pose::default();
    }

    pub(crate) fn revive(&mut self, now: u64, out: &mut Vec<GamePacket>) {
        self.health.revive(now);
        self.flying = self.game_mode == GameMode::Spectator;
        self.show_life(self.respawn_place, out);
    }

    pub(crate) fn show_life(&mut self, position: [f32; 3], out: &mut Vec<GamePacket>) {
        self.inventory_outdated = true;
        out.push(self.health_attribute());
        if self.keeps_hunger || self.hunger.food < FULL_FOOD {
            out.push(self.hunger_attributes());
        }
        if self.has_experience() {
            out.push(self.experience_attributes());
        }
        out.push(GamePacket::SetActorData(self.actor_data()));
        out.push(GamePacket::UpdateAbilities(self.abilities()));
        self.teleport(position, MOVE_MODE_RESET, out);
    }

    pub(crate) fn sees_death_screen(&self) -> bool {
        self.sees_death_screen
    }

    pub(crate) fn keep_pose(&mut self, pose: Pose) {
        self.pose = Pose {
            using_item: false,
            burning: false,
            ..pose
        };
    }

    pub(crate) fn open_death_screen(&mut self) {
        self.sees_death_screen = true;
    }

    pub(crate) fn close_death_screen(&mut self) -> bool {
        std::mem::take(&mut self.sees_death_screen)
    }

    #[must_use]
    pub fn is_resyncing(&self) -> bool {
        self.resync.is_some()
    }

    #[must_use]
    pub fn chunks(&self) -> &ChunkView {
        &self.chunks
    }

    #[must_use]
    pub fn position(&self) -> [f32; 3] {
        self.position
    }

    #[must_use]
    pub fn inventory(&self) -> &PlayerInventory {
        &self.inventory
    }

    #[must_use]
    pub fn is_inventory_open(&self) -> bool {
        self.inventory_open
    }

    #[must_use]
    pub fn open_container(&self) -> Option<[i32; 3]> {
        self.container.map(|open| open.container)
    }

    #[must_use]
    pub fn rotation(&self) -> [f32; 3] {
        self.rotation
    }

    #[must_use]
    pub fn game_mode(&self) -> GameMode {
        self.game_mode
    }

    #[must_use]
    pub fn pose(&self) -> Pose {
        Pose {
            using_item: self.using.is_some(),
            burning: self.burning || self.fire_ticks > 0,
            ..self.pose
        }
    }

    #[must_use]
    pub fn is_flying(&self) -> bool {
        self.flying
    }

    #[must_use]
    pub fn sidebar(&self) -> Option<&Sidebar> {
        self.screen.sidebar()
    }

    #[must_use]
    pub fn boss_bar(&self) -> Option<&BossBar> {
        self.screen.boss_bar()
    }

    pub(crate) fn show_sidebar(&mut self, sidebar: Option<&Sidebar>, out: &mut Vec<GamePacket>) {
        match sidebar {
            Some(sidebar) => self.screen.show_sidebar(sidebar, out),
            None => self.screen.hide_sidebar(out),
        }
    }

    pub(crate) fn show_boss_bar(&mut self, bar: Option<&BossBar>, out: &mut Vec<GamePacket>) {
        let unique_id = self.unique_id();
        match bar {
            Some(bar) => self.screen.show_boss_bar(unique_id, bar, out),
            None => self.screen.hide_boss_bar(unique_id, out),
        }
    }

    fn unique_id(&self) -> i64 {
        i64::try_from(self.runtime_id).unwrap_or(i64::MAX)
    }

    #[must_use]
    pub fn chest_menu(&self) -> Option<(&str, &[ItemInstance])> {
        self.menu.as_ref().map(|menu| (menu.title(), menu.items()))
    }

    #[must_use]
    pub fn menu_window(&self) -> Option<u8> {
        let menu = self.menu.as_ref().filter(|menu| menu.is_open())?;
        Some(menu.window)
    }

    pub(crate) fn show_menu(
        &mut self,
        world: &World,
        id: u32,
        content: ChestContent,
        out: &mut Vec<GamePacket>,
    ) -> bool {
        if let Some(menu) = &mut self.menu
            && menu.looks_like(&content)
        {
            self.facts.push(Fact::MenuClosed(menu.id));
            menu.refill(id, &content);
            self.push_menu(out);
            return true;
        }
        self.close_menu(world, out);
        let window = self.next_window();
        let feet = self.block_position();
        self.menu = MenuWindow::place(id, window, content, feet, &self.blocks, out);
        self.menu.is_some()
    }

    pub(crate) fn close_menu(&mut self, world: &World, out: &mut Vec<GamePacket>) {
        if let Some(menu) = self.menu.take() {
            self.facts.push(Fact::MenuClosed(menu.id));
            out.push(menu.close());
            menu.restore(world, out);
        }
    }

    fn push_menu(&self, out: &mut Vec<GamePacket>) {
        if let Some(menu) = self.menu.as_ref().filter(|menu| menu.is_open()) {
            out.push(self.window(menu.window.into(), menu.items().to_vec()));
        }
    }

    pub(crate) fn tick_menu(&mut self, out: &mut Vec<GamePacket>) {
        if let Some(menu) = &mut self.menu {
            menu.pass_tick();
        }
        self.open_menu_if_due(out);
    }

    fn open_menu_if_due(&mut self, out: &mut Vec<GamePacket>) {
        if let Some(open) = self.menu.as_mut().and_then(MenuWindow::open_if_due) {
            out.push(open);
            self.push_menu(out);
        }
    }

    fn on_menu_closed(&mut self, world: &World, window: u8, out: &mut Vec<GamePacket>) {
        let Some(menu) = self.menu.as_mut().filter(|menu| menu.is_open()) else {
            return;
        };
        let is_closed = match window {
            WINDOW_NOT_OPENED => !menu.try_again(),
            window => window == menu.window,
        };
        if is_closed && let Some(menu) = self.menu.take() {
            self.facts.push(Fact::MenuClosed(menu.id));
            menu.restore(world, out);
        }
    }

    fn click_menu(&mut self, request: &StackRequest) -> bool {
        let Some(menu) = self.menu.as_ref().filter(|menu| menu.is_open()) else {
            return false;
        };
        if let Some(slot) = clicked_slot(request).filter(|slot| *slot < menu.items().len()) {
            self.facts.push(Fact::MenuClicked(menu.id, slot));
        }
        true
    }

    fn next_window(&mut self) -> u8 {
        self.last_window = self.last_window % MAX_WINDOW + 1;
        self.last_window
    }

    pub fn start(&self, out: &mut Vec<GamePacket>) {
        out.push(GamePacket::SetActorData(self.actor_data()));
        out.push(GamePacket::UpdateAbilities(self.abilities()));
        let mut attributes = vec![self.speed_attribute()];
        attributes.extend(self.health.attributes());
        if self.keeps_hunger {
            attributes.extend(self.hunger.attributes());
        }
        if self.has_experience() {
            attributes.extend(self.shown_experience.attributes());
        }
        out.push(self.attributes(attributes));
        out.push(self.window(WINDOW_INVENTORY, self.inventory.instances()));
        out.push(self.window(WINDOW_OFFHAND, vec![self.inventory.offhand()]));
        out.push(self.window(WINDOW_ARMOUR, self.inventory.armour().to_vec()));
        if self.inventory.held_slot() != 0 {
            out.push(self.held_item());
        }
        for active in self.active.iter() {
            out.push(effect_packet(self.runtime_id, EffectChange::Added, active));
        }
    }

    pub(crate) fn enter(&mut self, out: &mut Vec<GamePacket>) {
        self.watch_from_here(self.chunks.radius());
        self.resync = Some(self.position);
        self.ignored_inputs = 0;
        self.awaits_terrain = true;
        self.inventory_outdated = true;
        self.publish_chunks(out);
        out.push(GamePacket::SetPlayerGameType(self.game_mode));
        self.start(out);
        if self.inventory.held_slot() == 0 {
            out.push(self.held_item());
        }
    }

    pub(crate) fn step_on_terrain(&mut self, out: &mut Vec<GamePacket>) {
        if self.awaits_terrain && self.chunks.is_sent(self.chunk_position()) {
            self.awaits_terrain = false;
            self.reset_position(0, out);
        }
    }

    fn attributes(&self, attributes: Vec<Attribute>) -> GamePacket {
        GamePacket::UpdateAttributes(UpdateAttributes {
            runtime_id: self.runtime_id,
            attributes,
            tick: 0,
        })
    }

    pub(crate) fn speed(&self) -> f32 {
        self.walk_speed * self.active.speed_factor()
    }

    fn speed_attribute(&self) -> Attribute {
        let speed = self.speed();
        Attribute {
            name: ATTRIBUTE_MOVEMENT.to_owned(),
            min: 0.0,
            max: f32::MAX,
            value: speed,
            default_min: 0.0,
            default_max: f32::MAX,
            default: speed,
        }
    }

    fn held_item(&self) -> GamePacket {
        GamePacket::HeldItemUpdate(Box::new(HeldItemUpdate {
            runtime_id: self.runtime_id,
            item: self.inventory.held_instance(),
            shield_runtime_id: self.inventory.shield_runtime_id(),
            hotbar_slot: self.inventory.held_slot(),
            window: 0,
        }))
    }

    pub(crate) fn take_facts(&mut self) -> Vec<Fact> {
        std::mem::take(&mut self.facts)
    }

    pub(crate) fn begin_strike(&mut self, now: u64) -> bool {
        self.last_strike.replace(now) != Some(now)
    }

    pub(crate) fn strike(&self) -> Strike {
        let is_critical = !self.pose.sprinting
            && !self.flying
            && self.fall.distance() > 0.0
            && !self.active.has(Effect::Blindness);
        Strike::with(
            self.inventory.held(),
            &self.mining,
            self.active.strength_factor(),
            is_critical,
        )
    }

    pub(crate) fn eye(&self) -> [f32; 3] {
        let [x, y, z] = self.position;
        [x, y + self.pose.height() * EYE_HEIGHT_RATIO, z]
    }

    pub(crate) fn distance_from(&self, point: [f32; 3]) -> f32 {
        let positions = self.trail.iter().chain([&self.position]);
        let nearest = |[x, y, z]: &[f32; 3]| {
            let low = [x - PLAYER_HALF_WIDTH, *y, z - PLAYER_HALF_WIDTH];
            let high = [
                x + PLAYER_HALF_WIDTH,
                y + self.pose.height(),
                z + PLAYER_HALF_WIDTH,
            ];
            let nearest = std::array::from_fn(|axis| point[axis].max(low[axis]).min(high[axis]));
            distance_squared(point, nearest)
        };
        positions.map(nearest).fold(f32::INFINITY, f32::min).sqrt()
    }

    pub(crate) fn target(&self) -> Option<Body> {
        if !self.is_alive() || self.game_mode == GameMode::Spectator {
            return None;
        }
        let [x, y, z] = self.position;
        let side = PLAYER_HALF_WIDTH;
        Some(Body {
            low: [x - side, y, z - side].map(f64::from),
            high: [x + side, y + self.pose.height(), z + side].map(f64::from),
        })
    }

    #[must_use]
    pub fn aim(&self) -> ([f32; 3], [f32; 3]) {
        let [x, y, z] = self.position;
        let eyes = [x, y + self.pose.height() * EYE_HEIGHT_RATIO, z];
        let [pitch, yaw, _] = self.rotation.map(f32::to_radians);
        let ahead = [
            -yaw.sin() * pitch.cos(),
            -pitch.sin(),
            yaw.cos() * pitch.cos(),
        ];
        (eyes, ahead)
    }

    pub(crate) fn knockback_resistance(&self) -> f32 {
        let armour = self.inventory.armour();
        let pieces = armour.iter();
        let numbers = pieces.filter_map(|piece| self.armour.piece(piece.stack.network_id));
        let percent: f32 = numbers
            .map(|piece| f32::from(piece.knockback_resistance))
            .sum();
        (percent / 100.0).min(1.0)
    }

    pub(crate) fn select(&mut self, hotbar_slot: u8) {
        let previous = self.inventory.held_slot();
        if self.inventory.select(hotbar_slot) && previous != hotbar_slot {
            self.using = None;
            self.facts.push(Fact::Held(hotbar_slot));
        }
    }

    pub(crate) fn hold(&mut self, hotbar_slot: u8, out: &mut Vec<GamePacket>) {
        self.select(hotbar_slot);
        out.push(self.held_item());
    }

    pub(crate) fn set_item(&mut self, place: ItemPlace, item: Option<ItemStack>) {
        self.inventory.set_item(place, item);
        self.inventory_outdated = true;
    }

    pub(crate) fn default_mode(&self) -> GameMode {
        self.default_mode
    }

    pub(crate) fn restore_items(&mut self, items: InventoryItems, out: &mut Vec<GamePacket>) {
        let held_slot = items.held_slot;
        self.inventory.restore(items);
        self.inventory_outdated = true;
        self.hold(held_slot, out);
        self.set_walk_speed(BASE_WALK_SPEED, out);
        self.set_fly_speed(BASE_FLY_SPEED, out);
    }

    #[must_use]
    pub fn is_cooling_down(&self, network_id: i32) -> bool {
        self.cooldowns.contains_key(&network_id)
    }

    pub(crate) fn clear_cooldowns(&mut self, out: &mut Vec<GamePacket>) {
        for (category, _) in std::mem::take(&mut self.cooldowns).into_values() {
            let ticks = 0;
            out.push(GamePacket::ItemCooldown(ItemCooldown { category, ticks }));
        }
    }

    #[must_use]
    pub fn food(&self) -> u8 {
        self.hunger.food
    }

    #[must_use]
    pub fn hunger(&self) -> Hunger {
        self.hunger
    }

    #[must_use]
    pub fn is_hunger_paused(&self) -> bool {
        self.is_hunger_paused
    }

    pub(crate) fn pause_hunger(&mut self, is_paused: bool) {
        self.is_hunger_paused = is_paused;
    }

    #[must_use]
    pub fn experience(&self) -> Experience {
        self.experience
    }

    pub(crate) fn set_food(&mut self, food: u8, out: &mut Vec<GamePacket>) {
        let hunger = Hunger {
            food,
            ..self.hunger
        };
        self.hunger = hunger.bounded();
        self.stop_hungry_sprint();
        out.push(self.hunger_attributes());
    }

    pub(crate) fn set_hunger(&mut self, hunger: Hunger, out: &mut Vec<GamePacket>) {
        let (before, was_kept) = (self.hunger, self.keeps_hunger);
        self.hunger = hunger.bounded();
        self.keeps_hunger = true;
        self.stop_hungry_sprint();
        let is_same =
            (before.food, before.saturation) == (self.hunger.food, self.hunger.saturation);
        if !was_kept || !is_same {
            out.push(self.hunger_attributes());
        }
    }

    pub(crate) fn set_experience(&mut self, experience: Experience, out: &mut Vec<GamePacket>) {
        self.experience = experience.bounded();
        if self.shown_experience != self.experience {
            self.shown_experience = self.experience;
            out.push(self.experience_attributes());
        }
    }

    pub(crate) fn restore_nourishment(&mut self, record: &PlayerRecord, out: &mut Vec<GamePacket>) {
        if self.keeps_hunger || record.hunger.is_some() {
            self.set_hunger(record.hunger.unwrap_or_default(), out);
            self.keeps_hunger = record.hunger.is_some();
        }
        let experience = record.experience.unwrap_or_default();
        if self.experience != experience {
            self.set_experience(experience, out);
        }
    }

    fn can_sprint(&self) -> bool {
        self.hunger.allows_sprinting()
            || matches!(self.game_mode, GameMode::Creative | GameMode::Spectator)
    }

    fn stop_hungry_sprint(&mut self) {
        if self.pose.sprinting && !self.can_sprint() {
            self.pose.sprinting = false;
            self.facts.push(Fact::Sprinted(false));
        }
    }

    pub(crate) fn set_burning(&mut self, is_burning: bool, out: &mut Vec<GamePacket>) {
        if is_burning != self.burning && self.is_alive() {
            self.burning = is_burning;
            out.push(GamePacket::SetActorData(self.actor_data()));
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss
    )]
    pub(crate) fn ignite(&mut self, ticks: u32, out: &mut Vec<GamePacket>) {
        if !self.is_vulnerable() || self.active.has(Effect::FireResistance) {
            return;
        }
        let pieces = self.inventory.armour().into_iter();
        let levels = pieces.map(|piece| piece.stack.enchantment_level(Enchantment::FireProtection));
        let spared = f32::from(levels.max().unwrap_or(0)) * PUT_OUT_PER_LEVEL;
        let ticks = (ticks as f32 * (1.0 - spared).max(0.0)) as u32;
        let was_burning = self.pose().burning;
        self.fire_ticks = self.fire_ticks.max(ticks);
        if self.pose().burning != was_burning {
            out.push(GamePacket::SetActorData(self.actor_data()));
        }
    }

    pub(crate) fn extinguish(&mut self, out: &mut Vec<GamePacket>) {
        if std::mem::take(&mut self.fire_ticks) > 0 {
            out.push(GamePacket::SetActorData(self.actor_data()));
        }
    }

    pub(crate) fn burns_now(&self) -> bool {
        self.fire_ticks % TICKS_BETWEEN_BURNS == 1
    }

    pub(crate) fn tick_fire(&mut self, world: &World, out: &mut Vec<GamePacket>) {
        let terrain = Terrain {
            world,
            blocks: &self.blocks,
            collision: &self.collision,
        };
        let is_put_out = self.fire_ticks == 1
            || !self.is_vulnerable()
            || terrain.submerges(self.position)
            || self.active.has(Effect::FireResistance);
        if self.fire_ticks > 0 && is_put_out {
            self.extinguish(out);
        }
        self.fire_ticks = self.fire_ticks.saturating_sub(1);
    }

    #[must_use]
    pub fn air(&self) -> u16 {
        self.air
    }

    pub(crate) fn set_air(&mut self, air: u16, out: &mut Vec<GamePacket>) {
        let before = std::mem::replace(&mut self.air, air.min(FULL_AIR));
        let bubbles = |air: u16| air.div_ceil(AIR_PER_BUBBLE);
        let is_full = |air: u16| air == FULL_AIR;
        if bubbles(before) != bubbles(self.air) || is_full(before) != is_full(self.air) {
            out.push(GamePacket::SetActorData(self.actor_data()));
        }
    }

    pub(crate) fn has_experience(&self) -> bool {
        self.shown_experience != Experience::default()
    }

    pub(crate) fn show_experience(&mut self, level: u16, progress: f32, out: &mut Vec<GamePacket>) {
        self.shown_experience = Experience { level, progress }.shown();
        out.push(self.experience_attributes());
    }

    pub(crate) fn hide_hud(&mut self, elements: &[HudElement], out: &mut Vec<GamePacket>) {
        self.hidden_hud.extend(elements);
        out.push(GamePacket::SetHud(SetHud {
            elements: elements.to_vec(),
            is_shown: false,
        }));
    }

    pub(crate) fn show_hud(&mut self, out: &mut Vec<GamePacket>) {
        let elements = std::mem::take(&mut self.hidden_hud);
        if !elements.is_empty() {
            out.push(GamePacket::SetHud(SetHud {
                elements: elements.into_iter().collect(),
                is_shown: true,
            }));
        }
    }

    fn experience_attributes(&self) -> GamePacket {
        self.attributes(self.shown_experience.attributes().into())
    }

    fn hunger_attributes(&self) -> GamePacket {
        self.attributes(if self.keeps_hunger {
            self.hunger.attributes().into()
        } else {
            vec![self.hunger.food_attribute()]
        })
    }

    fn check_using(&mut self) {
        let held = self.inventory.held().map(|held| held.network_id);
        self.using = self.using.filter(|(item, _)| Some(*item) == held);
    }

    pub(crate) fn cool_down(
        &mut self,
        network_id: i32,
        category: &str,
        ticks: u32,
        out: &mut Vec<GamePacket>,
    ) {
        if ticks == 0 {
            self.cooldowns.remove(&network_id);
        } else {
            self.cooldowns
                .insert(network_id, (category.to_owned(), ticks));
        }
        out.push(GamePacket::ItemCooldown(ItemCooldown {
            category: category.to_owned(),
            ticks: i32::try_from(ticks).unwrap_or(i32::MAX),
        }));
    }

    pub(crate) fn take_item(&mut self, network_id: i32, count: u32) -> bool {
        let is_taken = self.inventory.take_item(network_id, count);
        self.inventory_outdated |= is_taken;
        is_taken
    }

    pub(crate) fn clear_items(&mut self) -> u32 {
        self.inventory_outdated = true;
        self.inventory.clear()
    }

    pub(crate) fn allow_flight(&mut self, is_allowed: bool, out: &mut Vec<GamePacket>) {
        self.is_flight_allowed = is_allowed;
        self.flying &= self.may_fly();
        out.push(GamePacket::UpdateAbilities(self.abilities()));
    }

    pub(crate) fn set_walk_speed(&mut self, speed: f32, out: &mut Vec<GamePacket>) {
        if speed.is_finite() {
            self.walk_speed = speed.max(0.0);
            out.push(self.attributes(vec![self.speed_attribute()]));
        }
    }

    pub(crate) fn set_fly_speed(&mut self, speed: f32, out: &mut Vec<GamePacket>) {
        if speed.is_finite() {
            self.fly_speed = speed.max(0.0);
            out.push(GamePacket::UpdateAbilities(self.abilities()));
        }
    }

    fn window(&self, window: u32, items: Vec<ItemInstance>) -> GamePacket {
        GamePacket::InventoryContent(Box::new(InventoryContent {
            window,
            items,
            shield_runtime_id: self.inventory.shield_runtime_id(),
        }))
    }

    pub fn handle(
        &mut self,
        world: &mut World,
        containers: &mut Containers,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        packet: GamePacket,
        out: &mut Vec<GamePacket>,
    ) -> PlayOutcome {
        match packet {
            GamePacket::Interact(interact)
                if interact.action == INTERACT_OPEN_INVENTORY && !self.inventory_open =>
            {
                self.inventory_open = true;
                self.inventory_outdated |= self.inventory.has_grid_items();
                out.push(GamePacket::ContainerOpen(ContainerOpen {
                    window: 0,
                    container_type: CONTAINER_TYPE_INVENTORY,
                    position: self.block_position(),
                    entity_unique_id: -1,
                }));
            }
            GamePacket::NetworkStackLatency(latency) if !latency.needs_response => {
                if let Some(menu) = &mut self.menu {
                    menu.client_is_ready();
                }
                self.open_menu_if_due(out);
            }
            GamePacket::ContainerClose(close) => {
                self.on_menu_closed(world, close.window, out);
                let is_any = matches!(close.window, 0 | WINDOW_NOT_OPENED);
                let open = self
                    .container
                    .take_if(|open| is_any || open.window == close.window);
                if let Some(open) = open {
                    self.facts.push(Fact::Closed(open.container));
                    containers.leave(world, open.container, self.runtime_id);
                    self.show_containers(world, containers, out);
                }
                if is_any || open.is_some() {
                    self.inventory_open = false;
                    self.put_away(world, dropped, Some(around));
                }
                out.push(GamePacket::ContainerClose(ContainerClose {
                    window: close.window,
                    container_type: close.container_type,
                    server_side: false,
                }));
            }
            GamePacket::MobEquipment(equipment)
                if equipment.runtime_id == self.runtime_id && equipment.window == 0 =>
            {
                self.select(equipment.hotbar_slot);
            }
            GamePacket::BlockPickRequest(position) => {
                self.pick_block(world, around, position, out);
            }
            GamePacket::ItemStackRequest(requests) => {
                let responses = requests
                    .iter()
                    .map(|request| {
                        let response = self
                            .answer_stack_request(world, containers, dropped, around, request, out);
                        self.check_using();
                        response
                    })
                    .collect();
                out.push(GamePacket::ItemStackResponse(responses));
            }
            GamePacket::PlayerAuthInput(input) => {
                self.on_input(world, containers, dropped, around, *input, out);
            }
            GamePacket::PlayerAction(action) if action.action == PLAYER_ACTION_STOP_SLEEPING => {
                self.get_up(world, out);
            }
            GamePacket::BlockActorData(written) => self.write_sign(world, &written, out),
            GamePacket::RequestChunkRadius(request) => {
                self.asked_radius = Some(request);
                self.answer_radius(out);
            }
            GamePacket::InventoryTransaction(transaction) => match transaction {
                InventoryTransaction::UseItem(use_item) => {
                    self.on_use_item(world, containers, dropped, around, &use_item, out);
                }
                InventoryTransaction::Drop { request_id, item } => {
                    self.drop_from_slot(world, dropped, around, request_id, &item, out);
                }
                InventoryTransaction::ReleaseItem => self.release_held(),
                InventoryTransaction::Mismatch => self.inventory_outdated = true,
                InventoryTransaction::Attack { .. }
                | InventoryTransaction::ClickActor { .. }
                | InventoryTransaction::Other => {}
            },
            _ => {}
        }
        self.check_using();
        self.scatter_fallen(dropped);
        self.note_laid();
        let own = self.effects.iter();
        out.extend(own.flat_map(|effect| effect.packets_for_author()));
        PlayOutcome {
            changed: std::mem::take(&mut self.changed),
            effects: std::mem::take(&mut self.effects),
            swung: std::mem::take(&mut self.swung),
        }
    }

    pub fn tick(&mut self, world: &World, out: &mut Vec<GamePacket>) {
        let batch = self.pass_tick(world, out);
        out.extend(
            batch
                .into_iter()
                .filter_map(|chunk| world.packet(chunk))
                .map(GamePacket::LevelChunk),
        );
    }

    pub(crate) fn pass_tick(&mut self, world: &World, out: &mut Vec<GamePacket>) -> Vec<[i32; 2]> {
        self.ticks_to_radius = self.ticks_to_radius.saturating_sub(1);
        self.stack_requests =
            (self.stack_requests + STACK_REQUESTS_PER_TICK).min(MAX_SAVED_STACK_REQUESTS);
        self.move_blocks = (self.move_blocks + MOVE_BLOCKS_PER_TICK).min(MAX_SAVED_MOVE_BLOCKS);
        self.answer_radius(out);
        self.trail.push_back(self.position);
        if self.trail.len() > REMEMBERED_POSITIONS {
            self.trail.pop_front();
        }
        self.digging.pass_tick();
        self.last_click = self.last_click.saturating_sub(1);
        self.last_actor_click = self.last_actor_click.saturating_sub(1);
        self.cooldowns.retain(|_, (_, ticks)| {
            *ticks = ticks.saturating_sub(1);
            *ticks > 0
        });
        self.check_using();
        self.using = self
            .using
            .map(|(item, ticks)| (item, ticks.saturating_add(1)));
        self.last_use = self
            .last_use
            .and_then(|(position, ticks)| Some((position, ticks.checked_sub(1)?)))
            .filter(|(_, ticks)| *ticks > 0);
        self.chunks
            .next_batch(self.chunk_allowance, |chunk| world.is_loaded(chunk))
    }

    pub(crate) fn allow_chunks(&mut self, allowance: usize) {
        self.chunk_allowance = allowance;
    }

    pub(crate) fn ask_radius(&mut self, request: Option<RequestChunkRadius>) {
        self.asked_radius = request;
    }

    pub(crate) fn watch_from_here(&mut self, radius: i32) {
        self.chunks = ChunkView::new(self.chunk_position(), radius, -1);
    }

    pub(crate) fn position_before(&self, ticks: u64) -> [f32; 3] {
        let ticks = usize::try_from(ticks).unwrap_or(usize::MAX);
        let past = self.trail.iter().rev().nth(ticks);
        *past.or(self.trail.front()).unwrap_or(&self.position)
    }

    pub fn check_container(
        &mut self,
        world: &mut World,
        containers: &mut Containers,
        dropped: &mut DroppedItems,
        out: &mut Vec<GamePacket>,
    ) {
        let is_lost = self.container.is_some_and(|open| {
            let is_there = match open.bench() {
                Some(bench) => self.bench_at(world, open.container) == Some(bench),
                None => containers.is_viewing(open.container, self.runtime_id),
            };
            !is_there || !self.within_reach(open.container)
        });
        if is_lost {
            self.close_container(world, containers, dropped, None, out);
        }
        if self.container.is_none() && !self.inventory_open {
            self.inventory_outdated |= self.inventory.return_grid();
        }
    }

    pub(crate) fn pickup_area(&self) -> Option<[[f32; 3]; 2]> {
        if self.game_mode == GameMode::Spectator || !self.is_alive() {
            return None;
        }
        let [x, y, z] = self.position;
        let side = PLAYER_HALF_WIDTH + PICKUP_MARGIN;
        Some([
            [x - side, y - PICKUP_MARGIN_UP, z - side],
            [
                x + side,
                y + self.pose.height() + PICKUP_MARGIN_UP,
                z + side,
            ],
        ])
    }

    pub(crate) fn pick_up(&mut self, stack: &ItemStack, out: &mut Vec<GamePacket>) -> u16 {
        let picked = self.inventory.pick_up(stack);
        if picked.is_offhand_changed {
            out.push(self.window(WINDOW_OFFHAND, vec![self.inventory.offhand()]));
        }
        let slots = self.inventory.instances();
        for (slot, item) in (0..).zip(slots) {
            if usize::try_from(slot).is_ok_and(|slot| picked.slots.contains(&slot)) {
                out.push(self.inventory_slot(slot, item));
            }
        }
        picked.count
    }

    fn inventory_slot(&self, slot: u32, item: ItemInstance) -> GamePacket {
        GamePacket::InventorySlot(Box::new(InventorySlot {
            window: WINDOW_INVENTORY,
            slot,
            item,
            shield_runtime_id: self.inventory.shield_runtime_id(),
        }))
    }

    fn drop_room(&self, world: &World, dropped: &DroppedItems) -> usize {
        if self.game_mode == GameMode::Spectator {
            return 0;
        }
        dropped.room(world, self.chunk_position())
    }

    fn throw(&mut self, world: &World, dropped: &mut DroppedItems, stack: ItemStack) {
        let [x, y, z] = self.position;
        let height = THROW_HEIGHT.min(self.pose.height() - DROPPED_ITEM_SIZE);
        let [pitch, yaw, _] = self.rotation;
        self.swung |= dropped.throw(world, [x, y + height, z], [pitch, yaw], stack);
    }

    fn drop_from_slot(
        &mut self,
        world: &World,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        request_id: i32,
        item: &ItemDrop,
        out: &mut Vec<GamePacket>,
    ) {
        let mut next = self.inventory.clone();
        let taken = if self.drop_room(world, dropped) > 0 {
            next.drop_from_slot(item, request_id)
        } else {
            None
        };
        let Some((stack, left)) =
            taken.filter(|(stack, _)| around.allows(self, world, Attempt::Drop(stack)))
        else {
            self.inventory_outdated = true;
            return;
        };
        self.inventory = next;
        self.facts.push(Fact::Dropped(stack.clone()));
        self.throw(world, dropped, stack);
        out.push(self.inventory_slot(item.slot, left));
    }

    fn put_away(
        &mut self,
        world: &World,
        dropped: &mut DroppedItems,
        mut around: Option<&mut dyn Surroundings>,
    ) {
        self.inventory_outdated |= self.inventory.return_cursor();
        self.inventory_outdated |= self.inventory.return_grid();
        for (location, stack) in self.inventory.loose() {
            let is_allowed = match &mut around {
                Some(around) => around.allows(self, world, Attempt::Drop(&stack)),
                None => true,
            };
            if self.drop_room(world, dropped) > 0 && is_allowed {
                self.inventory.take_loose(location);
                self.inventory_outdated = true;
                self.facts.push(Fact::Dropped(stack.clone()));
                self.throw(world, dropped, stack);
            }
        }
    }

    fn station(&self, world: &World, around: &dyn Surroundings) -> Option<Station> {
        let station = match self.container {
            Some(open) => {
                let bench = open.bench();
                let is_there = bench.is_none() || self.bench_at(world, open.container) == bench;
                let is_near = is_there && self.within_reach(open.container);
                open.station.filter(|_| is_near)
            }
            None => self.inventory_open.then_some(Station::Inventory),
        };
        station.filter(|station| self.menu.is_none() && around.has_station(*station))
    }

    #[must_use]
    pub fn open_station(&self) -> Option<Station> {
        let inventory = self.inventory_open.then_some(Station::Inventory);
        self.container.map_or(inventory, |open| open.station)
    }

    fn bench_at(&self, world: &World, position: [i32; 3]) -> Option<Station> {
        Station::of_block(&self.blocks.state(world.block(position)?)?.name)
    }

    fn note_laid(&mut self) {
        let bench = self.container.and_then(|open| open.bench());
        let laid = bench.map(|_| self.inventory.grid());
        if self.laid != laid {
            self.laid = laid;
            self.facts.extend(bench.map(Fact::Laid));
        }
    }

    pub(crate) fn offer_enchantments(
        &mut self,
        offers: &[EnchantOffer],
        out: &mut Vec<GamePacket>,
    ) {
        if self.open_station() != Some(Station::EnchantingTable) {
            return;
        }
        let offers = &offers[..offers.len().min(MAX_ENCHANT_OFFERS)];
        let [laid, ..] = self.inventory.grid();
        self.offers = self.offers.renewed(laid.stack_id, offers.len());
        let options = self
            .offers
            .ids()
            .zip(offers)
            .map(|(id, offer)| EnchantOption {
                id,
                levels: offer.levels,
                enchantments: offer.enchantments.clone(),
                name: offer.name.clone(),
            });
        out.push(GamePacket::PlayerEnchantOptions(options.collect()));
    }

    pub(crate) fn close_container(
        &mut self,
        world: &mut World,
        containers: &mut Containers,
        dropped: &mut DroppedItems,
        around: Option<&mut dyn Surroundings>,
        out: &mut Vec<GamePacket>,
    ) {
        let open = self.container.take();
        if let Some(open) = open {
            self.facts.push(Fact::Closed(open.container));
            containers.leave(world, open.container, self.runtime_id);
        }
        if open.is_some() || self.inventory.has_grid_items() {
            self.put_away(world, dropped, around);
        }
        if let Some(open) = open {
            out.push(GamePacket::ContainerClose(ContainerClose {
                window: open.window,
                container_type: open.kind(),
                server_side: true,
            }));
        }
    }

    pub(crate) fn show_slot(
        &self,
        container: [i32; 3],
        update: InventorySlot,
    ) -> Option<GamePacket> {
        let open = self.container.filter(|open| open.container == container)?;
        Some(GamePacket::InventorySlot(Box::new(InventorySlot {
            window: u32::from(open.window),
            ..update
        })))
    }

    pub(crate) fn show_heat(
        &self,
        container: [i32; 3],
        heat: Heat,
        last: Option<Heat>,
        out: &mut Vec<GamePacket>,
    ) {
        if let Some(open) = self.container.filter(|open| open.container == container) {
            let shown = heat.shown_since(last, open.window).into_iter();
            out.extend(shown.map(GamePacket::ContainerSetData));
        }
    }

    fn show_containers(
        &mut self,
        world: &World,
        containers: &mut Containers,
        out: &mut Vec<GamePacket>,
    ) {
        self.effects.extend(containers.take_effects());
        for position in containers.take_changed() {
            send_block(world, position, out);
            self.changed.push(position);
        }
    }

    fn use_container(
        &mut self,
        world: &mut World,
        containers: &mut Containers,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        use_item: &UseItem,
        out: &mut Vec<GamePacket>,
    ) -> bool {
        let position = use_item.position;
        let places_instead = self.pose.sneaking && self.inventory.held().is_some();
        let kind = ContainerKind::at(&self.blocks, world, position);
        let bench = self.bench_at(world, position);
        let station = kind.map_or(bench, ContainerKind::station);
        let is_usable = kind.is_some() || bench.is_some();
        if !is_usable
            || station.is_some_and(|station| !around.has_station(station))
            || places_instead
            || self.game_mode == GameMode::Spectator
        {
            return false;
        }
        for position in [Some(position), neighbour(position, use_item.face)]
            .into_iter()
            .flatten()
        {
            send_block(world, position, out);
        }
        if self.menu.is_some() || self.is_repeated(use_item) || !self.within_reach(position) {
            return true;
        }
        self.last_use = Some((position, TICKS_BETWEEN_USES));
        if !around.allows(self, world, Attempt::Use(position)) {
            return true;
        }
        self.close_container(world, containers, dropped, Some(around), out);
        let opened = match bench {
            Some(_) => Some(position),
            None => containers.enter(world, position, self.runtime_id),
        };
        self.show_containers(world, containers, out);
        if let Some(container) = opened {
            let window = self.next_window();
            let open = OpenWindow {
                container,
                window,
                station,
            };
            self.container = Some(open);
            self.laid = None;
            self.inventory_open = false;
            self.inventory_outdated |= self.inventory.has_grid_items();
            self.facts.push(Fact::Opened(container));
            out.push(GamePacket::ContainerOpen(ContainerOpen {
                window,
                container_type: open.kind(),
                position,
                entity_unique_id: -1,
            }));
            if open.bench().is_none() {
                out.push(self.window(u32::from(window), containers.instances(container)));
            }
        }
        true
    }

    fn use_sign(
        &mut self,
        world: &mut World,
        around: &mut dyn Surroundings,
        use_item: &UseItem,
        out: &mut Vec<GamePacket>,
    ) -> bool {
        let position = use_item.position;
        let places_instead = self.pose.sneaking && self.inventory.held().is_some();
        let Some(block) = world
            .block(position)
            .filter(|block| is_sign(&self.blocks, *block))
            .filter(|_| !places_instead && self.game_mode != GameMode::Spectator)
        else {
            return false;
        };
        for position in [Some(position), neighbour(position, use_item.face)]
            .into_iter()
            .flatten()
        {
            send_block(world, position, out);
        }
        if !self.is_repeated(use_item)
            && let Some(is_front) = faces_front(&self.blocks, block, position, self.position)
        {
            self.last_use = Some((position, TICKS_BETWEEN_USES));
            if around.allows(self, world, Attempt::Use(position)) {
                let is_near = self.can_edit_blocks() && self.within_reach(position);
                if is_near && world.block_data(position).is_none() {
                    self.add_block_data(world, position, block);
                    self.changed.push(position);
                }
                self.open_sign(world, position, is_front, out);
            }
        }
        true
    }

    fn open_sign(
        &mut self,
        world: &World,
        position: [i32; 3],
        is_front: bool,
        out: &mut Vec<GamePacket>,
    ) {
        if self.can_write(world, position) {
            let sign = OpenSign { position, is_front };
            self.written_sign = Some(sign);
            out.push(GamePacket::OpenSign(sign));
        }
    }

    fn can_write(&self, world: &World, position: [i32; 3]) -> bool {
        self.can_edit_blocks()
            && self.within_reach(position)
            && world
                .block(position)
                .is_some_and(|block| is_sign(&self.blocks, block))
            && world
                .block_data(position)
                .is_some_and(|data| !is_waxed(data))
    }

    fn write_sign(
        &mut self,
        world: &mut World,
        written: &BlockActorData,
        out: &mut Vec<GamePacket>,
    ) {
        let position = written.position;
        let Some(sign) = self.written_sign.filter(|sign| sign.position == position) else {
            if self.within_reach(position) {
                send_block(world, position, out);
            }
            return;
        };
        let next = world
            .block_data(position)
            .filter(|_| self.can_write(world, position))
            .zip(written_text(&written.data, sign.is_front))
            .and_then(|(data, text)| with_text(data, sign.is_front, text));
        if let Some(next) = next
            && world.set_block_data(position, next).is_ok()
        {
            self.written_sign = None;
            self.facts.push(Fact::WroteSign(position));
            self.changed.push(position);
        }
        send_block(world, position, out);
    }

    fn add_block_data(&self, world: &mut World, position: [i32; 3], block: u32) {
        if let Some(state) = self.blocks.state(block)
            && let Some(data) = new_block_data(&state.name)
        {
            let data = if is_skull(&state.name) {
                skull_data(self.rotation[1])
            } else {
                data
            };
            let _ = world.set_block_data(position, data);
        }
    }

    fn is_repeated(&self, use_item: &UseItem) -> bool {
        use_item.trigger == TRIGGER_SIMULATION_TICK
            || self
                .last_use
                .is_some_and(|(last, _)| last == use_item.position)
    }

    pub fn resend_inventory(&mut self, containers: &Containers, out: &mut Vec<GamePacket>) {
        if !std::mem::take(&mut self.inventory_outdated) {
            return;
        }
        let mut interface = vec![ItemInstance::empty(); INTERFACE_SLOTS];
        interface[0] = self.inventory.cursor_instance();
        let bench = self.container.and_then(|open| open.bench());
        let bench = bench.unwrap_or(Station::Inventory);
        let cells = interface.iter_mut().skip(bench.first_grid_slot().into());
        for (slot, item) in cells.take(bench.grid_slots()).zip(self.inventory.grid()) {
            *slot = item;
        }
        out.push(self.window(WINDOW_INVENTORY, self.inventory.instances()));
        self.push_armour(out);
        out.push(self.window(WINDOW_INTERFACE, interface));
        out.push(self.window(WINDOW_OFFHAND, vec![self.inventory.offhand()]));
        if let Some(open) = self.container.filter(|open| open.bench().is_none()) {
            let items = containers.instances(open.container);
            out.push(self.window(u32::from(open.window), items));
        }
        self.push_menu(out);
    }

    fn push_armour(&self, out: &mut Vec<GamePacket>) {
        let cleared = vec![ItemInstance::empty(); ARMOUR_SLOTS];
        out.push(self.window(WINDOW_ARMOUR, cleared));
        out.push(self.window(WINDOW_ARMOUR, self.inventory.armour().to_vec()));
    }

    fn pick_block(
        &mut self,
        world: &World,
        around: &mut dyn Surroundings,
        position: [i32; 3],
        out: &mut Vec<GamePacket>,
    ) {
        if !self.is_alive() || self.game_mode == GameMode::Spectator || !self.within_reach(position)
        {
            return;
        }
        let item = world.block(position).and_then(|block| {
            let item = picked_item(&self.blocks, &self.mining, self.inventory.creative(), block)?;
            let state = self.blocks.state(block)?;
            let data = world.block_data(position);
            let shown = data.filter(|_| is_frame(&state.name));
            if let Some(shown) = shown.and_then(|data| framed_stack(data, &self.catalog).ok()?) {
                return Some(shown);
            }
            Some(match data {
                Some(data) => with_design(&state.name, data, item),
                None => item,
            })
        });
        let Some(item) = item else {
            return;
        };
        if !around.allows(self, world, Attempt::MoveItems(&no_request())) {
            return;
        }
        let can_create = self.game_mode == GameMode::Creative;
        let Some(picked) = self.inventory.pick(item, can_create) else {
            return;
        };
        for slot in [picked.source, picked.target] {
            if let Ok(slot) = u8::try_from(slot) {
                self.push_slot(slot, out);
            }
        }
        if let Ok(slot) = u8::try_from(picked.target) {
            self.hold(slot, out);
        }
    }

    fn answer_stack_request(
        &mut self,
        world: &mut World,
        containers: &mut Containers,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        request: &StackRequest,
        out: &mut Vec<GamePacket>,
    ) -> StackResponse {
        let rejected = StackResponse {
            request_id: request.id,
            outcome: StackOutcome::Rejected,
        };
        let Some(left) = self.stack_requests.checked_sub(1) else {
            return rejected;
        };
        self.stack_requests = left;
        if self.click_menu(request) {
            self.inventory_outdated = true;
            return rejected;
        }
        let moves_items = request.actions.iter().any(|action| {
            !matches!(
                action,
                StackAction::Drop { .. } | StackAction::MineBlock { .. }
            )
        });
        let response = if moves_items && !around.allows(self, world, Attempt::MoveItems(request)) {
            rejected
        } else {
            let mut next = self.inventory.clone();
            next.limit_drops(self.drop_room(world, dropped));
            let station = self.station(world, around);
            let has_lost_station =
                station.is_none() && self.container.is_some_and(|open| open.station.is_some());
            let mut bench = PlayerBench {
                session: self,
                around,
                station,
                offers: self.offers,
                work: None,
            };
            let key = self.container.map(|open| open.container);
            let made = key.and_then(|key| Some((key, containers.made(key)?.clone())));
            let response = match self.container {
                Some(_) if has_lost_station => rejected,
                Some(open) => containers.answer(
                    world,
                    open.container,
                    self.runtime_id,
                    &mut next,
                    request,
                    &mut bench,
                ),
                None => {
                    let response = next.handle_at(request, &mut bench);
                    if bench.allows_drops(world, next.dropped()) {
                        response
                    } else {
                        rejected
                    }
                }
            };
            let work = bench.work.take();
            if response.outcome != StackOutcome::Rejected {
                self.inventory = next;
                if let Some(work) = work {
                    self.finish_work(work, out);
                }
                if let Some((key, made)) = made {
                    let left = containers.made(key).map_or(0, |left| left.count);
                    let count = made.count.saturating_sub(left);
                    if count > 0 {
                        let taken = ItemStack { count, ..made };
                        self.facts.push(Fact::Collected(key, taken));
                    }
                }
            }
            response
        };
        self.inventory_outdated |= response.outcome == StackOutcome::Rejected;
        for action in &request.actions {
            if let StackAction::MineBlock {
                hotbar_slot,
                predicted_durability,
                ..
            } = action
                && let Ok(slot) = u8::try_from(*hotbar_slot)
            {
                self.predicted_damage = Some((slot, *predicted_durability));
            }
        }
        for stack in self.inventory.take_dropped() {
            self.facts.push(Fact::Dropped(stack.clone()));
            self.throw(world, dropped, stack);
        }
        response
    }

    fn finish_work(&mut self, work: Craftwork, out: &mut Vec<GamePacket>) {
        if work.levels > 0 {
            let left = Experience {
                level: self.experience.level.saturating_sub(work.levels),
                ..self.experience
            };
            self.set_experience(left, out);
        }
        self.inventory_outdated |=
            matches!(work.station, Station::EnchantingTable | Station::Anvil);
        self.facts.push(Fact::Crafted(work));
    }

    fn actor_data(&self) -> SetActorData {
        let mut metadata = ActorMetadata::default();
        metadata
            .0
            .insert(METADATA_FLAGS_TWO, MetadataValue::Long(0));
        for flag in [ACTOR_FLAG_HAS_GRAVITY, ACTOR_FLAG_CLIMB] {
            metadata.set_flag(flag);
        }
        if self.air == FULL_AIR {
            metadata.set_flag(ACTOR_FLAG_BREATHING);
        }
        for flag in actor_flags(self.pose(), self.is_invisible()) {
            metadata.set_flag(flag);
        }
        if self.frozen_at.is_some() {
            metadata.set_flag(ACTOR_FLAG_IMMOBILE);
        }
        metadata.0.extend([
            (
                METADATA_AIR_SUPPLY,
                MetadataValue::Short(i16::try_from(self.air).unwrap_or(MAX_AIR_SUPPLY)),
            ),
            player_flags(self.bed),
            (
                METADATA_MAX_AIR_SUPPLY,
                MetadataValue::Short(MAX_AIR_SUPPLY),
            ),
            (
                METADATA_WIDTH,
                MetadataValue::Float(PLAYER_HALF_WIDTH * 2.0),
            ),
            (METADATA_HEIGHT, MetadataValue::Float(self.pose.height())),
        ]);
        metadata.0.extend(self.bed.map(bed_position));
        SetActorData {
            runtime_id: self.runtime_id,
            metadata,
            tick: 0,
        }
    }

    fn may_fly(&self) -> bool {
        self.is_flight_allowed || self.is_invulnerable()
    }

    fn is_invulnerable(&self) -> bool {
        matches!(self.game_mode, GameMode::Creative | GameMode::Spectator)
    }

    pub(crate) fn set_operator(&mut self, is_operator: bool) {
        self.is_operator = is_operator;
    }

    pub(crate) fn set_game_mode(&mut self, game_mode: GameMode, out: &mut Vec<GamePacket>) {
        self.game_mode = game_mode;
        self.using = None;
        self.is_flight_allowed = false;
        self.fall = Fall::from(self.position[1]);
        self.inventory.set_game_mode(game_mode);
        self.flying = match game_mode {
            GameMode::Spectator => true,
            GameMode::Creative => self.flying,
            GameMode::Survival | GameMode::Adventure => false,
        };
        out.push(GamePacket::SetPlayerGameType(game_mode));
        out.push(GamePacket::UpdateAbilities(self.abilities()));
    }

    pub(crate) fn receive(
        &mut self,
        world: &World,
        dropped: &mut DroppedItems,
        stack: ItemStack,
    ) -> u16 {
        let mut left = stack.count - self.inventory.pick_up(&stack).count;
        self.inventory_outdated = true;
        let largest = self.inventory.max_stack(stack.network_id);
        while left > 0 && self.drop_room(world, dropped) > 0 {
            let count = left.min(largest);
            let pile = ItemStack {
                count,
                ..stack.clone()
            };
            self.throw(world, dropped, pile);
            left -= count;
        }
        stack.count - left
    }

    #[must_use]
    pub fn is_frozen(&self) -> bool {
        self.frozen_at.is_some()
    }

    pub(crate) fn freeze(&mut self, is_frozen: bool, out: &mut Vec<GamePacket>) {
        if is_frozen != self.is_frozen() {
            self.frozen_at = is_frozen.then_some(self.position);
            out.push(GamePacket::SetActorData(self.actor_data()));
        }
    }

    pub(crate) fn turn(&mut self, [pitch, yaw]: [f32; 2]) {
        self.rotation = [pitch, yaw, yaw];
    }

    pub(crate) fn teleport(&mut self, position: [f32; 3], mode: u8, out: &mut Vec<GamePacket>) {
        self.leave_bed(out);
        self.position = position;
        self.frozen_at = self.frozen_at.map(|_| position);
        self.trail.clear();
        self.fall = Fall::from(position[1]);
        if self.chunks.move_to(self.chunk_position()) {
            self.publish_chunks(out);
        }
        self.send_position(mode, 0, out);
    }

    pub(crate) fn abilities(&self) -> UpdateAbilities {
        let mut values = ABILITY_DOORS_AND_SWITCHES
            | ABILITY_OPEN_CONTAINERS
            | ABILITY_ATTACK_PLAYERS
            | ABILITY_ATTACK_MOBS;
        if self.can_build() {
            values |= ABILITY_BUILD | ABILITY_MINE;
        }
        if self.game_mode == GameMode::Spectator {
            values = ABILITY_NO_CLIP;
        }
        if self.game_mode == GameMode::Creative {
            values |= ABILITY_INSTANT_BUILD;
        }
        if self.is_operator {
            values |= ABILITY_OPERATOR_COMMANDS | ABILITY_TELEPORT;
        }
        if self.is_invulnerable() {
            values |= ABILITY_INVULNERABLE;
        }
        if self.may_fly() {
            values |= ABILITY_MAY_FLY;
            if self.flying {
                values |= ABILITY_FLYING;
            }
        }
        let (player_permissions, command_permissions) = if self.is_operator {
            (PERMISSION_OPERATOR, COMMAND_PERMISSION_GAME_DIRECTORS)
        } else {
            (PERMISSION_MEMBER, COMMAND_PERMISSION_ANY)
        };
        UpdateAbilities {
            unique_id: self.unique_id(),
            player_permissions,
            command_permissions,
            layers: vec![AbilityLayer {
                kind: ABILITY_LAYER_BASE,
                abilities: ABILITY_ALL,
                values,
                fly_speed: self.fly_speed,
                vertical_fly_speed: BASE_VERTICAL_FLY_SPEED,
                walk_speed: BASE_WALK_SPEED,
            }],
        }
    }

    fn on_flight(&mut self, input: &PlayerAuthInput, out: &mut Vec<GamePacket>) {
        let was_flying = self.flying;
        if input.has_flag(INPUT_START_FLYING) {
            if self.may_fly() {
                self.flying = true;
            } else {
                self.flying = false;
                out.push(GamePacket::UpdateAbilities(self.abilities()));
            }
        }
        if input.has_flag(INPUT_STOP_FLYING) {
            self.flying = self.game_mode == GameMode::Spectator;
            if self.flying {
                out.push(GamePacket::UpdateAbilities(self.abilities()));
            }
        }
        if self.flying != was_flying {
            self.facts.push(Fact::Flew(self.flying));
        }
    }

    fn on_pose(&mut self, input: &PlayerAuthInput) {
        let previous = self.pose;
        for (start, stop, state) in [
            (
                INPUT_START_SNEAKING,
                INPUT_STOP_SNEAKING,
                &mut self.pose.sneaking,
            ),
            (
                INPUT_START_SPRINTING,
                INPUT_STOP_SPRINTING,
                &mut self.pose.sprinting,
            ),
            (
                INPUT_START_SWIMMING,
                INPUT_STOP_SWIMMING,
                &mut self.pose.swimming,
            ),
            (
                INPUT_START_GLIDING,
                INPUT_STOP_GLIDING,
                &mut self.pose.gliding,
            ),
            (
                INPUT_START_CRAWLING,
                INPUT_STOP_CRAWLING,
                &mut self.pose.crawling,
            ),
        ] {
            if input.has_flag(start) {
                *state = true;
            }
            if input.has_flag(stop) {
                *state = false;
            }
        }
        self.pose.gliding &= self.wears_elytra();
        self.pose.sprinting &= self.can_sprint();
        if input.has_flag(INPUT_MISSED_SWING) {
            self.swung = true;
        }
        if input.has_flag(INPUT_START_JUMPING) {
            self.facts.push(Fact::Jumped);
        }
        if self.pose.sneaking != previous.sneaking {
            self.facts.push(Fact::Sneaked(self.pose.sneaking));
        }
        if self.pose.sprinting != previous.sprinting {
            self.facts.push(Fact::Sprinted(self.pose.sprinting));
        }
    }

    fn on_input(
        &mut self,
        world: &mut World,
        containers: &mut Containers,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        input: PlayerAuthInput,
        out: &mut Vec<GamePacket>,
    ) {
        self.on_flight(&input, out);
        self.on_pose(&input);
        let rotation = [input.pitch, input.yaw, input.head_yaw];
        if rotation.iter().all(|angle| angle.is_finite()) {
            self.rotation = rotation;
        }
        if input.position.iter().all(|axis| axis.is_finite()) {
            let [x, y, z] = input.position;
            let from = self.position;
            self.move_to(world, [x, y - PLAYER_EYE_HEIGHT, z], input.tick, out);
            let jumped_from = input.has_flag(INPUT_START_JUMPING).then_some(from);
            self.pass_fall(world, jumped_from);
        }
        if self.chunks.move_to(self.chunk_position()) {
            self.publish_chunks(out);
        }
        if let Some(request) = input.stack_request {
            let response =
                self.answer_stack_request(world, containers, dropped, around, &request, out);
            out.push(GamePacket::ItemStackResponse(vec![response]));
        }
        self.digging.begin_input();
        self.dig(world, dropped, around, out);
        if let Some(use_item) = input.use_item
            && use_item.action == USE_ITEM_BREAK_BLOCK
        {
            self.finish_break(world, dropped, around, use_item.position, out);
        }
        for action in &input.block_actions {
            self.on_block_action(world, dropped, around, action, out);
        }
        self.confirm_wear(out);
    }

    fn wears_elytra(&self) -> bool {
        let [_, chest, ..] = self.inventory.armour();
        self.elytra == Some(chest.stack.network_id)
    }

    fn move_to(&mut self, world: &World, position: [f32; 3], tick: u64, out: &mut Vec<GamePacket>) {
        if self.awaits_terrain || self.bed.is_some() {
            return;
        }
        if let Some(expected) = self.resync {
            if distance_squared(position, expected) <= RESYNC_DISTANCE * RESYNC_DISTANCE {
                self.resync = None;
                self.position = position;
                return;
            }
            self.ignored_inputs += 1;
            if self.ignored_inputs >= INPUTS_BEFORE_ANOTHER_CORRECTION {
                self.reset_position(tick, out);
            }
            return;
        }
        if let Some(place) = self.frozen_at
            && distance_squared(position, place) > FROZEN_DISTANCE * FROZEN_DISTANCE
        {
            self.position = place;
            self.reset_position(tick, out);
            return;
        }
        let distance = distance_squared(position, self.position).sqrt();
        let is_allowed = distance <= MAX_MOVE_DISTANCE.min(self.move_blocks)
            && world.is_loaded(chunk_of(position));
        if !is_allowed {
            self.reset_position(tick, out);
            return;
        }
        self.move_blocks -= distance;
        self.position = position;
    }

    fn pass_fall(&mut self, world: &World, jumped_from: Option<[f32; 3]>) {
        let height = self.position[1];
        let terrain = Terrain {
            world,
            blocks: &self.blocks,
            collision: &self.collision,
        };
        let is_weightless = self.active.has(Effect::SlowFalling)
            || self.flying
            || self.pose.gliding
            || self.is_invulnerable();
        if self.bed.is_some() || (self.is_resyncing() && !is_weightless) {
            return;
        }
        if is_weightless || is_held(&terrain, self.position) {
            self.fall = Fall::from(height);
            return;
        }
        self.fall.pass(height);
        let jump_level = self.active.level(Effect::JumpBoost);
        let floor = if terrain.is_floor(self.position, PLAYER_HALF_WIDTH) {
            Some(self.position)
        } else {
            jumped_from.and_then(|from| {
                let reach = JUMP_RISE + JUMP_RISE_PER_LEVEL * jump_level + (from[1] - height).abs();
                [self.position, [from[0], height, from[2]]]
                    .into_iter()
                    .find_map(|feet| terrain.floor_below(feet, PLAYER_HALF_WIDTH, reach))
            })
        };
        if let Some(floor) = floor {
            self.fall.pass(floor[1]);
            if self.fall.distance() > SMALLEST_FALL {
                self.facts.push(Fact::Landed(self.fall.distance()));
            }
            let softness = softness(&terrain, floor, self.pose.sneaking);
            let blocks = self.fall.harmful_distance() * softness - jump_level;
            self.landing = (blocks > 0.0).then_some(blocks);
            self.fall.stand(height);
        }
    }

    fn reset_position(&mut self, tick: u64, out: &mut Vec<GamePacket>) {
        self.send_position(MOVE_MODE_RESET, tick, out);
    }

    fn send_position(&mut self, mode: u8, tick: u64, out: &mut Vec<GamePacket>) {
        self.resync = Some(self.position);
        self.ignored_inputs = 0;
        let [x, y, z] = self.position;
        let [pitch, yaw, head_yaw] = self.rotation;
        out.push(GamePacket::MovePlayer(MovePlayer {
            runtime_id: self.runtime_id,
            position: [x, y + PLAYER_EYE_HEIGHT, z],
            pitch,
            yaw,
            head_yaw,
            mode,
            on_ground: false,
            tick,
        }));
    }

    pub(crate) fn settle_radius(&mut self, out: &mut Vec<GamePacket>) {
        self.ticks_to_radius = 0;
        self.answer_radius(out);
    }

    fn answer_radius(&mut self, out: &mut Vec<GamePacket>) {
        if self.ticks_to_radius > 0 {
            return;
        }
        let Some(request) = self.asked_radius.take() else {
            return;
        };
        self.ticks_to_radius = TICKS_BETWEEN_RADIUS_CHANGES;
        let radius = clamp_chunk_radius(request, self.max_chunk_radius);
        self.chunks.set_radius(radius);
        out.push(GamePacket::ChunkRadiusUpdated(ChunkRadiusUpdated {
            radius,
        }));
        self.publish_chunks(out);
    }

    fn publish_chunks(&self, out: &mut Vec<GamePacket>) {
        out.push(GamePacket::NetworkChunkPublisherUpdate(
            NetworkChunkPublisherUpdate {
                position: self.block_position(),
                radius: self.chunks.radius().unsigned_abs() << 4,
            },
        ));
    }

    fn chunk_position(&self) -> [i32; 2] {
        chunk_of(self.position)
    }

    fn can_edit_blocks(&self) -> bool {
        self.can_build() && self.bed.is_none()
    }

    fn can_build(&self) -> bool {
        matches!(self.game_mode, GameMode::Creative | GameMode::Survival)
    }

    fn on_use_item(
        &mut self,
        world: &mut World,
        containers: &mut Containers,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        use_item: &UseItem,
        out: &mut Vec<GamePacket>,
    ) {
        match use_item.action {
            USE_ITEM_CLICK_BLOCK => {
                self.swung = true;
                if let Ok(hotbar_slot) = u8::try_from(use_item.hotbar_slot) {
                    self.select(hotbar_slot);
                }
                if self.refuses_click(world, around, use_item, out) {
                    return;
                }
                let click = self.click(use_item);
                let is_answered = self
                    .use_container(world, containers, dropped, around, use_item, out)
                    || self.use_sign(world, around, use_item, out)
                    || self.use_told_block(world, around, use_item, out)
                    || self.use_frame(world, around, use_item, out)
                    || self.use_block(world, around, use_item, out);
                if let Some(Fact::Clicked(click)) = click.and_then(|at| self.facts.get_mut(at)) {
                    click.is_answered = is_answered;
                }
                if !is_answered {
                    self.place_block(world, around, use_item, out);
                }
            }
            USE_ITEM_BREAK_BLOCK => {
                self.finish_break(world, dropped, around, use_item.position, out);
            }
            USE_ITEM_CLICK_AIR => {
                self.wear_held(world, around, use_item, out);
                self.consume_held(world, dropped, around);
                self.click(use_item);
            }
            _ => {}
        }
    }

    fn refuses_click(
        &mut self,
        world: &World,
        around: &mut dyn Surroundings,
        use_item: &UseItem,
        out: &mut Vec<GamePacket>,
    ) -> bool {
        let position = use_item.position;
        if use_item.trigger != TRIGGER_SIMULATION_TICK {
            self.is_click_refused = self.within_reach(position)
                && !around.allows(self, world, Attempt::Click(position));
        }
        if !self.is_click_refused {
            return false;
        }
        self.last_click = TICKS_BETWEEN_USES;
        self.inventory_outdated = true;
        for position in [Some(position), neighbour(position, use_item.face)]
            .into_iter()
            .flatten()
        {
            send_block(world, position, out);
        }
        true
    }

    fn click(&mut self, use_item: &UseItem) -> Option<usize> {
        let block = (use_item.action == USE_ITEM_CLICK_BLOCK).then_some(use_item.position);
        let is_near = block.is_none_or(|block| self.within_reach(block));
        let is_same_press = match block {
            Some(_) => use_item.trigger == TRIGGER_SIMULATION_TICK,
            None => self.last_click > 0,
        };
        let is_heard = is_near && !is_same_press;
        if is_heard {
            self.facts.push(Fact::Clicked(Click {
                block,
                face: use_item.face,
                is_answered: false,
            }));
        }
        self.last_click = TICKS_BETWEEN_USES;
        is_heard.then(|| self.facts.len() - 1)
    }

    pub(crate) fn begin_actor_click(&mut self) -> bool {
        self.last_actor_click == 0 && {
            self.last_actor_click = TICKS_BETWEEN_USES;
            true
        }
    }

    fn held_name(&self) -> Option<&str> {
        let held = self.inventory.held()?;
        let mut items = self.items.iter();
        let entry = items.find(|item| i32::from(item.runtime_id) == held.network_id)?;
        Some(&entry.name)
    }

    fn release_held(&mut self) {
        let Some((item, ticks)) = self.using.take() else {
            return;
        };
        let held = self.inventory.held();
        let held = held.filter(|held| held.network_id == item).cloned();
        if let Some(held) = held.filter(|_| self.held_name().is_some_and(is_releasable)) {
            self.facts.push(Fact::Released(held, ticks));
        }
    }

    fn consume_held(
        &mut self,
        world: &World,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
    ) {
        let Some(held) = self.inventory.held().cloned() else {
            return;
        };
        if self.game_mode == GameMode::Spectator {
            return;
        }
        let name = self.held_name();
        let is_used = name.is_some_and(|name| consumable(name).is_some() || is_releasable(name));
        if is_used && self.is_cooling_down(held.network_id) {
            self.inventory_outdated = true;
            return;
        }
        let Some(consumable) = name.and_then(consumable) else {
            if name.is_some_and(is_releasable) && !is_charged_crossbow(name, &held) {
                self.using = Some((held.network_id, 0));
            }
            return;
        };
        let is_full = self.hunger.food == FULL_FOOD && self.game_mode != GameMode::Creative;
        if is_full && name.is_some_and(needs_hunger) {
            return;
        }
        let using = self.using.filter(|(item, _)| *item == held.network_id);
        let Some((_, ticks)) = using else {
            self.using = Some((held.network_id, 0));
            return;
        };
        if ticks < consumable.ticks - EARLIEST_TICKS {
            self.inventory_outdated = true;
            return;
        }
        self.using = None;
        self.inventory_outdated = true;
        let stack = ItemStack { count: 1, ..held };
        if !around.allows(self, world, Attempt::Consume(&stack)) {
            return;
        }
        if self.game_mode != GameMode::Creative {
            self.inventory.spend_held();
            let left = consumable.leaves.and_then(|name| {
                let item = self.items.iter().find(|item| item.name == name)?;
                Some(ItemStack {
                    network_id: item.runtime_id.into(),
                    count: 1,
                    metadata: 0,
                    block_runtime_id: 0,
                    nbt: None,
                })
            });
            if let Some(left) = left {
                self.receive(world, dropped, left);
            }
        }
        self.facts.push(Fact::Consumed(stack));
    }

    fn wear_held(
        &mut self,
        world: &World,
        around: &mut dyn Surroundings,
        use_item: &UseItem,
        out: &mut Vec<GamePacket>,
    ) {
        if !self.inventory.is_wearable(use_item.held.network_id) {
            return;
        }
        if let Ok(hotbar_slot) = u8::try_from(use_item.hotbar_slot) {
            self.select(hotbar_slot);
        }
        let held = self.inventory.held();
        let is_held = held.is_some_and(|held| held.network_id == use_item.held.network_id);
        if is_held && around.allows(self, world, Attempt::MoveItems(&no_request())) {
            self.inventory.wear_held();
        }
        out.push(self.window(WINDOW_INVENTORY, self.inventory.instances()));
        self.push_armour(out);
    }

    fn use_told_block(
        &mut self,
        world: &World,
        around: &mut dyn Surroundings,
        use_item: &UseItem,
        out: &mut Vec<GamePacket>,
    ) -> bool {
        let position = use_item.position;
        let places_instead = self.pose.sneaking && self.inventory.held().is_some();
        let is_told = world
            .block(position)
            .is_some_and(|block| self.has_name(block, BED) || self.has_name(block, CAKE));
        if !is_told || places_instead || self.game_mode == GameMode::Spectator {
            return false;
        }
        for position in [Some(position), neighbour(position, use_item.face)]
            .into_iter()
            .flatten()
        {
            send_block(world, position, out);
        }
        if !self.is_repeated(use_item) && self.within_reach(position) {
            self.last_use = Some((position, TICKS_BETWEEN_USES));
            if around.allows(self, world, Attempt::Use(position)) {
                self.facts.push(Fact::Used(position));
            }
        }
        true
    }

    fn use_frame(
        &mut self,
        world: &mut World,
        around: &mut dyn Surroundings,
        use_item: &UseItem,
        out: &mut Vec<GamePacket>,
    ) -> bool {
        let position = use_item.position;
        let places_instead = self.pose.sneaking && self.inventory.held().is_some();
        let Some(frame) = world
            .block(position)
            .filter(|block| self.is_frame(*block) && around.has_frames())
            .filter(|_| !places_instead && self.game_mode != GameMode::Spectator)
        else {
            return false;
        };
        let is_new = !self.is_repeated(use_item) && self.within_reach(position);
        if is_new && self.can_edit_blocks() {
            self.last_use = Some((position, TICKS_BETWEEN_USES));
            if around.allows(self, world, Attempt::Use(position))
                && self.fill_or_turn(world, position, frame).is_some()
            {
                self.facts.push(Fact::Used(position));
            }
        }
        for position in [Some(position), neighbour(position, use_item.face)]
            .into_iter()
            .flatten()
        {
            send_block(world, position, out);
        }
        if self.game_mode != GameMode::Creative {
            self.push_slot(self.inventory.held_slot(), out);
        }
        true
    }

    fn fill_or_turn(&mut self, world: &mut World, position: [i32; 3], frame: u32) -> Option<()> {
        let data = match world.block_data(position) {
            Some(data) => NbtTag::clone(data),
            None => new_block_data(&self.blocks.state(frame)?.name)?,
        };
        if framed(&data).is_some() {
            world.set_block_data(position, turned(&data)?).ok()?;
            self.tell_framed(position, WORLD_EVENT_FRAME_TURNED);
            return Some(());
        }
        let held = self.inventory.held()?;
        let single = ItemStack {
            count: 1,
            ..held.clone()
        };
        let item = write_item(&single, &self.catalog).ok()?;
        let shown = showing(&self.blocks, frame, Some(&item))?;
        let filled = with_framed(&data, Some(item))?;
        world.set_block_data(position, filled).ok()?;
        if self.game_mode != GameMode::Creative {
            self.inventory.spend_held();
        }
        self.write_block(world, position, shown);
        self.tell_framed(position, WORLD_EVENT_FRAME_FILLED);
        Some(())
    }

    fn tell_framed(&mut self, position: [i32; 3], event: i32) {
        self.changed.push(position);
        self.effects.push(BlockEffect::Framed { position, event });
    }

    fn is_frame(&self, block: u32) -> bool {
        let state = self.blocks.state(block);
        state.is_some_and(|state| is_frame(&state.name))
    }

    fn take_from_frame(
        &mut self,
        world: &mut World,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        position: [i32; 3],
        out: &mut Vec<GamePacket>,
    ) -> bool {
        let Some(frame) = world
            .block(position)
            .filter(|block| self.is_frame(*block) && around.has_frames())
        else {
            return false;
        };
        let is_just_used = self.last_use.is_some_and(|(last, _)| last == position);
        let is_filled = world
            .block_data(position)
            .is_some_and(|data| framed(data).is_some());
        if !is_just_used && !is_filled {
            return false;
        }
        if !is_just_used && self.can_edit_blocks() && self.within_reach(position) {
            self.empty_frame(world, dropped, around, position, frame);
        }
        send_block(world, position, out);
        true
    }

    fn empty_frame(
        &mut self,
        world: &mut World,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        position: [i32; 3],
        frame: u32,
    ) -> Option<()> {
        let contents = dropped.contents_to_scatter(world, position)?;
        let is_free = self.game_mode == GameMode::Creative;
        let mut taken = BlockBreak {
            position,
            block: frame,
            positions: vec![position],
            drops: if is_free { Vec::new() } else { contents },
        };
        if !around.allows(self, world, Attempt::Break(&mut taken)) {
            return None;
        }
        let emptied = with_framed(world.block_data(position)?, None)?;
        world.set_block_data(position, emptied).ok()?;
        if let Some(plain) = showing(&self.blocks, frame, None) {
            self.write_block(world, position, plain);
        }
        self.last_use = Some((position, TICKS_BETWEEN_USES));
        self.tell_framed(position, WORLD_EVENT_FRAME_EMPTIED);
        dropped.scatter(position, taken.drops);
        Some(())
    }

    fn use_block(
        &mut self,
        world: &mut World,
        around: &mut dyn Surroundings,
        use_item: &UseItem,
        out: &mut Vec<GamePacket>,
    ) -> bool {
        let position = use_item.position;
        let places_instead = self.pose.sneaking && self.inventory.held().is_some();
        let Some((clicked, used)) = world
            .block(position)
            .filter(|_| !places_instead && self.game_mode != GameMode::Spectator)
            .and_then(|block| Some((block, used_block(&self.blocks, block, self.rotation[1])?)))
        else {
            return false;
        };
        let clicked_state = self.blocks.state(clicked);
        let has_berries = clicked_state.is_some_and(|state| is_berry_bush(&state.name));
        if has_berries && self.held_name() == Some(BONE_MEAL) {
            return false;
        }
        let other = [0, 1]
            .into_iter()
            .filter_map(|face| neighbour(position, face))
            .filter_map(|half| {
                let block = world.block(half)?;
                is_other_half(&self.blocks, clicked, block, half[1] > position[1])
                    .then_some((half, opened_like(&self.blocks, block, used.block)?))
            })
            .next();
        let is_new = !self.is_repeated(use_item) && self.within_reach(position);
        if is_new {
            self.last_use = Some((position, TICKS_BETWEEN_USES));
        }
        if is_new && around.allows(self, world, Attempt::Use(position)) {
            if used.block == clicked {
                self.changed.push(position);
            }
            let mut changed = Vec::new();
            for (position, block) in [(position, used.block)].into_iter().chain(other) {
                if let Some(previous) = self.write_block(world, position, block) {
                    changed.push((position, previous));
                }
            }
            if !changed.is_empty() {
                if has_berries {
                    self.fallen.push((position, clicked));
                }
                self.effects.push(BlockEffect::Used {
                    position,
                    sound: used.sound,
                    data: used.data,
                });
            }
            self.settle(world, changed, out);
        }
        for position in [
            Some(position),
            other.map(|(half, _)| half),
            neighbour(position, use_item.face),
        ]
        .into_iter()
        .flatten()
        {
            send_block(world, position, out);
        }
        true
    }

    fn place_block(
        &mut self,
        world: &mut World,
        around: &mut dyn Surroundings,
        use_item: &UseItem,
        out: &mut Vec<GamePacket>,
    ) {
        let Some(target) = neighbour(use_item.position, use_item.face) else {
            return;
        };
        let block = self
            .inventory
            .held()
            .filter(|held| held.network_id == use_item.held.network_id)
            .and_then(|held| match held.block_runtime_id.cast_unsigned() {
                0 => self.sign_of(held.network_id, use_item),
                block => Some(block),
            });
        if block.is_none()
            && self.inventory.held().is_some()
            && !self.is_repeated(use_item)
            && self.can_edit_blocks()
            && self.within_reach(use_item.position)
        {
            self.last_use = Some((use_item.position, TICKS_BETWEEN_USES));
            self.facts.push(Fact::Applied(Click {
                block: Some(use_item.position),
                face: use_item.face,
                is_answered: true,
            }));
        }
        let held_data = self.inventory.held().and_then(|held| held.nbt.as_ref());
        let is_filled = held_data.is_some_and(|data| holds_items(data));
        let is_box =
            |block| ContainerKind::of(&self.blocks, block) == Some(ContainerKind::ShulkerBox);
        let block = block.filter(|block| !is_filled || is_box(*block));
        let count = self.inventory.held().map(|held| held.count);
        let mut placed_sign = None;
        let mut is_placed = false;
        if let Some(block) = block
            && self.can_edit_blocks()
            && let Some(parts) = self.placement(world, block, use_item, target)
            && parts.iter().all(|(position, part)| {
                let boxes = self.collision.boxes(*part);
                self.within_reach(*position)
                    && !self.obstructs_player(*position, boxes, use_item.player_position)
                    && !around.is_occupied(*position, boxes)
            })
            && let Some(&(position, block)) = parts.first()
            && let placed = (BlockPlacement {
                position,
                block,
                positions: parts.iter().map(|(position, _)| *position).collect(),
            })
            && around.allows(self, world, Attempt::Place(&placed))
        {
            self.set_blocks(world, &parts, out);
            is_placed = world.block(position) == Some(block);
            if is_placed
                && ContainerKind::of(&self.blocks, block) == Some(ContainerKind::ShulkerBox)
                && let Some(held) = self.inventory.held()
            {
                let _ = world.set_block_data(position, box_data(held, use_item.face));
            }
            let held = self.inventory.held();
            if is_placed && let Some(title) = held.and_then(ItemStack::custom_name) {
                name_container(&self.blocks, world, position, title);
            }
            if is_placed && self.has_name(block, BED) {
                let colour = self.inventory.held().map_or(0, |held| held.metadata);
                for (half, _) in &parts {
                    let _ = world.set_block_data(*half, bed_data(colour));
                    send_block(world, *half, out);
                }
            }
            if is_placed {
                self.facts.push(Fact::Placed(placed));
            }
            placed_sign = parts
                .iter()
                .find(|(_, part)| is_sign(&self.blocks, *part))
                .map(|(position, _)| *position);
            for (position, _) in &parts {
                if let Some(partner) = join_chest(&self.blocks, world, *position) {
                    self.changed.push(partner);
                    send_block(world, partner, out);
                }
            }
        }
        if block.is_some_and(|block| upper_half(&self.blocks, block).is_some()) {
            for half in [target, use_item.position] {
                if let Some(above) = neighbour(half, FACE_UP) {
                    send_block(world, above, out);
                }
            }
        }
        if block.is_some_and(|block| self.has_name(block, BED)) {
            let side = Direction::from_yaw(self.rotation[1]).face();
            for foot in [target, use_item.position] {
                if let Some(head) = neighbour(foot, side) {
                    send_block(world, head, out);
                }
            }
        }
        send_block(world, target, out);
        send_block(world, use_item.position, out);
        if self.game_mode != GameMode::Creative {
            if is_placed {
                self.inventory.spend_held();
            }
            let is_expected = use_item.prediction == PREDICTED_SUCCESS;
            let is_known = is_placed == is_expected && count == Some(use_item.held.count);
            if !is_known {
                self.push_slot(self.inventory.held_slot(), out);
            }
        }
        if let Some(sign) = placed_sign {
            self.open_sign(world, sign, true, out);
        }
    }

    fn sign_of(&self, network_id: i32, use_item: &UseItem) -> Option<u32> {
        let mut items = self.items.iter();
        let item = items.find(|item| i32::from(item.runtime_id) == network_id)?;
        let placing = self.placing(use_item, use_item.position);
        sign_block(&self.blocks, &item.name, &placing)
    }

    fn placing(&self, use_item: &UseItem, target: [i32; 3]) -> Placing {
        Placing {
            face: use_item.face,
            clicked: use_item.clicked_position,
            feet: self.position,
            pitch: self.rotation[0],
            yaw: self.rotation[1],
            sneaking: self.pose.sneaking,
            target,
        }
    }

    fn has_name(&self, block: u32, name: &str) -> bool {
        let state = self.blocks.state(block);
        state.is_some_and(|state| state.name == name)
    }

    fn placement(
        &self,
        world: &World,
        block: u32,
        use_item: &UseItem,
        next: [i32; 3],
    ) -> Option<Vec<([i32; 3], u32)>> {
        let clicked = use_item.position;
        let name = self.blocks.state(block).map(|state| state.name.as_str());
        if use_item.face == 0 && name.is_some_and(is_skull) {
            return None;
        }
        let clicked_block = world.block(clicked)?;
        if clicked_block == world.air() {
            return None;
        }
        let floats = self.has_name(block, "minecraft:waterlily");
        let gives_way = |existing| {
            is_replaceable(&self.blocks, existing) && !(floats && is_water(&self.blocks, existing))
        };
        let target = if gives_way(clicked_block) {
            clicked
        } else {
            next
        };
        let placing = self.placing(use_item, target);
        let placed = if is_sign(&self.blocks, block) {
            block
        } else {
            oriented_block(&self.blocks, block, &placing)
        };
        let stacks_on_clicked = matches!(
            (use_item.face, self.half(clicked_block)),
            (1, Some("bottom")) | (0, Some("top"))
        );
        if stacks_on_clicked
            && let Some(double) = completed_slab(&self.blocks, clicked_block, placed)
        {
            return Some(vec![(clicked, double)]);
        }
        if let Some(taller) = stacked_snow(&self.blocks, clicked_block, placed) {
            return Some(vec![(clicked, taller)]);
        }
        let existing = world.block(target)?;
        if let Some(double) = merged_slab(&self.blocks, existing, placed)
            .or_else(|| stacked_snow(&self.blocks, existing, placed))
        {
            return Some(vec![(target, double)]);
        }
        if !gives_way(existing) {
            return None;
        }
        let block_at = |position| Some(world.block(position).unwrap_or(world.air()));
        let placed = if self.is_door(placed) {
            if use_item.face != FACE_UP && target != clicked {
                return None;
            }
            hinged_door(&self.blocks, &self.collision, placed, &placing, &block_at)?
        } else {
            placed
        };
        let upper = match upper_half(&self.blocks, placed) {
            Some(upper) => {
                let above = neighbour(target, FACE_UP)?;
                if !is_replaceable(&self.blocks, world.block(above)?) {
                    return None;
                }
                Some((above, upper))
            }
            None => None,
        };
        let around = |side| match upper {
            Some((_, upper)) if side == FACE_UP => Some(upper),
            _ => block_at(neighbour(target, side)?),
        };
        let placed = attached_block(&self.blocks, &self.collision, placed, &placing, &around)?;
        let placed = connected_block(&self.blocks, &self.collision, placed, &|side| {
            world.block(neighbour(target, side)?)
        });
        let head = match head_of_bed(&self.blocks, placed) {
            Some((side, head)) => {
                let beside = neighbour(target, side)?;
                let is_free = is_replaceable(&self.blocks, world.block(beside)?);
                let has_floor = [target, beside].into_iter().all(|half| {
                    let floor = neighbour(half, 0).and_then(|below| world.block(below));
                    floor.is_some_and(|floor| holds_bed(&self.blocks, &self.collision, floor))
                });
                if !is_free || !has_floor {
                    return None;
                }
                Some((beside, head))
            }
            None => None,
        };
        (placed != existing).then(|| {
            let halves = upper.into_iter().chain(head);
            [(target, placed)].into_iter().chain(halves).collect()
        })
    }

    fn is_door(&self, block: u32) -> bool {
        self.blocks
            .state(block)
            .is_some_and(|state| is_door(&state.name))
    }

    fn half(&self, block: u32) -> Option<&str> {
        self.blocks
            .state(block)?
            .states
            .get("minecraft:vertical_half")?
            .as_str()
    }

    fn on_block_action(
        &mut self,
        world: &mut World,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        action: &BlockAction,
        out: &mut Vec<GamePacket>,
    ) {
        match action.action {
            BLOCK_ACTION_START_BREAK | BLOCK_ACTION_CONTINUE_DESTROY => {
                self.swung = true;
                let face = u8::try_from(action.face).unwrap_or(u8::MAX);
                self.start_break(world, dropped, around, action.position, face, out);
            }
            BLOCK_ACTION_PREDICT_DESTROY => {
                self.finish_break(world, dropped, around, action.position, out)
            }
            BLOCK_ACTION_ABORT_BREAK | BLOCK_ACTION_STOP_BREAK => {
                self.digging.next = None;
                if self.digging.current.is_some_and(|dig| !dig.is_pending()) {
                    self.stop_digging();
                }
            }
            PLAYER_ACTION_STOP_SLEEPING => self.get_up(world, out),
            _ => {}
        }
    }

    pub(crate) fn stop_digging(&mut self) -> Option<BlockEffect> {
        let position = self.digging.current.take()?.target.position;
        let mended = BlockEffect::Mended { position };
        self.effects.push(mended);
        Some(mended)
    }

    fn mining_speed(&self, world: &World, block: u32) -> Option<f64> {
        let mining = self.mining.block(&self.blocks.state(block)?.name)?;
        let held = self.inventory.held();
        let terrain = Terrain {
            world,
            blocks: &self.blocks,
            collision: &self.collision,
        };
        let [x, y, z] = self.position;
        let eye = [x, y + self.pose.height() * EYE_HEIGHT_RATIO, z];
        let [helmet, ..] = self.inventory.armour();
        let conditions = MiningConditions {
            efficiency: efficiency(held),
            is_airborne: !terrain.supports(self.position, PLAYER_HALF_WIDTH),
            is_submerged: terrain.submerges(eye) && !has_aqua_affinity(&helmet.stack),
            haste: self.active.level_of(Effect::Haste),
            mining_fatigue: self.active.level_of(Effect::MiningFatigue),
        };
        let tool = held.and_then(|held| self.mining.tool(held.network_id));
        Some(progress_per_tick(mining, tool, conditions))
    }

    fn start_break(
        &mut self,
        world: &mut World,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        position: [i32; 3],
        face: u8,
        out: &mut Vec<GamePacket>,
    ) {
        if self.take_from_frame(world, dropped, around, position, out) {
            return;
        }
        if self.game_mode != GameMode::Survival {
            self.break_at_once(world, dropped, around, position, out);
            return;
        }
        let Some(block) = world.block(position).filter(|block| *block != world.air()) else {
            return;
        };
        let speed = self.mining_speed(world, block);
        let Some(speed) = speed.filter(|_| self.within_reach(position)) else {
            send_block(world, position, out);
            return;
        };
        if speed >= 1.0 {
            if self.digging.may_break() {
                self.digging.count_block();
                self.break_block(world, dropped, around, position, out);
            }
            return;
        }
        let target = Target {
            position,
            face,
            block,
        };
        match self.digging.current {
            Some(dig) if dig.target.position == position => {}
            Some(dig) if dig.is_pending() => self.digging.next = Some(target),
            _ => {
                self.stop_digging();
                self.begin_dig(target, speed);
            }
        }
    }

    fn begin_dig(&mut self, target: Target, speed: f64) {
        self.effects.push(BlockEffect::Cracking {
            position: target.position,
            progress_per_tick: speed,
            is_start: true,
        });
        let mut dig = Dig::new(target, speed);
        if self.digging.has_time() && !self.digging.has_broken() {
            dig.advance(speed);
        }
        self.digging.current = Some(dig);
    }

    fn dig(
        &mut self,
        world: &mut World,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        out: &mut Vec<GamePacket>,
    ) {
        let Some(mut dig) = self.digging.current.filter(|_| self.digging.has_time()) else {
            return;
        };
        let Target {
            position,
            face,
            block,
        } = dig.target;
        let speed = Some(block)
            .filter(|block| world.block(position) == Some(*block) && self.within_reach(position))
            .and_then(|block| self.mining_speed(world, block));
        let Some(speed) = speed else {
            self.stop_digging();
            if dig.is_pending() {
                send_block(world, position, out);
            }
            self.dig_next(world);
            return;
        };
        if speed.to_bits() != dig.speed.to_bits() {
            self.effects.push(BlockEffect::Cracking {
                position,
                progress_per_tick: speed,
                is_start: false,
            });
        }
        dig.advance(speed);
        if dig.is_hit() {
            self.effects.push(BlockEffect::Hit {
                position,
                block,
                face,
            });
        }
        self.digging.current = Some(dig);
        if dig.is_finished() {
            self.finish_dig(world, dropped, around, position, out);
        }
    }

    fn finish_dig(
        &mut self,
        world: &mut World,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        position: [i32; 3],
        out: &mut Vec<GamePacket>,
    ) {
        self.stop_digging();
        self.digging.count_block();
        self.break_block(world, dropped, around, position, out);
        self.dig_next(world);
    }

    fn dig_next(&mut self, world: &World) {
        if let Some(target) = self.digging.next.take()
            && world.block(target.position) == Some(target.block)
            && let Some(speed) = self.mining_speed(world, target.block)
        {
            self.begin_dig(target, speed);
        }
    }

    fn finish_break(
        &mut self,
        world: &mut World,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        position: [i32; 3],
        out: &mut Vec<GamePacket>,
    ) {
        self.swung = true;
        if self.take_from_frame(world, dropped, around, position, out) {
            return;
        }
        if self.game_mode != GameMode::Survival {
            self.break_at_once(world, dropped, around, position, out);
            return;
        }
        let block = world.block(position).filter(|block| *block != world.air());
        let speed = block.and_then(|block| self.mining_speed(world, block));
        if speed.is_some_and(|speed| speed >= 1.0) && self.digging.may_break() {
            self.digging.count_block();
            self.break_block(world, dropped, around, position, out);
            return;
        }
        let prediction = match &mut self.digging.current {
            Some(dig) if dig.target.position == position => dig.predict(),
            _ => {
                self.digging.next.take_if(|next| next.position == position);
                send_block(world, position, out);
                return;
            }
        };
        match prediction {
            Prediction::Finished => self.finish_dig(world, dropped, around, position, out),
            Prediction::Pending => {}
            Prediction::Refused => {
                self.stop_digging();
                send_block(world, position, out);
            }
        }
    }

    fn break_at_once(
        &mut self,
        world: &mut World,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        position: [i32; 3],
        out: &mut Vec<GamePacket>,
    ) {
        let held = self.inventory.held();
        let tool = held.and_then(|held| self.mining.tool(held.network_id));
        if tool.is_some_and(|tool| matches!(tool.kind, ToolKind::Sword | ToolKind::Weapon)) {
            send_block(world, position, out);
        } else {
            self.break_block(world, dropped, around, position, out);
        }
    }

    fn break_block(
        &mut self,
        world: &mut World,
        dropped: &mut DroppedItems,
        around: &mut dyn Surroundings,
        position: [i32; 3],
        out: &mut Vec<GamePacket>,
    ) {
        let air = world.air();
        let Some(block) = world.block(position).filter(|block| *block != air) else {
            return;
        };
        if self.can_edit_blocks()
            && self.within_reach(position)
            && let Some(contents) = dropped.contents_to_scatter(world, position)
        {
            let parts = self.broken_with(world, position);
            let mut broken = BlockBreak {
                position,
                block,
                positions: parts.clone(),
                drops: self.harvested(world, dropped, position),
            };
            if !around.allows(self, world, Attempt::Break(&mut broken)) {
                for part in parts {
                    send_block(world, part, out);
                }
                return;
            }
            let drops = broken.drops.clone();
            let needed = contents.len() + drops.len();
            let is_crowded = dropped.room(world, column_position(position)) < needed;
            if is_crowded && !drops.is_empty() && !self.inventory.has_room_for(&drops) {
                send_block(world, position, out);
                return;
            }
            let partner = partner(&self.blocks, world, position);
            let parts: Vec<_> = [
                Some(position),
                other_half_of_bed(&self.blocks, world, position),
            ]
            .into_iter()
            .flatten()
            .map(|part| (part, air))
            .collect();
            self.set_blocks(world, &parts, out);
            if world.block(position) != Some(block) {
                self.facts.push(Fact::Broke(broken));
                self.wear_tool(block, dropped);
                dropped.scatter(position, contents);
                if is_crowded {
                    for stack in &drops {
                        self.pick_up(stack, out);
                    }
                } else {
                    dropped.scatter(position, drops);
                }
            }
            if let Some(partner) = partner
                && separate_chest(world, partner)
            {
                self.changed.push(partner);
                send_block(world, partner, out);
            }
        }
        send_block(world, position, out);
    }

    fn broken_with(&self, world: &World, position: [i32; 3]) -> Vec<[i32; 3]> {
        let is_half = |other: &[i32; 3]| {
            let blocks = world.block(position).zip(world.block(*other));
            blocks.is_some_and(|(block, other)| are_halves(&self.blocks, block, other))
        };
        let across = other_half_of_bed(&self.blocks, world, position);
        let halves = [0, 1]
            .into_iter()
            .filter_map(|face| neighbour(position, face))
            .filter(is_half);
        let mut broken = [position].into_iter().chain(across).chain(halves).collect();
        self.add_fallen(world, &mut broken);
        broken
    }

    fn add_fallen(&self, world: &World, broken: &mut Vec<[i32; 3]>) {
        let air = world.air();
        let mut gone: BTreeSet<[i32; 3]> = broken.iter().copied().collect();
        let mut next = 0;
        while let Some(&origin) = broken.get(next) {
            next += 1;
            for position in (0..6).filter_map(|face| neighbour(origin, face)) {
                let around = |side| {
                    let beside = neighbour(position, side)?;
                    let is_gone = gone.contains(&beside);
                    if is_gone {
                        Some(air)
                    } else {
                        world.block(beside)
                    }
                };
                let falls = !gone.contains(&position)
                    && world.block(position).is_some_and(|block| {
                        !is_supported(&self.blocks, &self.collision, block, &around)
                    });
                if falls {
                    gone.insert(position);
                    broken.push(position);
                }
            }
        }
    }

    fn wear_tool(&mut self, broken: u32, dropped: &mut DroppedItems) {
        let state = self.blocks.state(broken);
        let mining = state.and_then(|state| self.mining.block(&state.name));
        if self.game_mode != GameMode::Survival
            || mining.is_none_or(|mining| mining.hardness <= 0.0)
        {
            return;
        }
        let Some(held) = self.inventory.held() else {
            return;
        };
        let Some(tool) = self.mining.tool(held.network_id) else {
            return;
        };
        let damage = held.damage();
        let blows = (blows_of_mining(tool), wear_of_tool(held));
        let worn = wear(held, tool.durability, blows, &mut || dropped.next_roll());
        if worn.is_none() {
            self.effects.push(self.broken_item());
        }
        self.inventory.replace_held(worn);
        self.worn = Some((self.inventory.held_slot(), damage));
    }

    pub(crate) fn broken_item(&self) -> BlockEffect {
        BlockEffect::Used {
            position: self.block_position(),
            sound: SOUND_TOOL_BREAK,
            data: 0,
        }
    }

    pub(crate) fn wear_weapon(
        &mut self,
        roll: &mut dyn FnMut() -> f64,
        out: &mut Vec<GamePacket>,
    ) -> bool {
        let held = self.inventory.held();
        let tool = held.and_then(|held| self.mining.tool(held.network_id));
        tool.map(blows_of_fighting)
            .is_some_and(|blows| self.damage_held(blows, roll, out))
    }

    pub(crate) fn damage_held(
        &mut self,
        blows: u32,
        roll: &mut dyn FnMut() -> f64,
        out: &mut Vec<GamePacket>,
    ) -> bool {
        let held = self.inventory.held().filter(|_| !self.is_invulnerable());
        let Some((held, tool)) = held.and_then(|held| {
            let tool = self.mining.tool(held.network_id)?;
            Some((held, tool))
        }) else {
            return false;
        };
        let worn = wear(held, tool.durability, (blows, wear_of_tool(held)), roll);
        if worn.as_ref() == Some(held) {
            return false;
        }
        let is_broken = worn.is_none();
        self.inventory.replace_held(worn);
        self.push_slot(self.inventory.held_slot(), out);
        is_broken
    }

    pub(crate) fn wear_armour(
        &mut self,
        base: f32,
        roll: &mut dyn FnMut() -> f64,
        out: &mut Vec<GamePacket>,
    ) -> bool {
        let blows = (base / DAMAGE_PER_ARMOUR_BLOW).floor().max(1.0) as u32;
        let mut is_broken = false;
        for (piece, worn_by) in self.inventory.armour().iter().enumerate() {
            let stack = &worn_by.stack;
            let Some(numbers) = self.armour.piece(stack.network_id) else {
                continue;
            };
            let blows = (blows, wear_of_armour(stack));
            let worn = wear(stack, numbers.durability, blows, roll);
            if worn.as_ref() == Some(stack) {
                continue;
            }
            is_broken |= worn.is_none();
            self.inventory.replace_armour(piece, worn);
            let slot = InventorySlot {
                window: WINDOW_ARMOUR,
                slot: u32::try_from(piece).unwrap_or_default(),
                item: self.inventory.armour()[piece].clone(),
                shield_runtime_id: self.inventory.shield_runtime_id(),
            };
            out.push(GamePacket::InventorySlot(Box::new(slot)));
        }
        is_broken
    }

    fn confirm_wear(&mut self, out: &mut Vec<GamePacket>) {
        let worn = self.worn.take();
        let Some((slot, damage)) = self.predicted_damage.take().or(worn) else {
            return;
        };
        let held = self.inventory.slot(usize::from(slot));
        let is_known = held.is_some_and(|held| held.damage() == damage);
        if !is_known {
            self.push_slot(slot, out);
        }
    }

    fn push_slot(&self, slot: u8, out: &mut Vec<GamePacket>) {
        if let Some(item) = self.inventory.instances().into_iter().nth(slot.into()) {
            out.push(self.inventory_slot(slot.into(), item));
        }
    }

    fn harvested(
        &self,
        world: &World,
        dropped: &mut DroppedItems,
        position: [i32; 3],
    ) -> Vec<ItemStack> {
        let block = world.block(position);
        let Some(state) = block.and_then(|block| self.blocks.state(block)) else {
            return Vec::new();
        };
        let held = self.inventory.held();
        let tool = held.and_then(|held| self.mining.tool(held.network_id));
        let mining = self.mining.block(&state.name);
        let data = world.block_data(position);
        let is_filled = data.is_some_and(|data| is_marked(data))
            && ContainerKind::at(&self.blocks, world, position) == Some(ContainerKind::ShulkerBox);
        if is_filled
            || self.game_mode != GameMode::Survival
            || !mining.is_some_and(|mining| mining.is_harvested_by(tool))
        {
            return Vec::new();
        }
        let harvest = Harvest::with(held, tool);
        let mut drops = drops_of(&self.mining, state, harvest, &mut || dropped.next_roll());
        if let Some(data) = world.block_data(position) {
            let design = |stack| with_design(&state.name, data, stack);
            drops = drops.into_iter().map(design).collect();
        }
        drops
    }

    fn scatter_fallen(&mut self, dropped: &mut DroppedItems) {
        for (position, block) in std::mem::take(&mut self.fallen) {
            if let Some(state) = self.blocks.state(block) {
                let harvest = Harvest::default();
                let drops = drops_of(&self.mining, state, harvest, &mut || dropped.next_roll());
                dropped.scatter(position, drops);
            }
        }
        for (position, stack) in std::mem::take(&mut self.spilled) {
            dropped.scatter(position, vec![stack]);
        }
    }

    fn set_blocks(
        &mut self,
        world: &mut World,
        parts: &[([i32; 3], u32)],
        out: &mut Vec<GamePacket>,
    ) {
        let Some((&(position, block), others)) = parts.split_first() else {
            return;
        };
        let Some(previous) = self.replace_block(world, position, block) else {
            return;
        };
        let mut replaced = vec![(position, previous)];
        for (position, block) in others {
            if let Some(previous) = self.write_block(world, *position, *block) {
                replaced.push((*position, previous));
            }
        }
        if block != world.air() {
            for (position, _) in &replaced {
                let _ = world.drain(*position);
            }
        }
        for (position, _) in replaced.iter().skip(1) {
            send_block(world, *position, out);
        }
        self.settle(world, replaced, out);
    }

    fn settle(
        &mut self,
        world: &mut World,
        mut replaced: Vec<([i32; 3], u32)>,
        out: &mut Vec<GamePacket>,
    ) {
        let air = world.air();
        while let Some((origin, removed)) = replaced.pop() {
            for position in (0..6).filter_map(|face| neighbour(origin, face)) {
                let around = |side| world.block(neighbour(position, side)?);
                let Some(block) = world.block(position).filter(|block| *block != air) else {
                    continue;
                };
                let previous = if is_supported(&self.blocks, &self.collision, block, &around) {
                    let connected = connected_block(&self.blocks, &self.collision, block, &around);
                    self.write_block(world, position, connected)
                } else {
                    let data = world.block_data(position);
                    let framed = data.filter(|_| self.is_frame(block));
                    let framed = framed.map(|data| framed_stack(data, &self.catalog));
                    let Ok(framed) = framed.transpose() else {
                        continue;
                    };
                    let fallen = self.replace_block(world, position, air);
                    if fallen.is_some() {
                        self.spilled
                            .extend(framed.flatten().map(|stack| (position, stack)));
                    }
                    let is_whole = !are_halves(&self.blocks, removed, block);
                    self.fallen
                        .extend(fallen.filter(|_| is_whole).map(|block| (position, block)));
                    fallen
                };
                if let Some(previous) = previous {
                    send_block(world, position, out);
                    replaced.push((position, previous));
                }
            }
        }
    }

    fn replace_block(&mut self, world: &mut World, position: [i32; 3], block: u32) -> Option<u32> {
        let previous = self.write_block(world, position, block)?;
        self.effects.push(if block == world.air() {
            BlockEffect::Broken {
                position,
                block: previous,
            }
        } else {
            BlockEffect::Placed { position, block }
        });
        Some(previous)
    }

    fn write_block(&mut self, world: &mut World, position: [i32; 3], block: u32) -> Option<u32> {
        let previous = world.block(position)?;
        let name = |block| self.blocks.state(block).map(|state| &state.name);
        if previous == block {
            return None;
        }
        let written = if name(previous) == name(block) {
            world.set_state(position, block)
        } else {
            world.set(position, block)
        };
        written.ok()?;
        if world.block_data(position).is_none() {
            self.add_block_data(world, position, block);
        }
        self.changed.push(position);
        Some(previous)
    }

    #[allow(clippy::cast_precision_loss)]
    fn within_reach(&self, position: [i32; 3]) -> bool {
        let [x, y, z] = self.position;
        let eye = [x, y + PLAYER_EYE_HEIGHT, z];
        let distance: f32 = position
            .iter()
            .zip(eye)
            .map(|(block, eye)| (*block as f32 + 0.5 - eye).powi(2))
            .sum();
        let reach = match self.game_mode {
            GameMode::Creative => MAX_REACH,
            _ => MAX_SURVIVAL_REACH,
        };
        distance <= reach * reach
    }

    #[must_use]
    pub fn occupies(&self, block: [i32; 3], boxes: &[CollisionBox]) -> bool {
        self.game_mode != GameMode::Spectator
            && self.is_alive()
            && body_intersects(self.position, self.pose.height(), block, boxes)
    }

    fn obstructs_player(
        &self,
        block: [i32; 3],
        boxes: &[CollisionBox],
        click_eye: [f32; 3],
    ) -> bool {
        if !self.occupies(block, boxes) {
            return false;
        }
        let [x, y, z] = click_eye;
        let click = [x, y - PLAYER_EYE_HEIGHT, z];
        let trusted = click.iter().all(|axis| axis.is_finite())
            && distance_squared(click, self.position) <= MAX_CLICK_DRIFT * MAX_CLICK_DRIFT;
        !trusted || body_intersects(click, self.pose.height(), block, boxes)
    }

    #[allow(clippy::cast_possible_truncation)]
    pub(crate) fn block_position(&self) -> [i32; 3] {
        self.position
            .map(|axis| axis.floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32)
    }
}

pub fn block_updates(
    world: &World,
    position: [i32; 3],
) -> impl Iterator<Item = GamePacket> + use<> {
    let data = world.block_data(position).map(|data| {
        GamePacket::BlockActorData(BlockActorData {
            position,
            data: visible_block_data(data),
        })
    });
    [world.block(position), world.second_layer(position)]
        .into_iter()
        .zip(0..)
        .filter_map(move |(block, layer)| {
            Some(GamePacket::UpdateBlock(UpdateBlock {
                position,
                block: block?,
                flags: UPDATE_BLOCK_NETWORK,
                layer,
            }))
        })
        .chain(data)
}

fn send_block(world: &World, position: [i32; 3], out: &mut Vec<GamePacket>) {
    out.extend(block_updates(world, position));
}

pub(crate) fn neighbour([x, y, z]: [i32; 3], face: u8) -> Option<[i32; 3]> {
    let offset = match face {
        0 => [0, -1, 0],
        1 => [0, 1, 0],
        2 => [0, 0, -1],
        3 => [0, 0, 1],
        4 => [-1, 0, 0],
        5 => [1, 0, 0],
        _ => return None,
    };
    Some([
        x.checked_add(offset[0])?,
        y.checked_add(offset[1])?,
        z.checked_add(offset[2])?,
    ])
}

#[allow(clippy::cast_precision_loss)]
fn body_intersects(
    [x, y, z]: [f32; 3],
    height: f32,
    block: [i32; 3],
    boxes: &[CollisionBox],
) -> bool {
    let body = [
        (x - PLAYER_HALF_WIDTH, x + PLAYER_HALF_WIDTH),
        (y, y + height),
        (z - PLAYER_HALF_WIDTH, z + PLAYER_HALF_WIDTH),
    ];
    boxes.iter().any(|shape| {
        (0..3).all(|axis| {
            let (low, high) = body[axis];
            let block = block[axis] as f32;
            low + BODY_MARGIN < block + shape.max[axis]
                && high - BODY_MARGIN > block + shape.min[axis]
        })
    })
}

fn distance_squared(left: [f32; 3], right: [f32; 3]) -> f32 {
    left.iter()
        .zip(right)
        .map(|(left, right)| (left - right).powi(2))
        .sum()
}

pub(crate) fn player_flags(bed: Option<[i32; 3]>) -> (u32, MetadataValue) {
    let flags = bed.map_or(0, |_| PLAYER_FLAG_SLEEPING);
    (METADATA_PLAYER_FLAGS, MetadataValue::Byte(flags))
}

pub(crate) fn bed_position(head: [i32; 3]) -> (u32, MetadataValue) {
    (METADATA_BED_POSITION, MetadataValue::BlockPosition(head))
}

pub(crate) fn actor_flags(pose: Pose, is_invisible: bool) -> impl Iterator<Item = u32> {
    let flags = [
        (pose.sneaking, ACTOR_FLAG_SNEAKING),
        (pose.sprinting, ACTOR_FLAG_SPRINTING),
        (pose.swimming, ACTOR_FLAG_SWIMMING),
        (pose.gliding, ACTOR_FLAG_GLIDING),
        (pose.crawling, ACTOR_FLAG_CRAWLING),
        (pose.using_item, ACTOR_FLAG_USING_ITEM),
        (pose.burning, ACTOR_FLAG_ON_FIRE),
        (is_invisible, ACTOR_FLAG_INVISIBLE),
    ];
    let active = flags.into_iter().filter(|(is_active, _)| *is_active);
    active.map(|(_, flag)| flag)
}

fn is_charged_crossbow(name: Option<&str>, held: &ItemStack) -> bool {
    name == Some("minecraft:crossbow") && held.charged().is_some()
}

fn no_request() -> StackRequest {
    StackRequest {
        id: 0,
        actions: Vec::new(),
    }
}
