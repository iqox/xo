use std::collections::BTreeMap;
use std::sync::Arc;

use bytes::BytesMut;
use xo_binary::{Reader, Writer};
use xo_nbt::{NbtEncoding, NbtError, NbtTag};
use xo_protocol::{EquipmentSlot, ItemStack, SpawnCatalog};
use xo_world::BLOCK_STATE_VERSION;

use crate::inventory::{ARMOUR_SLOTS, HOTBAR_SLOTS, INVENTORY_SLOTS, InventoryItems};

pub const RECORD_VERSION: i32 = 1;

const VERSION: &str = "FormatVersion";
const POSITION: &str = "Pos";
const ROTATION: &str = "Rotation";
const HELD_SLOT: &str = "SelectedInventorySlot";
const INVENTORY: &str = "Inventory";
const ARMOUR: &str = "Armor";
const OFFHAND: &str = "Offhand";
const CURSOR: &str = "Cursor";
pub(crate) const SLOT: &str = "Slot";
pub(crate) const NAME: &str = "Name";
pub(crate) const COUNT: &str = "Count";
pub(crate) const DAMAGE: &str = "Damage";
pub(crate) const BLOCK: &str = "Block";
pub(crate) const TAG: &str = "tag";

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum RecordError {
    #[error(transparent)]
    Nbt(#[from] NbtError),
    #[error("unsupported player version {0}")]
    UnsupportedVersion(i32),
    #[error("field `{0}` is missing or has another type")]
    InvalidField(&'static str),
    #[error("the catalog has no item {0}")]
    UnknownItemId(i32),
    #[error("the catalog has no item named {0}")]
    UnknownItem(String),
    #[error("the block palette has no block {0:#010x}")]
    UnknownBlock(u32),
    #[error("the block palette has no state of {0} with the stored properties")]
    UnknownState(String),
    #[error("slot {slot} of `{list}` is repeated or does not exist")]
    InvalidSlot { list: &'static str, slot: i8 },
    #[error("a stack of {count} {name} is not possible")]
    InvalidCount { name: String, count: i32 },
    #[error("{0} is worn in the wrong slot")]
    WrongEquipment(String),
    #[error("{0} bytes after the player")]
    TrailingBytes(usize),
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum AccountKey {
    Xuid(String),
    Uuid([u8; 16]),
}

impl AccountKey {
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::Xuid(xuid) => [b"xuid:", xuid.as_bytes()].concat(),
            Self::Uuid(uuid) => [b"uuid:", uuid.as_slice()].concat(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerRecord {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub items: InventoryItems,
}

impl PlayerRecord {
    pub fn to_disk(&self, catalog: &SpawnCatalog) -> Result<Vec<u8>, RecordError> {
        let items = &self.items;
        let held_slot = i8::try_from(items.held_slot)
            .ok()
            .filter(|_| items.held_slot < HOTBAR_SLOTS)
            .ok_or(RecordError::InvalidField(HELD_SLOT))?;
        let root = compound([
            (VERSION, NbtTag::Int(RECORD_VERSION)),
            (POSITION, floats(self.position)),
            (ROTATION, floats(self.rotation)),
            (HELD_SLOT, NbtTag::Byte(held_slot)),
            (INVENTORY, write_stacks(&items.slots, catalog)?),
            (ARMOUR, write_stacks(&items.armour, catalog)?),
            (
                OFFHAND,
                write_stacks(std::slice::from_ref(&items.offhand), catalog)?,
            ),
            (
                CURSOR,
                write_stacks(std::slice::from_ref(&items.cursor), catalog)?,
            ),
        ]);
        let mut bytes = BytesMut::new();
        xo_nbt::encode(
            &mut Writer::new(&mut bytes),
            NbtEncoding::LittleEndian,
            "",
            &root,
        )?;
        Ok(bytes.into())
    }

    pub fn from_disk(bytes: &[u8], catalog: &SpawnCatalog) -> Result<Self, RecordError> {
        let mut reader = Reader::new(bytes);
        let (_, root) = xo_nbt::decode(&mut reader, NbtEncoding::LittleEndian)?;
        if reader.remaining() != 0 {
            return Err(RecordError::TrailingBytes(reader.remaining()));
        }
        let version = field(&root, VERSION, NbtTag::as_i32)?;
        if version != RECORD_VERSION {
            return Err(RecordError::UnsupportedVersion(version));
        }
        let held_slot = u8::try_from(field(&root, HELD_SLOT, NbtTag::as_i8)?)
            .ok()
            .filter(|slot| *slot < HOTBAR_SLOTS)
            .ok_or(RecordError::InvalidField(HELD_SLOT))?;
        let slots = read_stacks::<INVENTORY_SLOTS>(&root, INVENTORY, catalog, |_, _| true)?;
        let armour = read_stacks::<ARMOUR_SLOTS>(&root, ARMOUR, catalog, |index, stack| {
            let slot = catalog.equipment.slot(stack.network_id);
            stack.count == 1 && slot.and_then(EquipmentSlot::armour_index) == Some(index)
        })?;
        let [offhand] = read_stacks::<1>(&root, OFFHAND, catalog, |_, stack| {
            catalog.equipment.slot(stack.network_id) == Some(EquipmentSlot::Offhand)
        })?;
        let [cursor] = read_stacks::<1>(&root, CURSOR, catalog, |_, _| true)?;
        Ok(Self {
            position: read_floats(&root, POSITION)?,
            rotation: read_floats(&root, ROTATION)?,
            items: InventoryItems {
                slots,
                armour,
                offhand,
                cursor,
                held_slot,
            },
        })
    }
}

fn compound<const N: usize>(fields: [(&str, NbtTag); N]) -> NbtTag {
    NbtTag::Compound(BTreeMap::from(
        fields.map(|(name, value)| (name.to_owned(), value)),
    ))
}

fn floats(values: [f32; 3]) -> NbtTag {
    NbtTag::List(values.map(NbtTag::Float).to_vec())
}

fn field<'a, T>(
    tag: &'a NbtTag,
    name: &'static str,
    read: impl FnOnce(&'a NbtTag) -> Option<T>,
) -> Result<T, RecordError> {
    tag.get(name)
        .and_then(read)
        .ok_or(RecordError::InvalidField(name))
}

fn read_floats(root: &NbtTag, name: &'static str) -> Result<[f32; 3], RecordError> {
    match field(root, name, NbtTag::as_list)? {
        [NbtTag::Float(x), NbtTag::Float(y), NbtTag::Float(z)]
            if [x, y, z].iter().all(|value| value.is_finite()) =>
        {
            Ok([*x, *y, *z])
        }
        _ => Err(RecordError::InvalidField(name)),
    }
}

fn write_stacks(
    stacks: &[Option<ItemStack>],
    catalog: &SpawnCatalog,
) -> Result<NbtTag, RecordError> {
    (0_i8..)
        .zip(stacks)
        .filter_map(|(slot, stack)| Some((slot, stack.as_ref()?)))
        .map(|(slot, stack)| write_stack(slot, stack, catalog))
        .collect::<Result<Vec<_>, RecordError>>()
        .map(NbtTag::List)
}

pub(crate) fn write_stack(
    slot: i8,
    stack: &ItemStack,
    catalog: &SpawnCatalog,
) -> Result<NbtTag, RecordError> {
    let entry = catalog
        .items
        .iter()
        .find(|entry| i32::from(entry.runtime_id) == stack.network_id)
        .ok_or(RecordError::UnknownItemId(stack.network_id))?;
    let mut fields = BTreeMap::from([
        (SLOT.to_owned(), NbtTag::Byte(slot)),
        (NAME.to_owned(), NbtTag::String(entry.name.clone())),
        (COUNT.to_owned(), NbtTag::Int(i32::from(stack.count))),
        (DAMAGE.to_owned(), NbtTag::Int(stack.metadata.cast_signed())),
    ]);
    if stack.block_runtime_id != 0 {
        let hash = stack.block_runtime_id.cast_unsigned();
        let state = catalog
            .blocks
            .state(hash)
            .ok_or(RecordError::UnknownBlock(hash))?;
        let block = compound([
            ("name", NbtTag::String(state.name.clone())),
            ("states", NbtTag::Compound(state.states.clone())),
            ("version", NbtTag::Int(BLOCK_STATE_VERSION)),
        ]);
        fields.insert(BLOCK.to_owned(), block);
    }
    if let Some(nbt) = &stack.nbt {
        fields.insert(TAG.to_owned(), NbtTag::clone(nbt));
    }
    Ok(NbtTag::Compound(fields))
}

fn read_stacks<const N: usize>(
    root: &NbtTag,
    list: &'static str,
    catalog: &SpawnCatalog,
    fits: impl Fn(usize, &ItemStack) -> bool,
) -> Result<[Option<ItemStack>; N], RecordError> {
    let mut stacks = std::array::from_fn(|_| None);
    for stored in field(root, list, NbtTag::as_list)? {
        let slot = field(stored, SLOT, NbtTag::as_i8)?;
        let index = usize::try_from(slot)
            .ok()
            .filter(|index| matches!(stacks.get(*index), Some(None)))
            .ok_or(RecordError::InvalidSlot { list, slot })?;
        let (name, stack) = read_stack(stored, catalog)?;
        if !fits(index, &stack) {
            return Err(RecordError::WrongEquipment(name.to_owned()));
        }
        stacks[index] = Some(stack);
    }
    Ok(stacks)
}

fn read_stack<'a>(
    stored: &'a NbtTag,
    catalog: &SpawnCatalog,
) -> Result<(&'a str, ItemStack), RecordError> {
    let name = field(stored, NAME, NbtTag::as_str)?;
    let network_id = catalog
        .items
        .iter()
        .find(|entry| entry.name == name)
        .map(|entry| i32::from(entry.runtime_id))
        .ok_or_else(|| RecordError::UnknownItem(name.to_owned()))?;
    let count = field(stored, COUNT, NbtTag::as_i32)?;
    let count = u16::try_from(count)
        .ok()
        .filter(|count| (1..=u16::from(catalog.stack_sizes.max(network_id))).contains(count))
        .ok_or_else(|| RecordError::InvalidCount {
            name: name.to_owned(),
            count,
        })?;
    let block_runtime_id = match stored.get(BLOCK) {
        Some(block) => read_block(block, catalog)?.cast_signed(),
        None => 0,
    };
    let stack = ItemStack {
        network_id,
        count,
        metadata: field(stored, DAMAGE, NbtTag::as_i32)?.cast_unsigned(),
        block_runtime_id,
        nbt: stored.get(TAG).cloned().map(Arc::new),
    };
    Ok((name, stack))
}

pub(crate) fn read_block(block: &NbtTag, catalog: &SpawnCatalog) -> Result<u32, RecordError> {
    let name = block.get("name").and_then(NbtTag::as_str);
    let states = block.get("states").and_then(NbtTag::as_compound);
    let (Some(name), Some(states)) = (name, states) else {
        return Err(RecordError::InvalidField(BLOCK));
    };
    catalog
        .blocks
        .hash(name, states)
        .ok_or_else(|| RecordError::UnknownState(name.to_owned()))
}
