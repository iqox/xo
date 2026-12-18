#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod actor;
mod auth;
mod batch;
mod budget;
mod compression;
mod crypto;
mod error;
mod game;
mod handshake;
mod header;
mod interaction;
mod inventory;
mod item;
mod jwt;
mod login;
mod player;
mod skin;
mod spawn;

pub use actor::{
    ABILITY_ALL, ABILITY_ATTACK_MOBS, ABILITY_ATTACK_PLAYERS, ABILITY_BUILD,
    ABILITY_DOORS_AND_SWITCHES, ABILITY_FLYING, ABILITY_INSTANT_BUILD, ABILITY_INVULNERABLE,
    ABILITY_LAYER_BASE, ABILITY_MAY_FLY, ABILITY_MINE, ABILITY_OPEN_CONTAINERS,
    ACTOR_FLAG_ALWAYS_SHOW_NAME, ACTOR_FLAG_BREATHING, ACTOR_FLAG_CLIMB, ACTOR_FLAG_HAS_GRAVITY,
    ACTOR_FLAG_SHOW_NAME, ATTRIBUTE_MOVEMENT, AbilityLayer, ActorMetadata, Attribute,
    BASE_FLY_SPEED, BASE_VERTICAL_FLY_SPEED, BASE_WALK_SPEED, COMMAND_PERMISSION_ANY,
    METADATA_AIR_SUPPLY, METADATA_FLAGS, METADATA_FLAGS_TWO, METADATA_HEIGHT,
    METADATA_MAX_AIR_SUPPLY, METADATA_NAME, METADATA_PLAYER_FLAGS, METADATA_WIDTH, MetadataValue,
    PERMISSION_MEMBER, SetActorData, UpdateAbilities, UpdateAttributes,
};
pub use auth::{
    AuthError, CLOCK_SKEW_SECS, LoginVerifier, MAX_CHAIN_JSON_BYTES, MOJANG_ROOT_PUBLIC_KEY,
    OIDC_AUDIENCE, OidcTokenVerifier, PlayerIdentity, VerifiedLogin, VerifiedToken,
    server_handshake_jwt,
};
pub use batch::{
    BatchCodec, BatchLimits, BatchMode, BatchStage, DEFAULT_COMPRESSION_LEVEL,
    DEFAULT_COMPRESSION_THRESHOLD, DEFAULT_MAX_BATCH_PACKETS, DEFAULT_MAX_DECOMPRESSED_BYTES,
    DEFAULT_MAX_PACKET_BYTES, RAKNET_BATCH_HEADER,
};
pub use budget::{
    BATCH_BUDGET_CAPACITY, BATCH_BUDGET_PER_SECOND, PACKET_BUDGET_CAPACITY,
    PACKET_BUDGET_PER_SECOND, PacketBudget,
};
pub use compression::CompressionAlgorithm;
pub use crypto::{
    ENCRYPTION_KEY_LEN, ENCRYPTION_TRAILER_LEN, PacketCipher, derive_key_from_secret,
    derive_shared_key, derive_shared_key_from_scalar, public_key_spki_from_scalar,
};
pub use error::ProtocolError;
pub use game::{
    ChunkRadiusUpdated, GameMode, GamePacket, ID_ADD_PLAYER, ID_CHUNK_RADIUS_UPDATED,
    ID_CONTAINER_CLOSE, ID_CONTAINER_OPEN, ID_CREATIVE_CONTENT, ID_INTERACT, ID_INVENTORY_CONTENT,
    ID_INVENTORY_TRANSACTION, ID_ITEM_REGISTRY, ID_ITEM_STACK_REQUEST, ID_ITEM_STACK_RESPONSE,
    ID_JIGSAW_STRUCTURE_DATA, ID_LEVEL_CHUNK, ID_MOB_EQUIPMENT, ID_MOVE_ACTOR_ABSOLUTE,
    ID_MOVE_PLAYER, ID_NETWORK_CHUNK_PUBLISHER_UPDATE, ID_PLAYER_AUTH_INPUT, ID_PLAYER_LIST,
    ID_REMOVE_ACTOR, ID_REQUEST_CHUNK_RADIUS, ID_RESOURCE_PACK_CLIENT_RESPONSE,
    ID_RESOURCE_PACK_STACK, ID_RESOURCE_PACKS_INFO, ID_SET_ACTOR_DATA,
    ID_SET_LOCAL_PLAYER_AS_INITIALISED, ID_START_GAME, ID_UPDATE_ABILITIES, ID_UPDATE_ATTRIBUTES,
    ID_UPDATE_BLOCK, ID_VOXEL_SHAPES, LevelChunk, MAX_PACK_ID_BYTES, MAX_PACK_RESPONSE_NAME_BYTES,
    MAX_PACKS_TO_DOWNLOAD, MAX_SUB_CHUNK_COUNT, NetworkChunkPublisherUpdate, PLAINS_BIOME,
    PackResponse, RequestChunkRadius, ResourcePackClientResponse, ResourcePackStack,
    ResourcePacksInfo, SUB_CHUNKS_PER_COLUMN, SetLocalPlayerAsInitialised, StartGame,
};
pub use handshake::{
    Disconnect, GAME_VERSION, HandshakePacket, ID_CLIENT_TO_SERVER_HANDSHAKE, ID_DISCONNECT,
    ID_LOGIN, ID_NETWORK_SETTINGS, ID_PLAY_STATUS, ID_REQUEST_NETWORK_SETTINGS,
    ID_SERVER_TO_CLIENT_HANDSHAKE, Login, MAX_DISCONNECT_MESSAGE_BYTES, MAX_HANDSHAKE_JWT_BYTES,
    MAX_LOGIN_REQUEST_BYTES, NetworkSettings, PROTOCOL_VERSION, PlayStatus, PlayStatusKind,
    RequestNetworkSettings, SctpRecoveryProfile, ServerToClientHandshake,
};
pub use header::{MAX_PACKET_ID, MAX_SUBCLIENT_ID, PacketHeader};
pub use interaction::{
    BLOCK_ACTION_ABORT_BREAK, BLOCK_ACTION_CONTINUE_DESTROY, BLOCK_ACTION_CRACK_BREAK,
    BLOCK_ACTION_PREDICT_DESTROY, BLOCK_ACTION_START_BREAK, BLOCK_ACTION_STOP_BREAK, BlockAction,
    INPUT_START_FLYING, INPUT_STOP_FLYING, InventoryTransaction, MAX_BLOCK_ACTIONS,
    MAX_INPUT_FLAGS, MAX_LEGACY_SLOT_BYTES, MAX_LEGACY_SLOTS, MAX_TRANSACTION_ACTIONS,
    MOVE_MODE_NORMAL, MOVE_MODE_RESET, MovePlayer, PlayerAuthInput, UPDATE_BLOCK_NETWORK,
    USE_ITEM_BREAK_BLOCK, USE_ITEM_CLICK_AIR, USE_ITEM_CLICK_BLOCK, UpdateBlock, UseItem,
};
pub use inventory::{
    CONTAINER_COMBINED_HOTBAR_AND_INVENTORY, CONTAINER_CREATED_OUTPUT, CONTAINER_CURSOR,
    CONTAINER_HOTBAR, CONTAINER_INVENTORY, CONTAINER_TYPE_INVENTORY, ContainerClose, ContainerOpen,
    ContainerSlots, HeldItem, INTERACT_OPEN_INVENTORY, Interact, InventoryContent, ItemInstance,
    MAX_FILTER_STRING_BYTES, MAX_FILTER_STRINGS, MAX_ITEM_IDENTIFIER_BYTES,
    MAX_ITEM_USER_DATA_BYTES, MAX_STACK_ACTIONS, MAX_STACK_REQUESTS, MobEquipment, SlotInfo,
    SlotRef, StackAction, StackOutcome, StackRequest, StackResponse,
};
pub use item::{
    BlockPalette, BlockState, CreativeContent, CreativeGroup, CreativeItem, DEFAULT_MAX_STACK_SIZE,
    ItemEntry, ItemStack, ItemStackSizes, SpawnCatalog, VoxelCells, VoxelShape, VoxelShapes,
};
pub use login::{
    DISCONNECT_REASON_NO_REASON, DISCONNECT_REASON_NOT_AUTHENTICATED, LoginAction, LoginRejection,
    LoginSequence, LoginSettings,
};
pub use player::{
    AddPlayer, BUILD_PLATFORM_UNKNOWN, MOVE_FLAG_ON_GROUND, MOVE_FLAG_TELEPORT, MoveActorAbsolute,
    PLAYER_LIST_COLOUR, PlayerList, PlayerListEntry, RemoveActor, rotation_byte,
};
pub use skin::{
    MAX_ANIMATION_TYPE, MAX_EXPRESSION_TYPE, MAX_PERSONA_PIECES, MAX_PIECE_TINTS,
    MAX_SKIN_ANIMATIONS, MAX_SKIN_SIDE, PersonaPiece, PieceTint, Skin, SkinAnimation, SkinImage,
};
pub use spawn::{
    DEFAULT_MAX_CHUNK_RADIUS, MAX_CHUNK_RADIUS, PLAYER_EYE_HEIGHT, SPAWN_CHUNK_RADIUS, SpawnAction,
    SpawnSequence, SpawnSettings, clamp_chunk_radius,
};
