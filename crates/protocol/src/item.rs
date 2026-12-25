use std::collections::BTreeMap;
use std::sync::Arc;

use bytes::BytesMut;
use xo_binary::Writer;
use xo_nbt::{NbtEncoding, NbtError, NbtTag};

use crate::biome::BiomeDefinition;
use crate::error::ProtocolError;
use crate::item_upgrade::ItemUpgrades;
use crate::mining::MiningTable;
use crate::pack::PackOffer;
use crate::recipe::CraftingData;

const FNV_OFFSET_BASIS: u32 = 0x811c_9dc5;
const FNV_PRIME: u32 = 0x0100_0193;
const USER_DATA_NBT_MARKER: i16 = -1;
const USER_DATA_NBT_VERSION: u8 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct ItemEntry {
    pub name: String,
    pub runtime_id: i16,
    pub component_based: bool,
    pub version: i32,
    pub data: NbtTag,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ItemStack {
    pub network_id: i32,
    pub count: u16,
    pub metadata: u32,
    pub block_runtime_id: i32,
    pub nbt: Option<Arc<NbtTag>>,
}

impl ItemStack {
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            network_id: 0,
            count: 0,
            metadata: 0,
            block_runtime_id: 0,
            nbt: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CreativeGroup {
    pub category: u8,
    pub name: String,
    pub icon: ItemStack,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CreativeItem {
    pub network_id: u32,
    pub item: ItemStack,
    pub group_index: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreativeContent {
    pub groups: Vec<CreativeGroup>,
    pub items: Vec<CreativeItem>,
    pub shield_runtime_id: i32,
}

impl CreativeContent {
    #[must_use]
    pub fn item(&self, network_id: u32) -> Option<&ItemStack> {
        self.items
            .binary_search_by_key(&network_id, |item| item.network_id)
            .ok()
            .and_then(|index| self.items.get(index))
            .map(|item| &item.item)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VoxelCells {
    pub size: [u8; 3],
    pub storage: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VoxelShape {
    pub cells: VoxelCells,
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    pub z: Vec<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VoxelShapes {
    pub shapes: Vec<VoxelShape>,
    pub names: Vec<(String, u16)>,
    pub custom_shape_count: u16,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CollisionBox {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl CollisionBox {
    pub const CUBE: Self = Self {
        min: [0.0; 3],
        max: [1.0; 3],
    };
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollisionShapes {
    shapes: Vec<Vec<CollisionBox>>,
    blocks: BTreeMap<u32, usize>,
}

impl CollisionShapes {
    #[must_use]
    pub fn new(shapes: Vec<Vec<CollisionBox>>, blocks: BTreeMap<u32, usize>) -> Self {
        Self { shapes, blocks }
    }

    #[must_use]
    pub fn boxes(&self, block: u32) -> &[CollisionBox] {
        self.blocks
            .get(&block)
            .and_then(|shape| self.shapes.get(*shape))
            .map_or(&[CollisionBox::CUBE], Vec::as_slice)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpawnCatalog {
    pub items: Arc<[ItemEntry]>,
    pub creative: Arc<CreativeContent>,
    pub crafting: Arc<CraftingData>,
    pub voxel_shapes: Arc<VoxelShapes>,
    pub biomes: Arc<[BiomeDefinition]>,
    pub stack_sizes: Arc<ItemStackSizes>,
    pub equipment: Arc<EquipmentSlots>,
    pub armour: Arc<ArmourTable>,
    pub blocks: Arc<BlockPalette>,
    pub collision: Arc<CollisionShapes>,
    pub item_upgrades: Arc<ItemUpgrades>,
    pub mining: Arc<MiningTable>,
    pub packs: Arc<PackOffer>,
    pub custom_blocks: Arc<[BlockEntry]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockEntry {
    pub name: String,
    pub data: NbtTag,
}

pub const DEFAULT_MAX_STACK_SIZE: u8 = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EquipmentSlot {
    Head,
    Chest,
    Legs,
    Feet,
    Offhand,
}

impl EquipmentSlot {
    #[must_use]
    pub const fn armour_index(self) -> Option<usize> {
        match self {
            Self::Head => Some(0),
            Self::Chest => Some(1),
            Self::Legs => Some(2),
            Self::Feet => Some(3),
            Self::Offhand => None,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EquipmentSlots {
    slots: BTreeMap<i32, EquipmentSlot>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Armour {
    pub defence: u8,
    pub durability: u16,
    pub knockback_resistance: u8,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ArmourTable {
    pieces: BTreeMap<i32, Armour>,
}

impl ArmourTable {
    #[must_use]
    pub fn new(pieces: BTreeMap<i32, Armour>) -> Self {
        Self { pieces }
    }

    #[must_use]
    pub fn piece(&self, network_id: i32) -> Option<&Armour> {
        self.pieces.get(&network_id)
    }
}

impl EquipmentSlots {
    #[must_use]
    pub fn new(slots: BTreeMap<i32, EquipmentSlot>) -> Self {
        Self { slots }
    }

    #[must_use]
    pub fn slot(&self, network_id: i32) -> Option<EquipmentSlot> {
        self.slots.get(&network_id).copied()
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ItemStackSizes {
    sizes: BTreeMap<i32, u8>,
}

impl ItemStackSizes {
    #[must_use]
    pub fn new(sizes: BTreeMap<i32, u8>) -> Self {
        Self {
            sizes: sizes
                .into_iter()
                .filter(|(_, size)| *size != DEFAULT_MAX_STACK_SIZE)
                .collect(),
        }
    }

    pub fn set(&mut self, network_id: i32, size: u8) {
        if size == DEFAULT_MAX_STACK_SIZE {
            self.sizes.remove(&network_id);
        } else {
            self.sizes.insert(network_id, size);
        }
    }

    #[must_use]
    pub fn max(&self, network_id: i32) -> u8 {
        self.sizes
            .get(&network_id)
            .copied()
            .unwrap_or(DEFAULT_MAX_STACK_SIZE)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockState {
    pub name: String,
    pub states: BTreeMap<String, NbtTag>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockPalette {
    states: BTreeMap<u32, BlockState>,
    by_name: BTreeMap<String, Vec<u32>>,
}

impl BlockPalette {
    #[must_use]
    pub fn new(entries: impl IntoIterator<Item = (u32, BlockState)>) -> Self {
        let mut palette = Self::default();
        for (hash, state) in entries {
            palette.insert(hash, state);
        }
        palette
    }

    pub fn insert(&mut self, hash: u32, state: BlockState) -> bool {
        if self.states.contains_key(&hash) {
            return false;
        }
        let known = self.by_name.entry(state.name.clone()).or_default();
        known.push(hash);
        self.states.insert(hash, state);
        true
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.states.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    pub fn hashes(&self) -> impl ExactSizeIterator<Item = u32> {
        self.states.keys().copied()
    }

    #[must_use]
    pub fn state(&self, hash: u32) -> Option<&BlockState> {
        self.states.get(&hash)
    }

    #[must_use]
    pub fn default_state(&self, name: &str) -> Option<u32> {
        self.by_name.get(name)?.first().copied()
    }

    pub fn states_of(&self, name: &str) -> impl Iterator<Item = &BlockState> {
        self.by_name
            .get(name)
            .into_iter()
            .flatten()
            .filter_map(|hash| self.states.get(hash))
    }

    #[must_use]
    pub fn hash(&self, name: &str, states: &BTreeMap<String, NbtTag>) -> Option<u32> {
        self.by_name.get(name)?.iter().copied().find(|hash| {
            self.states
                .get(hash)
                .is_some_and(|state| &state.states == states)
        })
    }
}

pub fn block_hash(name: &str, states: &BTreeMap<String, NbtTag>) -> Result<u32, NbtError> {
    let root = NbtTag::Compound(BTreeMap::from([
        ("name".to_owned(), NbtTag::String(name.to_owned())),
        ("states".to_owned(), NbtTag::Compound(states.clone())),
    ]));
    let mut encoded = BytesMut::new();
    xo_nbt::encode(
        &mut Writer::new(&mut encoded),
        NbtEncoding::LittleEndian,
        "",
        &root,
    )?;
    Ok(fnv(encoded.iter().copied()))
}

pub fn fnv(bytes: impl IntoIterator<Item = u8>) -> u32 {
    bytes.into_iter().fold(FNV_OFFSET_BASIS, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(FNV_PRIME)
    })
}

impl Default for SpawnCatalog {
    fn default() -> Self {
        Self {
            items: Arc::from(Vec::new()),
            creative: Arc::default(),
            crafting: Arc::default(),
            voxel_shapes: Arc::default(),
            biomes: Arc::from(Vec::new()),
            stack_sizes: Arc::default(),
            equipment: Arc::default(),
            armour: Arc::default(),
            blocks: Arc::default(),
            collision: Arc::default(),
            item_upgrades: Arc::default(),
            mining: Arc::default(),
            packs: Arc::default(),
            custom_blocks: Arc::from(Vec::new()),
        }
    }
}

pub(crate) fn write_item_registry(
    writer: &mut Writer<'_>,
    items: &[ItemEntry],
) -> Result<(), ProtocolError> {
    write_len(writer, items.len())?;
    for item in items {
        writer.write_str(&item.name)?;
        writer.write_i16_le(item.runtime_id);
        writer.write_bool(item.component_based);
        writer.write_var_i32(item.version);
        xo_nbt::encode(writer, NbtEncoding::NetworkLittleEndian, "", &item.data)?;
    }
    Ok(())
}

pub(crate) fn write_creative_content(
    writer: &mut Writer<'_>,
    creative: &CreativeContent,
) -> Result<(), ProtocolError> {
    write_len(writer, creative.groups.len())?;
    for group in &creative.groups {
        writer.write_u8(group.category);
        writer.write_str(&group.name)?;
        write_item_stack(writer, &group.icon, creative.shield_runtime_id)?;
    }
    write_len(writer, creative.items.len())?;
    for item in &creative.items {
        writer.write_var_u32(item.network_id);
        write_item_stack(writer, &item.item, creative.shield_runtime_id)?;
        writer.write_var_u32(item.group_index);
    }
    Ok(())
}

pub(crate) fn write_voxel_shapes(
    writer: &mut Writer<'_>,
    shapes: &VoxelShapes,
) -> Result<(), ProtocolError> {
    write_len(writer, shapes.shapes.len())?;
    for shape in &shapes.shapes {
        for size in shape.cells.size {
            writer.write_u8(size);
        }
        writer.write_byte_array(&shape.cells.storage)?;
        for axis in [&shape.x, &shape.y, &shape.z] {
            write_len(writer, axis.len())?;
            for coordinate in axis.iter() {
                writer.write_f32_le(*coordinate);
            }
        }
    }
    write_len(writer, shapes.names.len())?;
    for (name, id) in &shapes.names {
        writer.write_str(name)?;
        writer.write_u16_le(*id);
    }
    writer.write_u16_le(shapes.custom_shape_count);
    Ok(())
}

pub(crate) fn write_item_stack(
    writer: &mut Writer<'_>,
    stack: &ItemStack,
    shield_runtime_id: i32,
) -> Result<(), ProtocolError> {
    writer.write_var_i32(stack.network_id);
    writer.write_u16_le(stack.count);
    writer.write_var_u32(stack.metadata);
    writer.write_var_i32(stack.block_runtime_id);
    write_item_stack_body(writer, stack, shield_runtime_id)
}

pub(crate) fn write_item_stack_body(
    writer: &mut Writer<'_>,
    stack: &ItemStack,
    shield_runtime_id: i32,
) -> Result<(), ProtocolError> {
    if stack.network_id == 0 {
        writer.write_var_u32(0);
        return Ok(());
    }
    let mut user_data = BytesMut::new();
    let mut data = Writer::new(&mut user_data);
    match stack.nbt.as_ref().filter(|nbt| !is_empty_compound(nbt)) {
        Some(nbt) => {
            data.write_i16_le(USER_DATA_NBT_MARKER);
            data.write_u8(USER_DATA_NBT_VERSION);
            xo_nbt::encode(&mut data, NbtEncoding::LittleEndian, "", nbt)?;
        }
        None => data.write_i16_le(0),
    }
    data.write_u32_le(0);
    data.write_u32_le(0);
    if stack.network_id == shield_runtime_id {
        data.write_i64_le(0);
    }
    writer.write_byte_array(&user_data)?;
    Ok(())
}

fn is_empty_compound(tag: &NbtTag) -> bool {
    tag.as_compound().is_some_and(BTreeMap::is_empty)
}

pub(crate) fn write_len(writer: &mut Writer<'_>, len: usize) -> Result<(), ProtocolError> {
    let len = u32::try_from(len).map_err(|_| ProtocolError::CollectionTooLarge(len))?;
    writer.write_var_u32(len);
    Ok(())
}
