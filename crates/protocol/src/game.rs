use std::collections::BTreeMap;
use std::sync::Arc;

use bytes::{Bytes, BytesMut};
use xo_binary::{Reader, Writer};
use xo_nbt::{NbtEncoding, NbtTag};

use crate::actor::{
    ActorEvent, AddActor, AddItemActor, AddPainting, SetActorData, SetActorMotion, TakeItemActor,
    UpdateAbilities, UpdateAttributes, write_ability_data, write_actor_event, write_add_actor,
    write_add_item_actor, write_add_painting, write_set_actor_data, write_set_actor_motion,
    write_take_item_actor, write_update_attributes,
};
use crate::biome::{BiomeDefinition, write_biome_definitions};
use crate::camera::{
    CameraInstruction, CameraPreset, CameraShake, write_camera_instruction, write_camera_presets,
    write_camera_shake,
};
use crate::combat::{
    DeathInfo, MobEffect, PlayerAction, Respawn, read_player_action, read_respawn,
    write_death_info, write_mob_effect, write_respawn,
};
use crate::command::{
    AvailableCommand, CommandOutput, CommandRequest, read_command_request,
    write_available_commands, write_command_output,
};
use crate::effect::{
    BlockEvent, WorldEvent, WorldSound, write_block_event, write_world_event, write_world_sound,
};
use crate::error::ProtocolError;
use crate::handshake::{ID_PLAY_STATUS, PlayStatus};
use crate::header::PacketHeader;
use crate::interaction::{
    BlockActorData, InventoryTransaction, MovePlayer, OpenSign, PlayerAuthInput, UpdateBlock,
    UpdateBlockSynced, read_block_actor_data, read_block_pick_request, read_inventory_transaction,
    read_player_auth_input, write_block_actor_data, write_move_player, write_open_sign,
    write_update_block, write_update_block_synced,
};
use crate::interface::{
    BossEvent, Emote, FormRequest, FormResponse, ItemCooldown, NetworkStackLatency, PlaySound,
    ScoreChange, SetDisplayObjective, SetHud, SetTitle, SpawnParticle, StopSound, ToastRequest,
    Transfer, read_emote, read_form_response, read_network_stack_latency, write_boss_event,
    write_emote, write_form_request, write_item_cooldown, write_network_stack_latency,
    write_play_sound, write_set_display_objective, write_set_hud, write_set_score, write_set_title,
    write_spawn_particle, write_stop_sound, write_toast_request, write_transfer,
};
use crate::inventory::{
    ContainerClose, ContainerOpen, ContainerSetData, EnchantOption, Interact, InventoryContent,
    InventorySlot, MobEquipment, StackRequest, StackResponse, read_container_close, read_interact,
    read_item_stack_request, read_mob_equipment, write_container_close, write_container_open,
    write_container_set_data, write_enchant_options, write_inventory_content, write_inventory_slot,
    write_item_stack_response,
};
use crate::item::{
    BlockEntry, CreativeContent, ItemEntry, VoxelShapes, write_creative_content,
    write_item_registry, write_len, write_voxel_shapes,
};
use crate::map::{MapItemData, read_map_info_request, write_map_item_data};
use crate::pack::{
    ID_RESOURCE_PACK_CHUNK_DATA, ID_RESOURCE_PACK_DATA_INFO, PackOffer, ResourcePackChunkData,
    ResourcePackDataInfo, write_resource_pack_chunk_data, write_resource_pack_data_info,
    write_resource_packs_info, write_stacked_packs,
};
use crate::player::{
    AddPlayer, Animate, HeldItemUpdate, MobArmourEquipment, MoveActorAbsolute, PlayerList,
    RemoveActor, write_add_player, write_animate, write_held_item_update,
    write_mob_armour_equipment, write_move_actor_absolute, write_player_list,
};
use crate::recipe::{CraftingData, write_crafting_data};
use crate::text::{Text, read_text, write_text};

