use xo_binary::{Reader, Writer};
use xo_nbt::{NbtEncoding, NbtTag};

use crate::error::ProtocolError;
use crate::inventory::{
    HeldItem, StackRequest, read_bounded_len, read_held_item, read_stack_request,
};

pub const MAX_INPUT_FLAGS: usize = 66;
pub const INPUT_START_SPRINTING: u32 = 25;
pub const INPUT_STOP_SPRINTING: u32 = 26;
pub const INPUT_START_SNEAKING: u32 = 27;
pub const INPUT_STOP_SNEAKING: u32 = 28;
pub const INPUT_START_SWIMMING: u32 = 29;
pub const INPUT_STOP_SWIMMING: u32 = 30;
pub const INPUT_START_JUMPING: u32 = 31;
pub const INPUT_START_GLIDING: u32 = 32;
pub const INPUT_STOP_GLIDING: u32 = 33;
pub const INPUT_MISSED_SWING: u32 = 39;
pub const INPUT_START_CRAWLING: u32 = 40;
pub const INPUT_STOP_CRAWLING: u32 = 41;
pub const INPUT_START_FLYING: u32 = 42;
pub const INPUT_STOP_FLYING: u32 = 43;
pub const MAX_TRANSACTION_ACTIONS: usize = 64;
pub const MAX_LEGACY_SLOTS: usize = 64;
pub const MAX_LEGACY_SLOT_BYTES: usize = 256;
pub const MAX_BLOCK_ACTIONS: usize = 64;

pub const USE_ITEM_CLICK_BLOCK: i32 = 0;
pub const USE_ITEM_CLICK_AIR: i32 = 1;
pub const USE_ITEM_BREAK_BLOCK: i32 = 2;

pub const BLOCK_ACTION_START_BREAK: i32 = 0;
pub const BLOCK_ACTION_ABORT_BREAK: i32 = 1;
pub const BLOCK_ACTION_STOP_BREAK: i32 = 2;
pub const BLOCK_ACTION_CRACK_BREAK: i32 = 18;
pub const BLOCK_ACTION_PREDICT_DESTROY: i32 = 26;
pub const BLOCK_ACTION_CONTINUE_DESTROY: i32 = 27;

pub const TRIGGER_SIMULATION_TICK: u8 = 2;

pub const UPDATE_BLOCK_NETWORK: u32 = 2;

pub const MOVE_MODE_NORMAL: u8 = 0;
pub const MOVE_MODE_RESET: u8 = 1;
pub const MOVE_MODE_TELEPORT: u8 = 2;

const SOURCE_CONTAINER: u32 = 0;
const SOURCE_WORLD: u32 = 2;
const WINDOW_INVENTORY: u8 = 0;
const WORLD_SLOT_DROP: u32 = 0;

