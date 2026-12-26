use xo_binary::{DecodeError, Reader, Writer};

use crate::error::ProtocolError;
use crate::item::{ItemStack, write_item_stack_body, write_len};
use crate::item_text::Enchantment;

pub const MAX_STACK_REQUESTS: usize = 64;
pub const MAX_STACK_ACTIONS: usize = 64;
pub const MAX_STACK_ACTIONS_PER_PACKET: usize = 256;
pub const MAX_FILTER_STRINGS: usize = 64;
pub const MAX_FILTER_STRING_BYTES: usize = 256;
pub const MAX_ITEM_IDENTIFIER_BYTES: usize = 256;

pub const INTERACT_OPEN_INVENTORY: u8 = 6;
pub const CONTAINER_TYPE_INVENTORY: u8 = 0xff;
pub const CONTAINER_TYPE_CHEST: u8 = 0;
pub const CONTAINER_TYPE_CRAFTING_TABLE: u8 = 1;
pub const CONTAINER_TYPE_FURNACE: u8 = 2;
pub const CONTAINER_TYPE_ENCHANTING_TABLE: u8 = 3;
pub const CONTAINER_TYPE_ANVIL: u8 = 5;
pub const CONTAINER_TYPE_BLAST_FURNACE: u8 = 27;
pub const CONTAINER_TYPE_SMOKER: u8 = 28;

pub const CONTAINER_ANVIL_INPUT: u8 = 0;
pub const CONTAINER_ANVIL_MATERIAL: u8 = 1;
pub const CONTAINER_ARMOUR: u8 = 6;
pub const CONTAINER_LEVEL_ENTITY: u8 = 7;
pub const CONTAINER_COMBINED_HOTBAR_AND_INVENTORY: u8 = 12;
pub const CONTAINER_CRAFTING_INPUT: u8 = 13;
pub const CONTAINER_ENCHANTING_INPUT: u8 = 22;
pub const CONTAINER_ENCHANTING_MATERIAL: u8 = 23;
pub const CONTAINER_FURNACE_FUEL: u8 = 24;
pub const CONTAINER_FURNACE_INGREDIENT: u8 = 25;
pub const CONTAINER_FURNACE_RESULT: u8 = 26;
pub const CONTAINER_BLAST_FURNACE_INGREDIENT: u8 = 45;
pub const CONTAINER_SMOKER_INGREDIENT: u8 = 46;
pub const CONTAINER_HOTBAR: u8 = 28;
pub const CONTAINER_INVENTORY: u8 = 29;
pub const CONTAINER_SHULKER_BOX: u8 = 30;
pub const CONTAINER_OFFHAND: u8 = 34;
pub const CONTAINER_BARREL: u8 = 58;
pub const CONTAINER_CURSOR: u8 = 59;
pub const CONTAINER_CREATED_OUTPUT: u8 = 60;