const SPAWN_OF_WORLD: i32 = 1;
const OVERWORLD: i32 = 0;
pub const ID_RESOURCE_PACKS_INFO: u16 = 6;
pub const ID_RESOURCE_PACK_STACK: u16 = 7;
pub const ID_RESOURCE_PACK_CLIENT_RESPONSE: u16 = 8;
pub const ID_TEXT: u16 = 9;
pub const ID_SET_TIME: u16 = 10;
pub const ID_START_GAME: u16 = 11;
pub const ID_ADD_PLAYER: u16 = 12;
pub const ID_ADD_ACTOR: u16 = 13;
pub const ID_ADD_PAINTING: u16 = 22;
pub const ID_REMOVE_ACTOR: u16 = 14;
pub const ID_ADD_ITEM_ACTOR: u16 = 15;
pub const ID_TAKE_ITEM_ACTOR: u16 = 17;
pub const ID_ACTOR_EVENT: u16 = 27;
pub const ID_SET_ACTOR_MOTION: u16 = 40;
pub const ID_MOVE_ACTOR_ABSOLUTE: u16 = 18;
pub const ID_MOVE_PLAYER: u16 = 19;
pub const ID_MOB_ARMOUR_EQUIPMENT: u16 = 32;
pub const ID_ANIMATE: u16 = 44;
pub const ID_BLOCK_ACTOR_DATA: u16 = 56;
pub const ID_SET_PLAYER_GAME_TYPE: u16 = 62;
pub const ID_PLAYER_LIST: u16 = 63;
pub const ID_CLIENTBOUND_MAP_ITEM_DATA: u16 = 67;
pub const ID_MAP_INFO_REQUEST: u16 = 68;
pub const ID_AVAILABLE_COMMANDS: u16 = 76;
pub const ID_COMMAND_REQUEST: u16 = 77;
pub const ID_COMMAND_OUTPUT: u16 = 79;
pub const ID_UPDATE_ATTRIBUTES: u16 = 29;
pub const ID_SET_ACTOR_DATA: u16 = 39;
pub const ID_UPDATE_ABILITIES: u16 = 187;
pub const ID_UPDATE_BLOCK: u16 = 21;
pub const ID_UPDATE_BLOCK_SYNCED: u16 = 110;
pub const ID_WORLD_EVENT: u16 = 25;
pub const ID_BLOCK_EVENT: u16 = 26;
pub const ID_OPEN_SIGN: u16 = 303;
pub const ID_INVENTORY_TRANSACTION: u16 = 30;
pub const ID_MOB_EQUIPMENT: u16 = 31;
pub const ID_BLOCK_PICK_REQUEST: u16 = 34;
pub const ID_INTERACT: u16 = 33;
pub const ID_SET_SPAWN_POSITION: u16 = 43;
pub const ID_EMOTE: u16 = 138;
pub const ID_SET_HUD: u16 = 308;
pub const ID_CONTAINER_OPEN: u16 = 46;
pub const ID_CONTAINER_CLOSE: u16 = 47;
pub const ID_INVENTORY_CONTENT: u16 = 49;
pub const ID_INVENTORY_SLOT: u16 = 50;
pub const ID_CONTAINER_SET_DATA: u16 = 51;
pub const ID_CRAFTING_DATA: u16 = 52;
pub const ID_LEVEL_CHUNK: u16 = 58;
pub const ID_BIOME_DEFINITION_LIST: u16 = 122;
pub const ID_REQUEST_CHUNK_RADIUS: u16 = 69;
pub const ID_CHUNK_RADIUS_UPDATED: u16 = 70;
pub const ID_SET_LOCAL_PLAYER_AS_INITIALISED: u16 = 113;
pub const ID_NETWORK_CHUNK_PUBLISHER_UPDATE: u16 = 121;
pub const ID_WORLD_SOUND: u16 = 123;
pub const ID_CREATIVE_CONTENT: u16 = 145;
pub const ID_PLAYER_AUTH_INPUT: u16 = 144;
pub const ID_PLAYER_ENCHANT_OPTIONS: u16 = 146;
pub const ID_ITEM_STACK_REQUEST: u16 = 147;
pub const ID_ITEM_STACK_RESPONSE: u16 = 148;
pub const ID_ITEM_REGISTRY: u16 = 162;
pub const ID_JIGSAW_STRUCTURE_DATA: u16 = 313;
pub const ID_VOXEL_SHAPES: u16 = 337;
pub const ID_SET_TITLE: u16 = 88;
pub const ID_SET_DISPLAY_OBJECTIVE: u16 = 107;
pub const ID_REMOVE_OBJECTIVE: u16 = 106;
pub const ID_SET_SCORE: u16 = 108;
pub const ID_BOSS_EVENT: u16 = 74;
pub const ID_TOAST_REQUEST: u16 = 186;
pub const ID_ITEM_COOLDOWN: u16 = 176;
pub const ID_PLAY_SOUND: u16 = 86;
pub const ID_STOP_SOUND: u16 = 87;
pub const ID_SPAWN_PARTICLE: u16 = 118;
pub const ID_TRANSFER: u16 = 85;
pub const ID_FORM_REQUEST: u16 = 100;
pub const ID_FORM_RESPONSE: u16 = 101;
pub const ID_CLOSE_FORMS: u16 = 310;
pub const ID_NETWORK_STACK_LATENCY: u16 = 115;
pub const ID_MOB_EFFECT: u16 = 28;
pub const ID_PLAYER_ACTION: u16 = 36;
pub const ID_RESPAWN: u16 = 45;
pub const ID_DEATH_INFO: u16 = 189;
pub const ID_CAMERA_SHAKE: u16 = 159;
pub const ID_INPUT_LOCKS: u16 = 196;
pub const ID_CAMERA_PRESETS: u16 = 198;
pub const ID_CAMERA_INSTRUCTION: u16 = 300;
const DAYLIGHT_CYCLE_RULE: &str = "dodaylightcycle";
const BOOLEAN_RULE: u32 = 1;

pub const MAX_PACK_RESPONSE_NAME_BYTES: usize = 64;
pub const MAX_PACKS_TO_DOWNLOAD: usize = 256;
pub const MAX_PACK_ID_BYTES: usize = 256;
pub const SUB_CHUNKS_PER_COLUMN: usize = 24;
pub const PLAINS_BIOME: i32 = 1;
pub const MAX_SUB_CHUNK_COUNT: u32 = 64;

