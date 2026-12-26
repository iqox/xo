#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod attempt;
mod bed;
mod blast;
mod block_drops;
mod camera;
mod chat;
mod chest_menu;
mod chunks;
mod combat;
mod commands;
mod connection;
mod consumable;
mod container;
mod custom;
mod custom_block;
mod data;
mod display;
mod dropped_item;
mod effect;
mod enchanting;
mod experience;
mod fact;
mod fall;
mod falling;
mod firework;
mod form;
mod frame;
mod furnace;
mod generators;
mod hall;
mod health;
mod hit;
mod hunger;
mod interaction;
mod inventory;
mod level;
mod map_picture;
mod menu_window;
mod mining;
mod module;
mod modules;
mod note;
mod options;
mod pace;
mod painting;
mod particle;
mod placement;
mod projectile;
mod puppet;
mod recipe;
mod record;
mod replay;
mod replay_skin;
mod reply;
mod schedule;
mod scores;
mod screen;
mod session;
mod setup;
mod sign;
mod station;
mod stored_item;
mod structure;
mod support;
mod terrain;
mod timer;
mod turning;
mod weather;
mod zone;
mod zones;

pub use attempt::{Attempt, BlockBreak, BlockPlacement, ChatLine, Surroundings};
pub use bed::Bed;
pub use blast::{Blast, MAX_BLAST_POWER, Reached};
pub use block_drops::{Harvest, drops_of, picked_item};
pub use camera::{
    CameraView, Fade, InputLock, LONGEST_SCENE_STEP_TICKS, MAX_SCENE_STEPS, MAX_TRAVEL_VIEWS,
    Perspective, Scene,
};
pub use chat::{
    CHAT_BURST, CHAT_PER_SECOND, COMMAND_BURST, COMMANDS_PER_SECOND, MAX_CHAT_CHARACTERS,
    clean_message,
};
pub use chest_menu::{ChestMenu, Rows};
pub use chunks::{CHUNKS_PER_TICK, ChunkView, MAX_CHUNKS_PER_TICK};
pub use combat::{ATTACK_DELAY_TICKS, Cause, Combat, Damage, Death, HARM_PER_BLOCK, SAFE_FALL};
pub use commands::{MAX_FILLED_BY_COMMAND, MAX_GIVEN_ITEMS, vanilla_commands};
pub use connection::connected_block;
pub use container::{CONTAINER_SLOTS, Containers};
pub use custom::{CustomItem, MAX_CUSTOM_BLOCKS, MAX_CUSTOM_ITEMS, MAX_CUSTOM_STATES};
pub use custom_block::{BlockLook, BlockValue, CustomBlock, MAX_BLOCK_STATES};
pub use data::{
    Action, Applied, Change, ChangeAnswer, DataAnswer, DataError, DataOutcome, DataRequest,
    DataValue, Edit, Found, Key, Ledger, LedgerError, MAX_CHANGE_STEPS, MAX_KEY_BYTES,
    MAX_RECORD_BYTES, MAX_WORDS_BYTES, Number, NumberedChange, Owner, ReadAnswer, Record, Standing,
    Step, StoredValue, Words, answer_requests,
};
pub use display::{
    Display, FIRST_DISPLAY_ID, MAX_DISPLAY_SCALE, MAX_DISPLAY_TEXT_BYTES, MAX_DISPLAYS, Touch,
};
pub use dropped_item::{
    DROPPED_ITEM_LIFE_TICKS, DROPPED_ITEM_SIZE, DroppedItem, DroppedItems, FIRST_DROPPED_ITEM_ID,
    MAX_DROPPED_ITEMS_PER_CHUNK, SCATTERED_PICKUP_DELAY, THROWN_PICKUP_DELAY,
};
pub use effect::{ActiveEffect, Effect, LONGEST_EFFECT_TICKS};
pub use enchanting::{
    enchantment_fits, enchantment_name, enchantment_named, enchantment_rivals,
    highest_enchantment_level,
};
pub use experience::{Experience, HIGHEST_LEVEL};
pub use fact::Click;
pub use falling::{FIRST_FALLING_BLOCK_ID, MAX_FALLING_BLOCKS};
pub use firework::{
    Burst, BurstShape, Dye, Firework, MAX_BURST_COLOURS, MAX_FIREWORK_BURSTS, MAX_FIREWORK_FLIGHT,
};
pub use form::{
    Answers, BUSY_CLIENT_PATIENCE_TICKS, Confirm, MAX_PENDING_FORMS, Menu, Question, Questions,
};
pub use furnace::Furnace;
pub use generators::{FLAT_GENERATOR, GeneratorBlocks, GeneratorPlans, Generators};
pub use hall::{
    Hall, HallControl, HallDoors, HallError, HallEvent, HallNews, HallOrder, HallPlace, HallPlan,
    MAX_HALL_RESTARTS, MAX_HALLS, OpenHall, Start,
};
pub use health::{
    DEFAULT_MAX_HEALTH, HIGHEST_MAX_HEALTH, KILL_CREDIT_TICKS, RESPAWN_PROTECTION_TICKS,
};
pub use hit::{PUSH, REACH};
pub use hunger::{FULL_FOOD, HIGHEST_EXHAUSTION, Hunger};
pub use interaction::{STONE_BUTTON_TICKS, UsedBlock, WOODEN_BUTTON_TICKS, used_block};
pub use inventory::{
    ARMOUR_SLOTS, CREATED_OUTPUT_SLOT, GRID_SLOTS, HOTBAR_SLOTS, INVENTORY_SLOTS, InventoryItems,
    OFFHAND_PROTOCOL_SLOT, PlayerInventory,
};
pub use level::{
    COLUMNS_LOADED_AHEAD, Caller, Control, CopyError, CopyNumbers, Dispatch, EMPTY_COPY_TICKS,
    EditError, JournalEntry, LISTED_PLAYERS_SHOWN, Level, LevelEvent, LevelSettings, LoadedPlayer,
    MAX_BLOCK_EFFECTS_PER_TICK, MAX_BLOCK_UPDATES_PER_CHUNK, MAX_CHANGED_BLOCKS, MAX_FILLED_BLOCKS,
    MAX_KEPT_COLUMNS, MAX_LOADING_COLUMNS, MAX_LOADING_PLAYERS, MAX_OTHER_WORLDS,
    MAX_RECENT_PLAYERS, MAX_WAITING_DATA_REQUESTS, Order, PlaybackId, PlayerControl, PlayerId,
    PlayerProfile, RecordingId, Report, SAVE_INTERVAL_TICKS, SavedPlayer, ServerRequest, Stage,
    TICKS_PER_SECOND, TIME_INTERVAL_TICKS, Traveller, UNLOAD_INTERVAL_TICKS, UnsavedLevel,
    UnsavedPlayer, VOID_DEPTH, join_packets, keep_last_movements,
};
pub use map_picture::{MAX_MAP_PICTURES, MapPicture};
pub use mining::{
    MAX_BLOCKS_PER_INPUT, MAX_LATE_INPUTS, MiningConditions, TICKS_BETWEEN_HITS, progress_per_tick,
};
pub use module::{Decision, Module, PlayerView};
pub use modules::Modules;
pub use note::Note;
pub use options::{MAX_OPTIONS_NAME_BYTES, ModuleOptions, OptionPlans};
pub use pace::{ChunkPace, INITIAL_WINDOW_BYTES, MAX_QUEUE_MS, MAX_WINDOW_BYTES, MIN_WINDOW_BYTES};
pub use painting::{FIRST_PAINTING_ID, MAX_PAINTINGS_PER_CHUNK, MOTIVES, Motive, Painting};
pub use particle::{MAX_PARTICLE_NAME_BYTES, MAX_PARTICLE_VARIABLES, Particle};
pub use placement::{
    Placing, REPLACEABLE_BLOCKS, completed_slab, hinged_door, is_replaceable, merged_slab,
    oriented_block, stacked_snow, upper_half,
};
pub use projectile::{
    Aim, FIRST_PROJECTILE_ID, Impact, MAX_AIM_DISTANCE, MAX_PROJECTILE_SPEED,
    MAX_PROJECTILE_STAY_TICKS, MAX_PROJECTILES, PROJECTILE_LIFE_TICKS, Projectile, Struck,
};
pub use puppet::{FIRST_PUPPET_ID, MAX_PUPPET_DELAY, MAX_PUPPETS, Puppet, PuppetError, Steering};
pub use recipe::{
    Ingredient, KnownIngredient, KnownRecipe, Product, Recipe, RecipeBook, RecipeError,
};
pub use record::{AccountKey, Home, PlayerRecord, RECORD_VERSION, RecordError};
pub use replay::{
    MAX_REPLAY_BYTES, MAX_REPLAY_SPEED, MAX_REPLAY_TICKS, MAX_REPLAYS, Replay, ReplayError,
};
pub use reply::{Phrase, Reply};
pub use schedule::{
    BUSY_TICKS, MAX_BLOCKS_PER_TICK, MAX_DUE_BLOCKS_PER_TICK, MAX_SCHEDULED_BLOCKS,
    MAX_SETTLED_BLOCKS,
};
pub use screen::{BarColour, BarStyle, BossBar, MAX_SIDEBAR_LINES, Sidebar, Sound, Title};
pub use session::{
    BlockEffect, FULL_AIR, INPUTS_BEFORE_ANOTHER_CORRECTION, INTERFACE_SLOTS, LOW_POSE_HEIGHT,
    MAX_AIR_SUPPLY, MAX_CLICK_DRIFT, MAX_MOVE_DISTANCE, MAX_SAVED_MOVE_BLOCKS,
    MOVE_BLOCKS_PER_TICK, PlayOutcome, PlaySession, PlaySettings, Pose, REMEMBERED_POSITIONS,
    RESYNC_DISTANCE, SNEAKING_HEIGHT, TICKS_BETWEEN_USES, WINDOW_ARMOUR, WINDOW_INTERFACE,
    WINDOW_INVENTORY, WINDOW_OFFHAND, block_updates,
};
pub use setup::{Feature, Setup, SetupError, read_pack};
pub use sign::{MAX_SIGN_CHARACTERS, sign_block};
pub use station::{Craft, Crafted, Craftwork, EnchantOffer, MAX_ENCHANT_OFFERS, Station};
pub use structure::{
    MAX_STRUCTURE_BYTES, MAX_STRUCTURE_PALETTE, Mirror, Structure, StructureError,
};
pub use support::{attached_block, is_supported};
pub use terrain::{PropertyValue, Terrain};
pub use timer::{Cooldown, TimerId, seconds};
pub use weather::{FIRST_LIGHTNING_ID, Weather};
pub use xo_pack::{MAX_PACK_BYTES, Pack};
pub use xo_protocol::{Enchantment, GameMode, ItemStack, Skin};
pub use xo_world::WorldError;
pub use zone::Zone;
pub use zones::{Breaking, ZoneRules, Zones};