const ACTION_TAKE: u8 = 0;
const ACTION_PLACE: u8 = 1;
const ACTION_SWAP: u8 = 2;
const ACTION_DROP: u8 = 3;
const ACTION_DESTROY: u8 = 4;
const ACTION_CONSUME: u8 = 5;
const ACTION_CREATE: u8 = 6;
const ACTION_TAKE_OUT_CONTAINER: u8 = 8;
const ACTION_LAB_TABLE_COMBINE: u8 = 9;
const ACTION_BEACON_PAYMENT: u8 = 10;
const ACTION_MINE_BLOCK: u8 = 11;
const ACTION_CRAFT_RECIPE: u8 = 12;
const ACTION_CRAFT_RECIPE_AUTO: u8 = 13;
const ACTION_CRAFT_CREATIVE: u8 = 14;
const ACTION_CRAFT_RECIPE_OPTIONAL: u8 = 15;
const ACTION_CRAFT_GRINDSTONE: u8 = 16;
const ACTION_CRAFT_LOOM: u8 = 17;
const ACTION_CRAFT_DISC_PRESS: u8 = 18;
const ACTION_CRAFT_NON_IMPLEMENTED: u8 = 19;
const ACTION_CRAFT_RESULTS_DEPRECATED: u8 = 20;
const ITEM_DESCRIPTOR_INVALID: u32 = 0;
const ITEM_DESCRIPTOR_DEFAULT: u32 = 1;
const ITEM_DESCRIPTOR_MOLANG: u32 = 2;
const ITEM_DESCRIPTOR_TAG: u32 = 3;
const STATUS_OK: u8 = 0;
const STATUS_ERROR: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interact {
    pub action: u8,
    pub target_runtime_id: u64,
    pub position: Option<[f32; 3]>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContainerOpen {
    pub window: u8,
    pub container_type: u8,
    pub position: [i32; 3],
    pub entity_unique_id: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContainerClose {
    pub window: u8,
    pub container_type: u8,
    pub server_side: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContainerSetData {
    pub window: u8,
    pub key: i32,
    pub value: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ItemInstance {
    pub stack: ItemStack,
    pub stack_id: i32,
}

impl ItemInstance {
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            stack: ItemStack::empty(),
            stack_id: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeldItem {
    pub network_id: i32,
    pub count: u16,
    pub metadata: u32,
    pub block_runtime_id: i32,
    pub stack_id: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MobEquipment {
    pub runtime_id: u64,
    pub item: HeldItem,
    pub inventory_slot: u8,
    pub hotbar_slot: u8,
    pub window: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InventoryContent {
    pub window: u32,
    pub items: Vec<ItemInstance>,
    pub shield_runtime_id: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InventorySlot {
    pub window: u32,
    pub slot: u32,
    pub item: ItemInstance,
    pub shield_runtime_id: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SlotRef {
    pub container: u8,
    pub dynamic_id: Option<u32>,
    pub slot: u8,
    pub stack_id: i32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StackAction {
    Take {
        count: u8,
        source: SlotRef,
        destination: SlotRef,
    },
    Place {
        count: u8,
        source: SlotRef,
        destination: SlotRef,
    },
    Swap {
        source: SlotRef,
        destination: SlotRef,
    },
    Drop {
        count: u8,
        source: SlotRef,
    },
    Destroy {
        count: u8,
        source: SlotRef,
    },
    Consume {
        count: u8,
        source: SlotRef,
    },
    Create {
        results_slot: u8,
    },
    CraftCreative {
        creative_id: u32,
        crafts: u8,
    },
    CraftRecipe {
        recipe_id: u32,
        times: u8,
    },
    CraftRecipeAuto {
        recipe_id: u32,
        times: u8,
    },
    CraftRecipeOptional {
        recipe_id: u32,
        name: Option<String>,
    },
    CraftResultsDeprecated,
    MineBlock {
        hotbar_slot: i32,
        predicted_durability: i32,
        stack_id: i32,
    },
    Unsupported(u8),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StackRequest {
    pub id: i32,
    pub actions: Vec<StackAction>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SlotInfo {
    pub slot: u8,
    pub count: u8,
    pub stack_id: i32,
    pub damage: i32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContainerSlots {
    pub container: u8,
    pub dynamic_id: Option<u32>,
    pub slots: Vec<SlotInfo>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StackOutcome {
    Accepted(Vec<ContainerSlots>),
    Rejected,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnchantOption {
    pub id: u32,
    pub levels: u8,
    pub enchantments: Vec<(Enchantment, u8)>,
    pub name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StackResponse {
    pub request_id: i32,
    pub outcome: StackOutcome,
}

pub(crate) fn read_interact(reader: &mut Reader<'_>) -> Result<Interact, ProtocolError> {
    let action = reader.read_u8()?;
    let target_runtime_id = reader.read_var_u64()?;
    let position = if reader.read_bool()? {
        Some([
            reader.read_f32_le()?,
            reader.read_f32_le()?,
            reader.read_f32_le()?,
        ])
    } else {
        None
    };
    Ok(Interact {
        action,
        target_runtime_id,
        position,
    })
}

pub(crate) fn read_container_close(
    reader: &mut Reader<'_>,
) -> Result<ContainerClose, ProtocolError> {
    Ok(ContainerClose {
        window: reader.read_u8()?,
        container_type: reader.read_u8()?,
        server_side: reader.read_bool()?,
    })
}

pub(crate) fn write_container_close(writer: &mut Writer<'_>, close: &ContainerClose) {
    writer.write_u8(close.window);
    writer.write_u8(close.container_type);
    writer.write_bool(close.server_side);
}

pub(crate) fn write_container_open(writer: &mut Writer<'_>, open: &ContainerOpen) {
    writer.write_u8(open.window);
    writer.write_u8(open.container_type);
    for axis in open.position {
        writer.write_var_i32(axis);
    }
    writer.write_var_i64(open.entity_unique_id);
}

pub(crate) fn write_container_set_data(writer: &mut Writer<'_>, data: &ContainerSetData) {
    writer.write_u8(data.window);
    writer.write_var_i32(data.key);
    writer.write_var_i32(data.value);
}

pub(crate) fn read_mob_equipment(reader: &mut Reader<'_>) -> Result<MobEquipment, ProtocolError> {
    Ok(MobEquipment {
        runtime_id: reader.read_var_u64()?,
        item: read_held_item(reader)?,
        inventory_slot: reader.read_u8()?,
        hotbar_slot: reader.read_u8()?,
        window: reader.read_u8()?,
    })
}

fn skip_user_data(reader: &mut Reader<'_>) -> Result<(), ProtocolError> {
    let len = reader.read_var_u32()?;
    let len = usize::try_from(len).map_err(|_| DecodeError::UnexpectedEof)?;
    Ok(reader.skip(len)?)
}

pub(crate) fn read_held_item(reader: &mut Reader<'_>) -> Result<HeldItem, ProtocolError> {
    let network_id = i32::from(reader.read_i16_le()?);
    let count = reader.read_u16_le()?;
    let metadata = reader.read_var_u32()?;
    let stack_id = if reader.read_bool()? {
        reader.read_var_i32()?
    } else {
        0
    };
    let block_runtime_id = i32::from_ne_bytes(reader.read_var_u32()?.to_ne_bytes());
    skip_user_data(reader)?;
    Ok(HeldItem {
        network_id,
        count,
        metadata,
        block_runtime_id,
        stack_id,
    })
}

pub(crate) fn write_inventory_content(
    writer: &mut Writer<'_>,
    content: &InventoryContent,
) -> Result<(), ProtocolError> {
    writer.write_var_u32(content.window);
    write_len(writer, content.items.len())?;
    for item in &content.items {
        write_item_instance(writer, item, content.shield_runtime_id)?;
    }
    writer.write_u8(0);
    writer.write_bool(false);
    write_item_instance(writer, &ItemInstance::empty(), content.shield_runtime_id)
}

pub(crate) fn write_inventory_slot(
    writer: &mut Writer<'_>,
    update: &InventorySlot,
) -> Result<(), ProtocolError> {
    writer.write_var_u32(update.window);
    writer.write_var_u32(update.slot);
    writer.write_bool(false);
    writer.write_bool(false);
    write_item_instance(writer, &update.item, update.shield_runtime_id)
}

pub(crate) fn write_item_instance(
    writer: &mut Writer<'_>,
    item: &ItemInstance,
    shield_runtime_id: i32,
) -> Result<(), ProtocolError> {
    let network_id = i16::try_from(item.stack.network_id)
        .map_err(|_| ProtocolError::ItemIdOutOfRange(item.stack.network_id))?;
    writer.write_i16_le(network_id);
    writer.write_u16_le(item.stack.count);
    writer.write_var_u32(item.stack.metadata);
    writer.write_bool(item.stack_id != 0);
    if item.stack_id != 0 {
        writer.write_var_i32(item.stack_id);
    }
    writer.write_var_u32(u32::from_ne_bytes(
        item.stack.block_runtime_id.to_ne_bytes(),
    ));
    write_item_stack_body(writer, &item.stack, shield_runtime_id)
}

pub(crate) fn read_item_stack_request(
    reader: &mut Reader<'_>,
) -> Result<Vec<StackRequest>, ProtocolError> {
    let count = read_bounded_len(reader, MAX_STACK_REQUESTS)?;
    let mut requests = Vec::with_capacity(count);
    let mut actions = 0;
    for _ in 0..count {
        let request = read_stack_request(reader)?;
        actions += request.actions.len();
        if actions > MAX_STACK_ACTIONS_PER_PACKET {
            return Err(ProtocolError::CollectionLimitExceeded {
                len: actions,
                limit: MAX_STACK_ACTIONS_PER_PACKET,
            });
        }
        requests.push(request);
    }
    Ok(requests)
}

pub(crate) fn read_stack_request(reader: &mut Reader<'_>) -> Result<StackRequest, ProtocolError> {
    let id = reader.read_var_i32()?;
    let action_count = read_bounded_len(reader, MAX_STACK_ACTIONS)?;
    let mut actions = Vec::with_capacity(action_count);
    let mut named = Vec::new();
    for index in 0..action_count {
        let (action, text) = read_stack_action(reader)?;
        named.extend(text.map(|text| (index, text)));
        actions.push(action);
    }
    let text_count = read_bounded_len(reader, MAX_FILTER_STRINGS)?;
    let mut texts = Vec::with_capacity(text_count);
    for _ in 0..text_count {
        texts.push(reader.read_str(MAX_FILTER_STRING_BYTES)?.to_owned());
    }
    reader.read_i32_le()?;
    for (index, text) in named.into_iter().filter(|_| !texts.is_empty()) {
        let text = usize::try_from(text).ok().and_then(|text| texts.get(text));
        match (&mut actions[index], text) {
            (StackAction::CraftRecipeOptional { name, .. }, Some(text)) => {
                *name = Some(text.clone());
            }
            (action, _) => *action = StackAction::Unsupported(ACTION_CRAFT_RECIPE_OPTIONAL),
        }
    }
    Ok(StackRequest { id, actions })
}

fn read_stack_action(reader: &mut Reader<'_>) -> Result<(StackAction, Option<i32>), ProtocolError> {
    let variant = reader.read_var_u32()?;
    reader.read_u8()?;
    let id = u8::try_from(variant)
        .ok()
        .map(|id| {
            if id > ACTION_TAKE_OUT_CONTAINER - 2 {
                id.saturating_add(2)
            } else {
                id
            }
        })
        .ok_or(ProtocolError::UnsupportedStackAction(variant))?;
    let action = match id {
        ACTION_TAKE | ACTION_PLACE => {
            let count = reader.read_u8()?;
            let source = read_slot_ref(reader)?;
            let destination = read_slot_ref(reader)?;
            if id == ACTION_TAKE {
                StackAction::Take {
                    count,
                    source,
                    destination,
                }
            } else {
                StackAction::Place {
                    count,
                    source,
                    destination,
                }
            }
        }
        ACTION_SWAP => StackAction::Swap {
            source: read_slot_ref(reader)?,
            destination: read_slot_ref(reader)?,
        },
        ACTION_DROP => {
            let count = reader.read_u8()?;
            let source = read_slot_ref(reader)?;
            reader.read_bool()?;
            StackAction::Drop { count, source }
        }
        ACTION_DESTROY => StackAction::Destroy {
            count: reader.read_u8()?,
            source: read_slot_ref(reader)?,
        },
        ACTION_CONSUME => StackAction::Consume {
            count: reader.read_u8()?,
            source: read_slot_ref(reader)?,
        },
        ACTION_CREATE => StackAction::Create {
            results_slot: reader.read_u8()?,
        },
        ACTION_CRAFT_CREATIVE => StackAction::CraftCreative {
            creative_id: reader.read_var_u32()?,
            crafts: reader.read_u8()?,
        },
        ACTION_CRAFT_RESULTS_DEPRECATED => {
            let count = read_bounded_len(reader, MAX_STACK_ACTIONS)?;
            for _ in 0..count {
                skip_stack_request_item(reader)?;
            }
            reader.read_u8()?;
            StackAction::CraftResultsDeprecated
        }
        ACTION_MINE_BLOCK => StackAction::MineBlock {
            hotbar_slot: reader.read_var_i32()?,
            predicted_durability: reader.read_var_i32()?,
            stack_id: reader.read_i32_le()?,
        },
        ACTION_LAB_TABLE_COMBINE | ACTION_CRAFT_NON_IMPLEMENTED => StackAction::Unsupported(id),
        ACTION_BEACON_PAYMENT => {
            reader.read_var_i32()?;
            reader.read_var_i32()?;
            StackAction::Unsupported(id)
        }
        ACTION_CRAFT_RECIPE => StackAction::CraftRecipe {
            recipe_id: reader.read_var_u32()?,
            times: reader.read_u8()?,
        },
        ACTION_CRAFT_RECIPE_AUTO => {
            let recipe_id = reader.read_var_u32()?;
            let times = reader.read_u8()?;
            let count = read_bounded_len(reader, MAX_STACK_ACTIONS)?;
            for _ in 0..count {
                skip_item_descriptor_count(reader)?;
            }
            StackAction::CraftRecipeAuto { recipe_id, times }
        }
        ACTION_CRAFT_RECIPE_OPTIONAL => {
            let action = StackAction::CraftRecipeOptional {
                recipe_id: reader.read_var_u32()?,
                name: None,
            };
            return Ok((action, Some(reader.read_i32_le()?)));
        }
        ACTION_CRAFT_GRINDSTONE => {
            reader.read_i32_le()?;
            reader.read_u8()?;
            reader.read_var_i32()?;
            StackAction::Unsupported(id)
        }
        ACTION_CRAFT_LOOM | ACTION_CRAFT_DISC_PRESS => {
            reader.read_str(MAX_ITEM_IDENTIFIER_BYTES)?;
            reader.read_u8()?;
            StackAction::Unsupported(id)
        }
        _ => return Err(ProtocolError::UnsupportedStackAction(variant)),
    };
    Ok((action, None))
}

fn skip_item_descriptor_count(reader: &mut Reader<'_>) -> Result<(), ProtocolError> {
    let variant = reader.read_var_u32()?;
    reader.read_u8()?;
    match variant {
        ITEM_DESCRIPTOR_INVALID => {}
        ITEM_DESCRIPTOR_DEFAULT => {
            reader.read_str(MAX_ITEM_IDENTIFIER_BYTES)?;
            reader.read_var_i32()?;
        }
        ITEM_DESCRIPTOR_MOLANG => {
            reader.read_str(MAX_ITEM_IDENTIFIER_BYTES)?;
            reader.read_i16_le()?;
        }
        ITEM_DESCRIPTOR_TAG => {
            reader.read_str(MAX_ITEM_IDENTIFIER_BYTES)?;
        }
        other => return Err(ProtocolError::UnsupportedItemDescriptor(other)),
    }
    reader.read_u16_le()?;
    Ok(())
}

fn skip_stack_request_item(reader: &mut Reader<'_>) -> Result<(), ProtocolError> {
    let variant = reader.read_var_u32()?;
    reader.read_u8()?;
    match variant {
        ITEM_DESCRIPTOR_INVALID => {}
        ITEM_DESCRIPTOR_DEFAULT => {
            reader.read_str(MAX_ITEM_IDENTIFIER_BYTES)?;
            reader.read_var_i32()?;
        }
        other => return Err(ProtocolError::UnsupportedItemDescriptor(other)),
    }
    reader.read_i16_le()?;
    reader.read_var_u32()?;
    skip_user_data(reader)?;
    Ok(())
}

fn read_slot_ref(reader: &mut Reader<'_>) -> Result<SlotRef, ProtocolError> {
    let container = reader.read_u8()?;
    let dynamic_id = if reader.read_bool()? {
        Some(reader.read_u32_le()?)
    } else {
        None
    };
    Ok(SlotRef {
        container,
        dynamic_id,
        slot: reader.read_u8()?,
        stack_id: reader.read_i32_le()?,
    })
}

pub(crate) fn write_enchant_options(
    writer: &mut Writer<'_>,
    options: &[EnchantOption],
) -> Result<(), ProtocolError> {
    write_len(writer, options.len())?;
    for option in options {
        writer.write_u8(option.levels);
        writer.write_i32_le(0);
        write_len(writer, option.enchantments.len())?;
        for (enchantment, level) in &option.enchantments {
            writer.write_u8(*enchantment as u8);
            writer.write_u8(*level);
        }
        write_len(writer, 0)?;
        write_len(writer, 0)?;
        writer.write_str(&option.name)?;
        writer.write_var_u32(option.id);
    }
    Ok(())
}

pub(crate) fn write_item_stack_response(
    writer: &mut Writer<'_>,
    responses: &[StackResponse],
) -> Result<(), ProtocolError> {
    write_len(writer, responses.len())?;
    for response in responses {
        match &response.outcome {
            StackOutcome::Accepted(containers) => {
                writer.write_u8(STATUS_OK);
                writer.write_var_i32(response.request_id);
                writer.write_bool(!containers.is_empty());
                if !containers.is_empty() {
                    write_containers(writer, containers)?;
                }
            }
            StackOutcome::Rejected => {
                writer.write_u8(STATUS_ERROR);
                writer.write_var_i32(response.request_id);
                writer.write_bool(false);
            }
        }
    }
    Ok(())
}

fn write_containers(
    writer: &mut Writer<'_>,
    containers: &[ContainerSlots],
) -> Result<(), ProtocolError> {
    write_len(writer, containers.len())?;
    for container in containers {
        writer.write_u8(container.container);
        writer.write_bool(container.dynamic_id.is_some());
        if let Some(dynamic_id) = container.dynamic_id {
            writer.write_u32_le(dynamic_id);
        }
        write_len(writer, container.slots.len())?;
        for slot in &container.slots {
            writer.write_u8(slot.slot);
            writer.write_u8(slot.slot);
            writer.write_u8(slot.count);
            writer.write_bool(slot.stack_id > 0);
            if slot.stack_id > 0 {
                writer.write_var_i32(slot.stack_id);
            }
            writer.write_str("")?;
            writer.write_bool(false);
            writer.write_var_i32(slot.damage.clamp(0, i16::MAX.into()));
        }
    }
    Ok(())
}

pub(crate) fn read_bounded_len(
    reader: &mut Reader<'_>,
    limit: usize,
) -> Result<usize, ProtocolError> {
    let len = reader.read_var_u32()? as usize;
    if len > limit {
        return Err(ProtocolError::CollectionLimitExceeded { len, limit });
    }
    Ok(len)
}