const JIGSAW_SECTIONS: [&str; 4] = ["jigsaws", "processors", "structure_sets", "template_pools"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GameMode {
    Survival,
    Creative,
    Adventure,
    Spectator,
}

impl GameMode {
    #[must_use]
    pub const fn from_wire(raw: i32) -> Option<Self> {
        match raw {
            0 => Some(Self::Survival),
            1 => Some(Self::Creative),
            2 => Some(Self::Adventure),
            6 => Some(Self::Spectator),
            _ => None,
        }
    }

    #[must_use]
    pub const fn to_wire(self) -> i32 {
        match self {
            Self::Survival => 0,
            Self::Creative => 1,
            Self::Adventure => 2,
            Self::Spectator => 6,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Survival => "Survival",
            Self::Creative => "Creative",
            Self::Adventure => "Adventure",
            Self::Spectator => "Spectator",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PackResponse {
    Refused,
    SendPacks(Vec<String>),
    HaveAllPacks,
    Completed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResourcePackStack {
    pub offer: Arc<PackOffer>,
    pub base_game_version: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResourcePackClientResponse {
    pub response: PackResponse,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StartGame {
    pub entity_unique_id: i64,
    pub entity_runtime_id: u64,
    pub player_game_mode: GameMode,
    pub player_position: [f32; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub world_seed: i64,
    pub dimension: i32,
    pub generator: i32,
    pub world_game_mode: GameMode,
    pub hardcore: bool,
    pub difficulty: i32,
    pub world_spawn: [i32; 3],
    pub achievements_disabled: bool,
    pub day_cycle_lock_time: i32,
    pub daylight_cycle: bool,
    pub multiplayer_game: bool,
    pub lan_broadcast: bool,
    pub xbox_live_broadcast_mode: i32,
    pub platform_broadcast_mode: i32,
    pub commands_enabled: bool,
    pub texture_packs_required: bool,
    pub player_permissions: u8,
    pub server_chunk_tick_radius: i32,
    pub persona_disabled: bool,
    pub custom_skins_disabled: bool,
    pub emote_chat_muted: bool,
    pub base_game_version: String,
    pub new_nether: bool,
    pub chat_restriction_level: u8,
    pub disable_player_interactions: bool,
    pub level_id: String,
    pub world_name: String,
    pub rewind_history_size: i32,
    pub server_authoritative_block_breaking: bool,
    pub time: i64,
    pub custom_blocks: Arc<[BlockEntry]>,
    pub multiplayer_correlation_id: String,
    pub server_authoritative_inventory: bool,
    pub game_version: String,
    pub client_side_generation: bool,
    pub block_network_ids_are_hashes: bool,
    pub server_authoritative_sound: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RequestChunkRadius {
    pub radius: i32,
    pub max_radius: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChunkRadiusUpdated {
    pub radius: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetworkChunkPublisherUpdate {
    pub position: [i32; 3],
    pub radius: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LevelChunk {
    pub x: i32,
    pub z: i32,
    pub sub_chunk_count: u32,
    pub payload: Bytes,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SetLocalPlayerAsInitialised {
    pub runtime_id: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RawPacket {
    pub id: u16,
    pub payload: Bytes,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GamePacket {
    ResourcePacksInfo(Arc<PackOffer>),
    ResourcePackStack(ResourcePackStack),
    ResourcePackClientResponse(ResourcePackClientResponse),
    ResourcePackDataInfo(Box<ResourcePackDataInfo>),
    ResourcePackChunkData(ResourcePackChunkData),
    JigsawStructureData,
    VoxelShapes(Arc<VoxelShapes>),
    BiomeDefinitionList(Arc<[BiomeDefinition]>),
    StartGame(Box<StartGame>),
    SetTime(i32),
    ItemRegistry(Arc<[ItemEntry]>),
    RequestChunkRadius(RequestChunkRadius),
    ChunkRadiusUpdated(ChunkRadiusUpdated),
    NetworkChunkPublisherUpdate(NetworkChunkPublisherUpdate),
    LevelChunk(LevelChunk),
    PlayStatus(PlayStatus),
    CreativeContent(Arc<CreativeContent>),
    CraftingData(Arc<CraftingData>),
    SetLocalPlayerAsInitialised(SetLocalPlayerAsInitialised),
    Interact(Interact),
    MobEquipment(MobEquipment),
    BlockPickRequest([i32; 3]),
    ContainerOpen(ContainerOpen),
    ContainerClose(ContainerClose),
    ContainerSetData(ContainerSetData),
    InventoryContent(Box<InventoryContent>),
    PlayerEnchantOptions(Vec<EnchantOption>),
    ItemStackRequest(Vec<StackRequest>),
    ItemStackResponse(Vec<StackResponse>),
    PlayerAuthInput(Box<PlayerAuthInput>),
    InventoryTransaction(InventoryTransaction),
    UpdateBlock(UpdateBlock),
    UpdateBlockSynced(UpdateBlockSynced),
    BlockActorData(BlockActorData),
    MovePlayer(MovePlayer),
    SetActorData(SetActorData),
    UpdateAbilities(UpdateAbilities),
    UpdateAttributes(UpdateAttributes),
    PlayerList(PlayerList),
    AddPlayer(Box<AddPlayer>),
    MoveActorAbsolute(MoveActorAbsolute),
    RemoveActor(RemoveActor),
    AddActor(Box<AddActor>),
    AddPainting(AddPainting),
    AddItemActor(Box<AddItemActor>),
    TakeItemActor(TakeItemActor),
    ActorEvent(ActorEvent),
    SetActorMotion(SetActorMotion),
    Animate(Animate),
    HeldItemUpdate(Box<HeldItemUpdate>),
    MobArmourEquipment(Box<MobArmourEquipment>),
    WorldEvent(WorldEvent),
    WorldSound(WorldSound),
    BlockEvent(BlockEvent),
    OpenSign(OpenSign),
    InventorySlot(Box<InventorySlot>),
    Text(Text),
    SetPlayerGameType(GameMode),
    AvailableCommands(Vec<AvailableCommand>),
    CommandRequest(Box<CommandRequest>),
    CommandOutput(Box<CommandOutput>),
    SetTitle(SetTitle),
    SetDisplayObjective(SetDisplayObjective),
    RemoveObjective(&'static str),
    SetScore(Vec<ScoreChange>),
    MobEffect(MobEffect),
    PlayerAction(PlayerAction),
    Respawn(Respawn),
    DeathInfo(DeathInfo),
    BossEvent(BossEvent),
    ToastRequest(ToastRequest),
    ItemCooldown(ItemCooldown),
    PlaySound(PlaySound),
    StopSound(StopSound),
    SpawnParticle(SpawnParticle),
    Transfer(Transfer),
    SetSpawnPosition([i32; 3]),
    SetHud(SetHud),
    Emote(Emote),
    FormRequest(FormRequest),
    FormResponse(FormResponse),
    CloseForms,
    CameraPresets(&'static [CameraPreset]),
    CameraInstruction(Box<CameraInstruction>),
    CameraShake(CameraShake),
    InputLocks(u32),
    NetworkStackLatency(NetworkStackLatency),
    MapItemData(Box<MapItemData>),
    MapInfoRequest(i64),
    Raw(RawPacket),
}

impl GamePacket {
    #[must_use]
    pub const fn packet_id(&self) -> u16 {
        match self {
            Self::ResourcePacksInfo(_) => ID_RESOURCE_PACKS_INFO,
            Self::ResourcePackStack(_) => ID_RESOURCE_PACK_STACK,
            Self::ResourcePackClientResponse(_) => ID_RESOURCE_PACK_CLIENT_RESPONSE,
            Self::ResourcePackDataInfo(_) => ID_RESOURCE_PACK_DATA_INFO,
            Self::ResourcePackChunkData(_) => ID_RESOURCE_PACK_CHUNK_DATA,
            Self::JigsawStructureData => ID_JIGSAW_STRUCTURE_DATA,
            Self::VoxelShapes(_) => ID_VOXEL_SHAPES,
            Self::BiomeDefinitionList(_) => ID_BIOME_DEFINITION_LIST,
            Self::StartGame(_) => ID_START_GAME,
            Self::SetTime(_) => ID_SET_TIME,
            Self::ItemRegistry(_) => ID_ITEM_REGISTRY,
            Self::RequestChunkRadius(_) => ID_REQUEST_CHUNK_RADIUS,
            Self::ChunkRadiusUpdated(_) => ID_CHUNK_RADIUS_UPDATED,
            Self::NetworkChunkPublisherUpdate(_) => ID_NETWORK_CHUNK_PUBLISHER_UPDATE,
            Self::LevelChunk(_) => ID_LEVEL_CHUNK,
            Self::PlayStatus(_) => ID_PLAY_STATUS,
            Self::CreativeContent(_) => ID_CREATIVE_CONTENT,
            Self::CraftingData(_) => ID_CRAFTING_DATA,
            Self::SetLocalPlayerAsInitialised(_) => ID_SET_LOCAL_PLAYER_AS_INITIALISED,
            Self::Interact(_) => ID_INTERACT,
            Self::MobEquipment(_) => ID_MOB_EQUIPMENT,
            Self::BlockPickRequest(_) => ID_BLOCK_PICK_REQUEST,
            Self::ContainerOpen(_) => ID_CONTAINER_OPEN,
            Self::ContainerClose(_) => ID_CONTAINER_CLOSE,
            Self::ContainerSetData(_) => ID_CONTAINER_SET_DATA,
            Self::InventoryContent(_) => ID_INVENTORY_CONTENT,
            Self::PlayerEnchantOptions(_) => ID_PLAYER_ENCHANT_OPTIONS,
            Self::ItemStackRequest(_) => ID_ITEM_STACK_REQUEST,
            Self::ItemStackResponse(_) => ID_ITEM_STACK_RESPONSE,
            Self::PlayerAuthInput(_) => ID_PLAYER_AUTH_INPUT,
            Self::InventoryTransaction(_) => ID_INVENTORY_TRANSACTION,
            Self::UpdateBlock(_) => ID_UPDATE_BLOCK,
            Self::UpdateBlockSynced(_) => ID_UPDATE_BLOCK_SYNCED,
            Self::BlockActorData(_) => ID_BLOCK_ACTOR_DATA,
            Self::MovePlayer(_) => ID_MOVE_PLAYER,
            Self::SetActorData(_) => ID_SET_ACTOR_DATA,
            Self::UpdateAbilities(_) => ID_UPDATE_ABILITIES,
            Self::UpdateAttributes(_) => ID_UPDATE_ATTRIBUTES,
            Self::PlayerList(_) => ID_PLAYER_LIST,
            Self::AddPlayer(_) => ID_ADD_PLAYER,
            Self::MoveActorAbsolute(_) => ID_MOVE_ACTOR_ABSOLUTE,
            Self::RemoveActor(_) => ID_REMOVE_ACTOR,
            Self::AddActor(_) => ID_ADD_ACTOR,
            Self::AddPainting(_) => ID_ADD_PAINTING,
            Self::AddItemActor(_) => ID_ADD_ITEM_ACTOR,
            Self::TakeItemActor(_) => ID_TAKE_ITEM_ACTOR,
            Self::ActorEvent(_) => ID_ACTOR_EVENT,
            Self::SetActorMotion(_) => ID_SET_ACTOR_MOTION,
            Self::Animate(_) => ID_ANIMATE,
            Self::HeldItemUpdate(_) => ID_MOB_EQUIPMENT,
            Self::MobArmourEquipment(_) => ID_MOB_ARMOUR_EQUIPMENT,
            Self::WorldEvent(_) => ID_WORLD_EVENT,
            Self::WorldSound(_) => ID_WORLD_SOUND,
            Self::BlockEvent(_) => ID_BLOCK_EVENT,
            Self::OpenSign(_) => ID_OPEN_SIGN,
            Self::InventorySlot(_) => ID_INVENTORY_SLOT,
            Self::Text(_) => ID_TEXT,
            Self::SetPlayerGameType(_) => ID_SET_PLAYER_GAME_TYPE,
            Self::AvailableCommands(_) => ID_AVAILABLE_COMMANDS,
            Self::CommandRequest(_) => ID_COMMAND_REQUEST,
            Self::CommandOutput(_) => ID_COMMAND_OUTPUT,
            Self::SetTitle(_) => ID_SET_TITLE,
            Self::SetDisplayObjective(_) => ID_SET_DISPLAY_OBJECTIVE,
            Self::RemoveObjective(_) => ID_REMOVE_OBJECTIVE,
            Self::SetScore(_) => ID_SET_SCORE,
            Self::MobEffect(_) => ID_MOB_EFFECT,
            Self::PlayerAction(_) => ID_PLAYER_ACTION,
            Self::Respawn(_) => ID_RESPAWN,
            Self::DeathInfo(_) => ID_DEATH_INFO,
            Self::BossEvent(_) => ID_BOSS_EVENT,
            Self::ToastRequest(_) => ID_TOAST_REQUEST,
            Self::ItemCooldown(_) => ID_ITEM_COOLDOWN,
            Self::PlaySound(_) => ID_PLAY_SOUND,
            Self::StopSound(_) => ID_STOP_SOUND,
            Self::SpawnParticle(_) => ID_SPAWN_PARTICLE,
            Self::Transfer(_) => ID_TRANSFER,
            Self::SetSpawnPosition(_) => ID_SET_SPAWN_POSITION,
            Self::SetHud(_) => ID_SET_HUD,
            Self::Emote(_) => ID_EMOTE,
            Self::FormRequest(_) => ID_FORM_REQUEST,
            Self::FormResponse(_) => ID_FORM_RESPONSE,
            Self::CloseForms => ID_CLOSE_FORMS,
            Self::CameraPresets(_) => ID_CAMERA_PRESETS,
            Self::CameraInstruction(_) => ID_CAMERA_INSTRUCTION,
            Self::CameraShake(_) => ID_CAMERA_SHAKE,
            Self::InputLocks(_) => ID_INPUT_LOCKS,
            Self::NetworkStackLatency(_) => ID_NETWORK_STACK_LATENCY,
            Self::MapItemData(_) => ID_CLIENTBOUND_MAP_ITEM_DATA,
            Self::MapInfoRequest(_) => ID_MAP_INFO_REQUEST,
            Self::Raw(raw) => raw.id,
        }
    }

    pub fn encode(&self, out: &mut BytesMut) -> Result<(), ProtocolError> {
        let mut buf = BytesMut::new();
        let mut writer = Writer::new(&mut buf);
        PacketHeader::new(self.packet_id()).encode(&mut writer)?;
        match self {
            Self::ResourcePacksInfo(offer) => write_resource_packs_info(&mut writer, offer)?,
            Self::ResourcePackStack(stack) => write_resource_pack_stack(&mut writer, stack)?,
            Self::ResourcePackDataInfo(info) => write_resource_pack_data_info(&mut writer, info)?,
            Self::ResourcePackChunkData(chunk) => {
                write_resource_pack_chunk_data(&mut writer, chunk)?;
            }
            Self::JigsawStructureData => write_jigsaw_structure_data(&mut writer)?,
            Self::VoxelShapes(shapes) => write_voxel_shapes(&mut writer, shapes)?,
            Self::BiomeDefinitionList(biomes) => write_biome_definitions(&mut writer, biomes)?,
            Self::StartGame(start) => write_start_game(&mut writer, start)?,
            Self::SetTime(time) => writer.write_var_i32(*time),
            Self::ItemRegistry(items) => write_item_registry(&mut writer, items)?,
            Self::ChunkRadiusUpdated(update) => writer.write_var_i32(update.radius),
            Self::NetworkChunkPublisherUpdate(update) => {
                write_block_pos(&mut writer, update.position);
                writer.write_var_u32(update.radius);
                writer.write_u32_le(0);
            }
            Self::LevelChunk(chunk) => write_level_chunk(&mut writer, chunk)?,
            Self::PlayStatus(status) => writer.write_u32_be(status.status.to_wire() as u32),
            Self::CreativeContent(creative) => write_creative_content(&mut writer, creative)?,
            Self::CraftingData(data) => write_crafting_data(&mut writer, data)?,
            Self::ContainerSetData(data) => write_container_set_data(&mut writer, data),
            Self::PlayerEnchantOptions(options) => write_enchant_options(&mut writer, options)?,
            Self::ContainerOpen(open) => write_container_open(&mut writer, open),
            Self::UpdateBlock(update) => write_update_block(&mut writer, update),
            Self::UpdateBlockSynced(update) => write_update_block_synced(&mut writer, update),
            Self::BlockActorData(data) => write_block_actor_data(&mut writer, data)?,
            Self::MovePlayer(movement) => write_move_player(&mut writer, movement),
            Self::SetActorData(data) => write_set_actor_data(&mut writer, data)?,
            Self::UpdateAbilities(update) => write_ability_data(&mut writer, update)?,
            Self::UpdateAttributes(update) => write_update_attributes(&mut writer, update)?,
            Self::PlayerList(list) => write_player_list(&mut writer, list)?,
            Self::AddPlayer(player) => write_add_player(&mut writer, player)?,
            Self::MoveActorAbsolute(movement) => write_move_actor_absolute(&mut writer, movement),
            Self::RemoveActor(remove) => writer.write_var_i64(remove.unique_id),
            Self::AddPainting(painting) => write_add_painting(&mut writer, painting)?,
            Self::AddActor(actor) => write_add_actor(&mut writer, actor)?,
            Self::AddItemActor(actor) => write_add_item_actor(&mut writer, actor)?,
            Self::TakeItemActor(take) => write_take_item_actor(&mut writer, take),
            Self::ActorEvent(event) => write_actor_event(&mut writer, event),
            Self::SetActorMotion(motion) => write_set_actor_motion(&mut writer, motion),
            Self::Animate(animate) => write_animate(&mut writer, animate),
            Self::HeldItemUpdate(update) => write_held_item_update(&mut writer, update)?,
            Self::MobArmourEquipment(equipment) => {
                write_mob_armour_equipment(&mut writer, equipment)?;
            }
            Self::WorldEvent(event) => write_world_event(&mut writer, event),
            Self::WorldSound(sound) => write_world_sound(&mut writer, sound)?,
            Self::OpenSign(sign) => write_open_sign(&mut writer, sign),
            Self::BlockEvent(event) => write_block_event(&mut writer, event),
            Self::InventorySlot(slot) => write_inventory_slot(&mut writer, slot)?,
            Self::Text(text) => write_text(&mut writer, text)?,
            Self::SetPlayerGameType(mode) => writer.write_var_i32(mode.to_wire()),
            Self::AvailableCommands(commands) => write_available_commands(&mut writer, commands)?,
            Self::CommandOutput(output) => write_command_output(&mut writer, output)?,
            Self::ContainerClose(close) => write_container_close(&mut writer, close),
            Self::InventoryContent(content) => write_inventory_content(&mut writer, content)?,
            Self::ItemStackResponse(responses) => {
                write_item_stack_response(&mut writer, responses)?;
            }
            Self::SetTitle(value) => write_set_title(&mut writer, value)?,
            Self::SetDisplayObjective(value) => write_set_display_objective(&mut writer, value)?,
            Self::RemoveObjective(value) => writer.write_str(value)?,
            Self::SetScore(value) => write_set_score(&mut writer, value)?,
            Self::MobEffect(value) => write_mob_effect(&mut writer, value),
            Self::Respawn(value) => write_respawn(&mut writer, value),
            Self::DeathInfo(value) => write_death_info(&mut writer, value)?,
            Self::BossEvent(value) => write_boss_event(&mut writer, value)?,
            Self::ToastRequest(value) => write_toast_request(&mut writer, value)?,
            Self::ItemCooldown(value) => write_item_cooldown(&mut writer, value)?,
            Self::PlaySound(value) => write_play_sound(&mut writer, value)?,
            Self::StopSound(value) => write_stop_sound(&mut writer, value)?,
            Self::SpawnParticle(value) => write_spawn_particle(&mut writer, value)?,
            Self::Transfer(value) => write_transfer(&mut writer, value)?,
            Self::SetSpawnPosition(position) => {
                writer.write_var_i32(SPAWN_OF_WORLD);
                write_block_pos(&mut writer, *position);
                writer.write_var_i32(OVERWORLD);
                write_block_pos(&mut writer, *position);
            }
            Self::SetHud(value) => write_set_hud(&mut writer, value)?,
            Self::Emote(value) => write_emote(&mut writer, value)?,
            Self::FormRequest(value) => write_form_request(&mut writer, value)?,
            Self::CloseForms => {}
            Self::CameraPresets(value) => write_camera_presets(&mut writer, value)?,
            Self::CameraInstruction(value) => write_camera_instruction(&mut writer, value)?,
            Self::CameraShake(value) => write_camera_shake(&mut writer, value),
            Self::InputLocks(locks) => writer.write_var_u32(*locks),
            Self::NetworkStackLatency(value) => write_network_stack_latency(&mut writer, value),
            Self::MapItemData(map) => write_map_item_data(&mut writer, map)?,
            Self::Raw(raw) => writer.write_slice(&raw.payload),
            Self::ResourcePackClientResponse(_)
            | Self::RequestChunkRadius(_)
            | Self::SetLocalPlayerAsInitialised(_)
            | Self::Interact(_)
            | Self::MobEquipment(_)
            | Self::BlockPickRequest(_)
            | Self::ItemStackRequest(_)
            | Self::PlayerAuthInput(_)
            | Self::PlayerAction(_)
            | Self::InventoryTransaction(_)
            | Self::CommandRequest(_)
            | Self::FormResponse(_)
            | Self::MapInfoRequest(_) => {
                return Err(ProtocolError::UnencodablePacket(self.packet_id()));
            }
        }
        out.extend_from_slice(&buf);
        Ok(())
    }

    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut reader = Reader::new(payload);
        let header = PacketHeader::decode(&mut reader)?;
        let packet = match header.packet_id {
            ID_RESOURCE_PACK_CLIENT_RESPONSE => {
                Self::ResourcePackClientResponse(read_pack_response(&mut reader)?)
            }
            ID_REQUEST_CHUNK_RADIUS => Self::RequestChunkRadius(RequestChunkRadius {
                radius: reader.read_var_i32()?,
                max_radius: reader.read_u8()?,
            }),
            ID_SET_LOCAL_PLAYER_AS_INITIALISED => {
                Self::SetLocalPlayerAsInitialised(SetLocalPlayerAsInitialised {
                    runtime_id: reader.read_var_u64()?,
                })
            }
            ID_EMOTE => Self::Emote(read_emote(&mut reader)?),
            ID_INTERACT => Self::Interact(read_interact(&mut reader)?),
            ID_MOB_EQUIPMENT => Self::MobEquipment(read_mob_equipment(&mut reader)?),
            ID_BLOCK_PICK_REQUEST => Self::BlockPickRequest(read_block_pick_request(&mut reader)?),
            ID_CONTAINER_CLOSE => Self::ContainerClose(read_container_close(&mut reader)?),
            ID_ITEM_STACK_REQUEST => Self::ItemStackRequest(read_item_stack_request(&mut reader)?),
            ID_BLOCK_ACTOR_DATA => Self::BlockActorData(read_block_actor_data(&mut reader)?),
            ID_PLAYER_AUTH_INPUT => {
                Self::PlayerAuthInput(Box::new(read_player_auth_input(&mut reader)?))
            }
            ID_PLAYER_ACTION => Self::PlayerAction(read_player_action(&mut reader)?),
            ID_RESPAWN => Self::Respawn(read_respawn(&mut reader)?),
            ID_TEXT => Self::Text(read_text(&mut reader)?),
            ID_COMMAND_REQUEST => {
                Self::CommandRequest(Box::new(read_command_request(&mut reader)?))
            }
            ID_INVENTORY_TRANSACTION => {
                Self::InventoryTransaction(read_inventory_transaction(&mut reader)?)
            }
            ID_FORM_RESPONSE => Self::FormResponse(read_form_response(&mut reader)?),
            ID_NETWORK_STACK_LATENCY => {
                Self::NetworkStackLatency(read_network_stack_latency(&mut reader)?)
            }
            ID_MAP_INFO_REQUEST => Self::MapInfoRequest(read_map_info_request(&mut reader)?),
            id => {
                let payload = Bytes::copy_from_slice(reader.read_remaining());
                Self::Raw(RawPacket { id, payload })
            }
        };
        let remaining = reader.remaining();
        if remaining > 0 {
            return Err(ProtocolError::TrailingBytes { remaining });
        }
        Ok(packet)
    }
}

fn write_resource_pack_stack(
    writer: &mut Writer<'_>,
    stack: &ResourcePackStack,
) -> Result<(), ProtocolError> {
    writer.write_bool(false);
    write_stacked_packs(writer, &stack.offer)?;
    writer.write_str(&stack.base_game_version)?;
    writer.write_u32_le(0);
    writer.write_bool(false);
    writer.write_u8(0);
    Ok(())
}

fn write_jigsaw_structure_data(writer: &mut Writer<'_>) -> Result<(), ProtocolError> {
    let sections = JIGSAW_SECTIONS
        .iter()
        .map(|name| ((*name).to_owned(), NbtTag::List(Vec::new())))
        .collect::<BTreeMap<_, _>>();
    xo_nbt::encode(
        writer,
        NbtEncoding::NetworkLittleEndian,
        "",
        &NbtTag::Compound(sections),
    )?;
    Ok(())
}

fn write_start_game(writer: &mut Writer<'_>, start: &StartGame) -> Result<(), ProtocolError> {
    writer.write_var_i64(start.entity_unique_id);
    writer.write_var_u64(start.entity_runtime_id);
    writer.write_var_i32(start.player_game_mode.to_wire());
    for axis in start.player_position {
        writer.write_f32_le(axis);
    }
    writer.write_f32_le(start.pitch);
    writer.write_f32_le(start.yaw);
    writer.write_i64_le(start.world_seed);
    writer.write_i16_le(0);
    writer.write_str("")?;
    writer.write_var_i32(start.dimension);
    writer.write_var_i32(start.generator);
    writer.write_var_i32(start.world_game_mode.to_wire());
    writer.write_bool(start.hardcore);
    writer.write_var_i32(start.difficulty);
    write_block_pos(writer, start.world_spawn);
    writer.write_bool(start.achievements_disabled);
    write_editor_world_settings(writer);
    writer.write_var_i32(start.day_cycle_lock_time);
    write_education_settings(writer)?;
    writer.write_f32_le(0.0);
    writer.write_f32_le(0.0);
    writer.write_bool(false);
    writer.write_bool(start.multiplayer_game);
    writer.write_bool(start.lan_broadcast);
    writer.write_var_i32(start.xbox_live_broadcast_mode);
    writer.write_var_i32(start.platform_broadcast_mode);
    writer.write_bool(start.commands_enabled);
    writer.write_bool(start.texture_packs_required);
    write_game_rules(writer, start)?;
    writer.write_u32_le(0);
    writer.write_bool(false);
    writer.write_bool(false);
    writer.write_bool(false);
    writer.write_u8(start.player_permissions);
    writer.write_i32_le(start.server_chunk_tick_radius);
    write_world_template_flags(writer);
    writer.write_bool(start.persona_disabled);
    writer.write_bool(start.custom_skins_disabled);
    writer.write_bool(start.emote_chat_muted);
    writer.write_str(&start.base_game_version)?;
    writer.write_i32_le(0);
    writer.write_i32_le(0);
    writer.write_bool(start.new_nether);
    writer.write_str("")?;
    writer.write_str("")?;
    writer.write_bool(false);
    writer.write_u8(start.chat_restriction_level);
    writer.write_bool(start.disable_player_interactions);
    writer.write_var_i32(0);
    writer.write_bool(false);
    writer.write_str(&start.level_id)?;
    writer.write_str(&start.world_name)?;
    writer.write_str("")?;
    writer.write_bool(false);
    writer.write_var_i32(start.rewind_history_size);
    writer.write_bool(start.server_authoritative_block_breaking);
    writer.write_i64_le(start.time);
    writer.write_var_i32(0);
    write_len(writer, start.custom_blocks.len())?;
    for block in start.custom_blocks.iter() {
        writer.write_str(&block.name)?;
        xo_nbt::encode(writer, NbtEncoding::NetworkLittleEndian, "", &block.data)?;
    }
    writer.write_str(&start.multiplayer_correlation_id)?;
    writer.write_bool(start.server_authoritative_inventory);
    writer.write_str(&start.game_version)?;
    xo_nbt::encode(
        writer,
        NbtEncoding::NetworkLittleEndian,
        "",
        &NbtTag::Compound(BTreeMap::new()),
    )?;
    writer.write_u64_le(0);
    writer.write_uuid([0; 16]);
    writer.write_bool(start.client_side_generation);
    writer.write_bool(start.block_network_ids_are_hashes);
    writer.write_bool(start.server_authoritative_sound);
    writer.write_bool(false);
    for _ in 0..4 {
        writer.write_str("")?;
    }
    Ok(())
}

fn write_game_rules(writer: &mut Writer<'_>, start: &StartGame) -> Result<(), ProtocolError> {
    if start.daylight_cycle {
        writer.write_var_u32(0);
        return Ok(());
    }
    writer.write_var_u32(1);
    writer.write_str(DAYLIGHT_CYCLE_RULE)?;
    writer.write_bool(false);
    writer.write_var_u32(BOOLEAN_RULE);
    writer.write_bool(false);
    Ok(())
}

fn write_editor_world_settings(writer: &mut Writer<'_>) {
    writer.write_var_i32(0);
    writer.write_bool(false);
    writer.write_bool(false);
    writer.write_i8(0);
}

fn write_education_settings(writer: &mut Writer<'_>) -> Result<(), ProtocolError> {
    writer.write_var_u32(0);
    writer.write_bool(false);
    writer.write_str("")?;
    Ok(())
}

fn write_world_template_flags(writer: &mut Writer<'_>) {
    for _ in 0..7 {
        writer.write_bool(false);
    }
}

fn write_block_pos(writer: &mut Writer<'_>, position: [i32; 3]) {
    for axis in position {
        writer.write_var_i32(axis);
    }
}

fn write_level_chunk(writer: &mut Writer<'_>, chunk: &LevelChunk) -> Result<(), ProtocolError> {
    if chunk.sub_chunk_count > MAX_SUB_CHUNK_COUNT {
        return Err(ProtocolError::CollectionLimitExceeded {
            len: chunk.sub_chunk_count as usize,
            limit: MAX_SUB_CHUNK_COUNT as usize,
        });
    }
    writer.write_var_i32(chunk.x);
    writer.write_var_i32(chunk.z);
    writer.write_var_i32(0);
    writer.write_var_u32(chunk.sub_chunk_count);
    writer.write_bool(false);
    writer.write_bool(false);
    writer.write_var_u32(0);
    writer.write_byte_array(&chunk.payload)?;
    writer.write_bool(false);
    Ok(())
}

fn read_pack_response(
    reader: &mut Reader<'_>,
) -> Result<ResourcePackClientResponse, ProtocolError> {
    let kind = reader.read_var_u32()?;
    if kind > 3 {
        return Err(ProtocolError::UnknownPackResponse(kind));
    }
    reader.read_str(MAX_PACK_RESPONSE_NAME_BYTES)?;
    let response = match kind {
        0 => PackResponse::Refused,
        1 => PackResponse::SendPacks(read_pack_ids(reader)?),
        2 => PackResponse::HaveAllPacks,
        _ => PackResponse::Completed,
    };
    Ok(ResourcePackClientResponse { response })
}

fn read_pack_ids(reader: &mut Reader<'_>) -> Result<Vec<String>, ProtocolError> {
    let count = reader.read_var_u32()? as usize;
    if count > MAX_PACKS_TO_DOWNLOAD {
        return Err(ProtocolError::TooManyPacks(count));
    }
    let ids = (0..count).map(|_| Ok(reader.read_str(MAX_PACK_ID_BYTES)?.to_owned()));
    ids.collect()
}