const TRANSACTION_NORMAL: u32 = 0;
const TRANSACTION_MISMATCH: u32 = 1;
const TRANSACTION_USE_ITEM: u32 = 2;
const TRANSACTION_USE_ITEM_ON_ENTITY: u32 = 3;
const TRANSACTION_RELEASE_ITEM: u32 = 4;
const TELEPORT_CAUSE_UNKNOWN: i32 = 0;
const TELEPORTED_BY_NO_ACTOR: i32 = 0;
const ENTITY_CLICKED: i32 = 0;
const ENTITY_ATTACKED: i32 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UseItem {
    pub action: i32,
    pub trigger: u8,
    pub position: [i32; 3],
    pub face: u8,
    pub hotbar_slot: i32,
    pub hand: u8,
    pub held: HeldItem,
    pub player_position: [f32; 3],
    pub clicked_position: [f32; 3],
    pub block_runtime_id: u32,
    pub prediction: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockAction {
    pub action: i32,
    pub position: [i32; 3],
    pub face: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerAuthInput {
    pub flags: u128,
    pub pitch: f32,
    pub yaw: f32,
    pub head_yaw: f32,
    pub position: [f32; 3],
    pub tick: u64,
    pub use_item: Option<UseItem>,
    pub stack_request: Option<StackRequest>,
    pub block_actions: Vec<BlockAction>,
}

impl PlayerAuthInput {
    #[must_use]
    pub fn has_flag(&self, flag: u32) -> bool {
        1_u128
            .checked_shl(flag)
            .is_some_and(|bit| self.flags & bit != 0)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ItemDrop {
    pub slot: u32,
    pub held: HeldItem,
    pub count: u16,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InventoryTransaction {
    Mismatch,
    Drop { request_id: i32, item: ItemDrop },
    UseItem(UseItem),
    Attack { target: u64, hotbar_slot: i32 },
    ClickActor { target: u64, hotbar_slot: i32 },
    ReleaseItem,
    Other,
}

#[derive(Clone, Copy, Debug)]
struct TransactionAction {
    source: u32,
    window: Option<u8>,
    slot: u32,
    old: HeldItem,
    new: HeldItem,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MovePlayer {
    pub runtime_id: u64,
    pub position: [f32; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub head_yaw: f32,
    pub mode: u8,
    pub on_ground: bool,
    pub tick: u64,
}

pub const MAX_BLOCK_ACTOR_DATA_BYTES: usize = 65_536;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpenSign {
    pub position: [i32; 3],
    pub is_front: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockActorData {
    pub position: [i32; 3],
    pub data: NbtTag,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UpdateBlock {
    pub position: [i32; 3],
    pub block: u32,
    pub flags: u32,
    pub layer: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockChange {
    BecomesActor,
    BecomesBlock,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UpdateBlockSynced {
    pub update: UpdateBlock,
    pub actor: u64,
    pub change: BlockChange,
}

pub(crate) fn read_player_auth_input(
    reader: &mut Reader<'_>,
) -> Result<PlayerAuthInput, ProtocolError> {
    let pitch = reader.read_f32_le()?;
    let yaw = reader.read_f32_le()?;
    let position = read_vec3(reader)?;
    skip_f32s(reader, 2)?;
    let head_yaw = reader.read_f32_le()?;
    let count = read_bounded_len(reader, MAX_INPUT_FLAGS)?;
    let mut flags = 0_u128;
    for _ in 0..count {
        let id = reader.read_var_i32()?;
        let bit = u32::try_from(id)
            .ok()
            .and_then(|id| 1_u128.checked_shl(id))
            .ok_or(ProtocolError::InvalidInputFlag(id))?;
        if flags & bit != 0 {
            return Err(ProtocolError::InvalidInputFlag(id));
        }
        flags |= bit;
    }
    reader.read_var_u32()?;
    reader.read_var_u32()?;
    reader.read_var_i32()?;
    skip_f32s(reader, 2)?;
    let tick = reader.read_var_u64()?;
    skip_f32s(reader, 3)?;
    let use_item = if reader.read_bool()? {
        reader.read_var_i32()?;
        if reader.read_bool()? {
            skip_legacy_slots(reader)?;
        }
        read_transaction_actions(reader)?;
        Some(read_use_item(reader)?)
    } else {
        None
    };
    let stack_request = if reader.read_bool()? {
        Some(read_stack_request(reader)?)
    } else {
        None
    };
    let block_actions = if reader.read_bool()? {
        let count = read_bounded_len(reader, MAX_BLOCK_ACTIONS)?;
        let mut actions = Vec::with_capacity(count);
        for _ in 0..count {
            actions.push(BlockAction {
                action: reader.read_var_i32()?,
                position: read_block_pos(reader)?,
                face: reader.read_var_i32()?,
            });
        }
        actions
    } else {
        Vec::new()
    };
    if reader.read_bool()? {
        skip_f32s(reader, 2)?;
    }
    if reader.read_bool()? {
        reader.read_var_i64()?;
    }
    skip_f32s(reader, 7)?;
    Ok(PlayerAuthInput {
        flags,
        pitch,
        yaw,
        head_yaw,
        position,
        tick,
        use_item,
        stack_request,
        block_actions,
    })
}

pub(crate) fn read_inventory_transaction(
    reader: &mut Reader<'_>,
) -> Result<InventoryTransaction, ProtocolError> {
    let request_id = reader.read_var_i32()?;
    if reader.read_bool()? {
        skip_legacy_slots(reader)?;
    }
    let kind = reader.read_var_u32()?;
    let actions = read_transaction_actions(reader)?;
    let transaction = match kind {
        TRANSACTION_NORMAL => dropped_item(&actions)
            .map_or(InventoryTransaction::Mismatch, |item| {
                InventoryTransaction::Drop { request_id, item }
            }),
        TRANSACTION_MISMATCH => InventoryTransaction::Mismatch,
        TRANSACTION_USE_ITEM => InventoryTransaction::UseItem(read_use_item(reader)?),
        TRANSACTION_USE_ITEM_ON_ENTITY => {
            let target = reader.read_var_u64()?;
            let action = reader.read_var_i32()?;
            let hotbar_slot = reader.read_var_i32()?;
            reader.read_u8()?;
            read_held_item(reader)?;
            skip_f32s(reader, 6)?;
            match action {
                ENTITY_CLICKED => InventoryTransaction::ClickActor {
                    target,
                    hotbar_slot,
                },
                ENTITY_ATTACKED => InventoryTransaction::Attack {
                    target,
                    hotbar_slot,
                },
                _ => InventoryTransaction::Other,
            }
        }
        TRANSACTION_RELEASE_ITEM => {
            reader.read_var_i32()?;
            reader.read_var_i32()?;
            read_held_item(reader)?;
            skip_f32s(reader, 3)?;
            reader.read_u8()?;
            InventoryTransaction::ReleaseItem
        }
        other => return Err(ProtocolError::UnknownTransactionType(other)),
    };
    Ok(transaction)
}

fn dropped_item(actions: &[TransactionAction]) -> Option<ItemDrop> {
    let [first, second] = actions else {
        return None;
    };
    let (world, inventory) = if first.source == SOURCE_WORLD {
        (first, second)
    } else {
        (second, first)
    };
    let is_drop = world.source == SOURCE_WORLD
        && world.slot == WORLD_SLOT_DROP
        && world.old.count == 0
        && world.new.count > 0
        && inventory.source == SOURCE_CONTAINER
        && inventory.window == Some(WINDOW_INVENTORY);
    is_drop.then_some(ItemDrop {
        slot: inventory.slot,
        held: inventory.old,
        count: world.new.count,
    })
}

pub(crate) fn write_move_player(writer: &mut Writer<'_>, movement: &MovePlayer) {
    writer.write_var_u64(movement.runtime_id);
    for axis in movement.position {
        writer.write_f32_le(axis);
    }
    writer.write_f32_le(movement.pitch);
    writer.write_f32_le(movement.yaw);
    writer.write_f32_le(movement.head_yaw);
    writer.write_u8(movement.mode);
    writer.write_bool(movement.on_ground);
    writer.write_var_u64(0);
    let is_teleport = movement.mode == MOVE_MODE_TELEPORT;
    writer.write_bool(is_teleport);
    if is_teleport {
        writer.write_i32_le(TELEPORT_CAUSE_UNKNOWN);
        writer.write_i32_le(TELEPORTED_BY_NO_ACTOR);
    }
    writer.write_var_u64(movement.tick);
}

pub(crate) fn read_block_actor_data(
    reader: &mut Reader<'_>,
) -> Result<BlockActorData, ProtocolError> {
    if reader.remaining() > MAX_BLOCK_ACTOR_DATA_BYTES {
        return Err(ProtocolError::PacketTooLarge {
            length: reader.remaining(),
            limit: MAX_BLOCK_ACTOR_DATA_BYTES,
        });
    }
    let position = [
        reader.read_var_i32()?,
        reader.read_var_i32()?,
        reader.read_var_i32()?,
    ];
    let (_, data) = xo_nbt::decode(reader, NbtEncoding::NetworkLittleEndian)?;
    Ok(BlockActorData { position, data })
}

pub(crate) fn write_open_sign(writer: &mut Writer<'_>, sign: &OpenSign) {
    for axis in sign.position {
        writer.write_var_i32(axis);
    }
    writer.write_bool(sign.is_front);
}

pub(crate) fn write_block_actor_data(
    writer: &mut Writer<'_>,
    block: &BlockActorData,
) -> Result<(), ProtocolError> {
    for axis in block.position {
        writer.write_var_i32(axis);
    }
    xo_nbt::encode(writer, NbtEncoding::NetworkLittleEndian, "", &block.data)?;
    Ok(())
}

pub(crate) fn write_update_block_synced(writer: &mut Writer<'_>, update: &UpdateBlockSynced) {
    write_update_block(writer, &update.update);
    writer.write_var_u64(update.actor);
    writer.write_var_u64(match update.change {
        BlockChange::BecomesActor => 1,
        BlockChange::BecomesBlock => 2,
    });
}

pub(crate) fn write_update_block(writer: &mut Writer<'_>, update: &UpdateBlock) {
    for axis in update.position {
        writer.write_var_i32(axis);
    }
    writer.write_var_u32(update.block);
    writer.write_var_u32(update.flags);
    writer.write_var_u32(update.layer);
}

fn read_use_item(reader: &mut Reader<'_>) -> Result<UseItem, ProtocolError> {
    Ok(UseItem {
        action: reader.read_var_i32()?,
        trigger: reader.read_u8()?,
        position: read_block_pos(reader)?,
        face: reader.read_u8()?,
        hotbar_slot: reader.read_var_i32()?,
        hand: reader.read_u8()?,
        held: read_held_item(reader)?,
        player_position: read_vec3(reader)?,
        clicked_position: read_vec3(reader)?,
        block_runtime_id: reader.read_var_u32()?,
        prediction: {
            let prediction = reader.read_u8()?;
            reader.read_u8()?;
            prediction
        },
    })
}

fn skip_legacy_slots(reader: &mut Reader<'_>) -> Result<(), ProtocolError> {
    let count = read_bounded_len(reader, MAX_LEGACY_SLOTS)?;
    for _ in 0..count {
        reader.read_u8()?;
        reader.read_byte_array(MAX_LEGACY_SLOT_BYTES)?;
    }
    Ok(())
}

fn read_transaction_actions(
    reader: &mut Reader<'_>,
) -> Result<Vec<TransactionAction>, ProtocolError> {
    let count = read_bounded_len(reader, MAX_TRANSACTION_ACTIONS)?;
    let mut actions = Vec::with_capacity(count);
    for _ in 0..count {
        let source = reader.read_var_u32()?;
        let window = if reader.read_bool()? {
            Some(reader.read_u8()?)
        } else {
            None
        };
        if reader.read_bool()? {
            reader.read_var_u32()?;
        }
        actions.push(TransactionAction {
            source,
            window,
            slot: reader.read_var_u32()?,
            old: read_held_item(reader)?,
            new: read_held_item(reader)?,
        });
    }
    Ok(actions)
}

pub(crate) fn read_block_pick_request(reader: &mut Reader<'_>) -> Result<[i32; 3], ProtocolError> {
    let position = read_block_pos(reader)?;
    let _with_data = reader.read_bool()?;
    let _hotbar_slot = reader.read_u8()?;
    Ok(position)
}

fn read_block_pos(reader: &mut Reader<'_>) -> Result<[i32; 3], ProtocolError> {
    Ok([
        reader.read_var_i32()?,
        reader.read_var_i32()?,
        reader.read_var_i32()?,
    ])
}

pub(crate) fn read_vec3(reader: &mut Reader<'_>) -> Result<[f32; 3], ProtocolError> {
    Ok([
        reader.read_f32_le()?,
        reader.read_f32_le()?,
        reader.read_f32_le()?,
    ])
}

fn skip_f32s(reader: &mut Reader<'_>, count: usize) -> Result<(), ProtocolError> {
    for _ in 0..count {
        reader.read_f32_le()?;
    }
    Ok(())
}
