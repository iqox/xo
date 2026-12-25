#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod mining;

use std::collections::BTreeMap;
use std::sync::Arc;

use bytes::BytesMut;
use thiserror::Error;
use xo_binary::{Reader, Writer};
use xo_nbt::{NbtEncoding, NbtError, NbtTag};
use xo_protocol::{
    Armour, ArmourTable, BiomeDefinition, BlockPalette, BlockState, CollisionBox, CollisionShapes,
    CreativeContent, CreativeGroup, CreativeItem, DEFAULT_MAX_STACK_SIZE, EquipmentSlot,
    EquipmentSlots, ItemEntry, ItemRenames, ItemStack, ItemStackSizes, ItemUpgrades, SpawnCatalog,
    VoxelCells, VoxelShape, VoxelShapes,
};

use mining::number;
pub use mining::{BLOCK_DROPS, BLOCK_MINING, TOOLS, mining_table};

pub const VANILLA_ITEMS_NBT: &[u8] = include_bytes!("../data/vanilla_items.nbt");
pub const CREATIVE_ITEMS_NBT: &[u8] = include_bytes!("../data/creative_items.nbt");
pub const VOXEL_SHAPES_NBT: &[u8] = include_bytes!("../data/voxel_shapes.nbt");
pub const BLOCK_STATES_NBT: &[u8] = include_bytes!("../data/block_states.nbt");
pub const COLLISION_SHAPES_NBT: &[u8] = include_bytes!("../data/collision_shapes.nbt");
pub const BLOCK_UPGRADES_NBT: &[u8] = include_bytes!("../data/block_upgrades.nbt");
pub const BIOME_DEFINITIONS_NBT: &[u8] = include_bytes!("../data/biome_definitions.nbt");
pub const ITEM_UPGRADES_NBT: &[u8] = include_bytes!("../data/item_upgrades.nbt");
pub const MAX_STACK_SIZES: &str = include_str!("../data/max_stack_sizes.txt");

pub const EQUIPMENT_SLOTS: &str = include_str!("../data/equipment_slots.txt");

pub const ARMOUR: &str = include_str!("../data/armour.txt");

pub const MAX_BLOCK_STATES: usize = 65_536;

pub const UNKNOWN_BLOCK: &str = "minecraft:unknown";
pub const UNKNOWN_BLOCK_HASH: u32 = 0xffff_fffe;
pub const SHIELD: &str = "minecraft:shield";

const ARMOUR_PIECE: &str = "armour";
const FNV_OFFSET_BASIS: u32 = 0x811c_9dc5;
const FNV_PRIME: u32 = 0x0100_0193;

pub type BlockStates = BTreeMap<String, NbtTag>;

#[derive(Debug, Error, PartialEq)]
pub enum VanillaError {
    #[error(transparent)]
    Nbt(#[from] NbtError),
    #[error("missing or mistyped field `{0}`")]
    MissingField(&'static str),
    #[error("field `{0}` is out of range")]
    OutOfRange(&'static str),
    #[error("creative item `{0}` is not in the item registry")]
    UnknownItem(String),
    #[error("item `{0}` is listed more than once")]
    DuplicateItem(String),
    #[error("block `{0}` is not in the block palette")]
    UnknownBlock(String),
    #[error("block `{0}` is listed more than once")]
    DuplicateBlock(String),
    #[error("the collision shapes belong to another block palette")]
    PaletteMismatch,
    #[error("block state `{state}` of `{block}` has an unsupported tag type")]
    UnsupportedState { block: String, state: String },
}

pub fn load() -> Result<SpawnCatalog, VanillaError> {
    let items = item_entries(VANILLA_ITEMS_NBT)?;
    let defaults = default_block_states(BLOCK_STATES_NBT)?;
    let creative = creative_content(CREATIVE_ITEMS_NBT, &items, &defaults)?;
    let voxel_shapes = voxel_shapes(VOXEL_SHAPES_NBT)?;
    let biomes = biome_definitions(BIOME_DEFINITIONS_NBT)?;
    let stack_sizes = stack_sizes(&items, MAX_STACK_SIZES)?;
    let equipment = equipment_slots(&items, EQUIPMENT_SLOTS)?;
    let armour = armour_table(&items, ARMOUR)?;
    let blocks = block_palette(BLOCK_STATES_NBT)?;
    let collision = collision_shapes(COLLISION_SHAPES_NBT, &blocks)?;
    let item_upgrades = item_upgrades(ITEM_UPGRADES_NBT)?;
    let tables = [BLOCK_MINING, BLOCK_DROPS, TOOLS];
    let mining = mining_table(&items, &creative, &blocks, tables)?;
    Ok(SpawnCatalog {
        items: Arc::from(items),
        creative: Arc::new(creative),
        voxel_shapes: Arc::new(voxel_shapes),
        biomes: Arc::from(biomes),
        stack_sizes: Arc::new(stack_sizes),
        equipment: Arc::new(equipment),
        armour: Arc::new(armour),
        blocks: Arc::new(blocks),
        collision: Arc::new(collision),
        item_upgrades: Arc::new(item_upgrades),
        mining: Arc::new(mining),
        packs: Arc::default(),
    })
}

pub fn network_block_hash(name: &str, states: &BlockStates) -> Result<u32, VanillaError> {
    if name == UNKNOWN_BLOCK {
        return Ok(UNKNOWN_BLOCK_HASH);
    }
    if let Some((state, _)) = states.iter().find(|(_, value)| {
        !matches!(
            value,
            NbtTag::Byte(_) | NbtTag::Short(_) | NbtTag::Int(_) | NbtTag::String(_)
        )
    }) {
        return Err(VanillaError::UnsupportedState {
            block: name.to_owned(),
            state: state.clone(),
        });
    }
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

fn fnv(bytes: impl IntoIterator<Item = u8>) -> u32 {
    bytes.into_iter().fold(FNV_OFFSET_BASIS, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(FNV_PRIME)
    })
}

pub fn item_entries(source: &[u8]) -> Result<Vec<ItemEntry>, VanillaError> {
    let root = decode_root(source)?;
    root.as_compound()
        .ok_or(VanillaError::MissingField("items"))?
        .iter()
        .map(|(name, entry)| {
            Ok(ItemEntry {
                name: name.clone(),
                runtime_id: i16::try_from(int(entry, "runtime_id")?)
                    .map_err(|_| VanillaError::OutOfRange("runtime_id"))?,
                component_based: byte(entry, "component_based")? != 0,
                version: int(entry, "version")?,
                data: entry
                    .get("data")
                    .cloned()
                    .unwrap_or_else(|| NbtTag::Compound(BTreeMap::new())),
            })
        })
        .collect()
}

pub fn default_block_states(source: &[u8]) -> Result<BTreeMap<String, BlockStates>, VanillaError> {
    let mut reader = Reader::new(source);
    let mut defaults = BTreeMap::new();
    while reader.remaining() > 0 {
        let (_, state) = xo_nbt::decode(&mut reader, NbtEncoding::NetworkLittleEndian)?;
        let name = string(&state, "name")?;
        if !defaults.contains_key(name) {
            let states = compound(&state, "states")?.clone();
            defaults.insert(name.to_owned(), states);
        }
    }
    Ok(defaults)
}

pub fn stack_sizes(items: &[ItemEntry], table: &str) -> Result<ItemStackSizes, VanillaError> {
    let runtime_ids: BTreeMap<&str, i32> = items
        .iter()
        .map(|item| (item.name.as_str(), i32::from(item.runtime_id)))
        .collect();
    let mut sizes = BTreeMap::new();
    for line in table.lines().filter(|line| !line.trim().is_empty()) {
        if sizes.len() >= items.len() {
            return Err(VanillaError::OutOfRange("max_stack_size"));
        }
        let (name, size) = line
            .split_once(' ')
            .ok_or(VanillaError::MissingField("max_stack_size"))?;
        let runtime_id = runtime_ids
            .get(name)
            .copied()
            .ok_or_else(|| VanillaError::UnknownItem(name.to_owned()))?;
        let size = size
            .parse::<u8>()
            .ok()
            .filter(|size| (1..=DEFAULT_MAX_STACK_SIZE).contains(size))
            .ok_or(VanillaError::OutOfRange("max_stack_size"))?;
        if sizes.insert(runtime_id, size).is_some() {
            return Err(VanillaError::DuplicateItem(name.to_owned()));
        }
    }
    for item in items {
        if let Some(size) = component_stack_size(&item.data)? {
            sizes.insert(i32::from(item.runtime_id), size);
        }
    }
    Ok(ItemStackSizes::new(sizes))
}

pub fn equipment_slots(items: &[ItemEntry], table: &str) -> Result<EquipmentSlots, VanillaError> {
    let runtime_ids: BTreeMap<&str, i32> = items
        .iter()
        .map(|item| (item.name.as_str(), i32::from(item.runtime_id)))
        .collect();
    let mut slots = BTreeMap::new();
    for line in table.lines().filter(|line| !line.trim().is_empty()) {
        let (name, slot) = line
            .split_once(' ')
            .ok_or(VanillaError::MissingField("equipment_slot"))?;
        let runtime_id = runtime_ids
            .get(name)
            .copied()
            .ok_or_else(|| VanillaError::UnknownItem(name.to_owned()))?;
        let slot = match slot {
            "head" => EquipmentSlot::Head,
            "chest" => EquipmentSlot::Chest,
            "legs" => EquipmentSlot::Legs,
            "feet" => EquipmentSlot::Feet,
            "offhand" => EquipmentSlot::Offhand,
            _ => return Err(VanillaError::OutOfRange("equipment_slot")),
        };
        if slots.insert(runtime_id, slot).is_some() {
            return Err(VanillaError::DuplicateItem(name.to_owned()));
        }
    }
    Ok(EquipmentSlots::new(slots))
}

pub fn armour_table(items: &[ItemEntry], table: &str) -> Result<ArmourTable, VanillaError> {
    let mut pieces = BTreeMap::new();
    for line in table.lines().filter(|line| !line.trim().is_empty()) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [name, defence, durability, resistance] = fields[..] else {
            return Err(VanillaError::MissingField(ARMOUR_PIECE));
        };
        let item = items
            .iter()
            .find(|item| item.name == name)
            .ok_or_else(|| VanillaError::UnknownItem(name.to_owned()))?;
        let piece = Armour {
            defence: number(defence, ARMOUR_PIECE)?,
            durability: number(durability, ARMOUR_PIECE)?,
            knockback_resistance: number(resistance, ARMOUR_PIECE)?,
        };
        if piece.durability == 0 || piece.defence > 20 || piece.knockback_resistance > 25 {
            return Err(VanillaError::OutOfRange(ARMOUR_PIECE));
        }
        if pieces.insert(i32::from(item.runtime_id), piece).is_some() {
            return Err(VanillaError::DuplicateItem(name.to_owned()));
        }
    }
    Ok(ArmourTable::new(pieces))
}

pub fn block_palette(source: &[u8]) -> Result<BlockPalette, VanillaError> {
    let mut reader = Reader::new(source);
    let mut entries = Vec::new();
    while reader.remaining() > 0 {
        if entries.len() >= MAX_BLOCK_STATES {
            return Err(VanillaError::OutOfRange("block states"));
        }
        let (_, state) = xo_nbt::decode(&mut reader, NbtEncoding::NetworkLittleEndian)?;
        let name = string(&state, "name")?.to_owned();
        let states = compound(&state, "states")?.clone();
        let hash = network_block_hash(&name, &states)?;
        entries.push((hash, BlockState { name, states }));
    }
    Ok(BlockPalette::new(entries))
}

pub fn biome_definitions(source: &[u8]) -> Result<Vec<BiomeDefinition>, VanillaError> {
    let root = decode_root(source)?;
    list(&root, "biomes")?
        .iter()
        .map(|biome| {
            let tags = list(biome, "tags")?
                .iter()
                .map(|tag| Some(tag.as_str()?.to_owned()))
                .collect::<Option<Vec<String>>>()
                .ok_or(VanillaError::MissingField("tags"))?;
            Ok(BiomeDefinition {
                name: string(biome, "name")?.to_owned(),
                temperature: float(biome, "temperature")?,
                downfall: float(biome, "downfall")?,
                foliage_snow: float(biome, "foliage_snow")?,
                depth: float(biome, "depth")?,
                scale: float(biome, "scale")?,
                map_water_color: int(biome, "map_water_color")?,
                rain: byte(biome, "rain")? != 0,
                tags,
            })
        })
        .collect()
}

pub fn item_upgrades(source: &[u8]) -> Result<ItemUpgrades, VanillaError> {
    let mut reader = Reader::new(source);
    let mut versions = Vec::new();
    while reader.remaining() != 0 {
        let (_, root) = xo_nbt::decode(&mut reader, NbtEncoding::NetworkLittleEndian)?;
        let renamed = renames(&root, "renamed")?
            .map(|(old, new)| Some((old.clone(), new.as_str()?.to_owned())))
            .collect::<Option<_>>()
            .ok_or(VanillaError::MissingField("renamed"))?;
        let mut split = BTreeMap::new();
        for (old, names) in renames(&root, "remapped")? {
            let names = names
                .as_compound()
                .ok_or(VanillaError::MissingField("remapped"))?;
            for (metadata, new) in names {
                let metadata = metadata
                    .parse()
                    .map_err(|_| VanillaError::OutOfRange("remapped"))?;
                let new = new.as_str().ok_or(VanillaError::MissingField("remapped"))?;
                split.insert((old.clone(), metadata), new.to_owned());
            }
        }
        versions.push(ItemRenames { renamed, split });
    }
    Ok(ItemUpgrades::new(versions))
}

fn renames<'a>(
    root: &'a NbtTag,
    field: &'static str,
) -> Result<impl Iterator<Item = (&'a String, &'a NbtTag)>, VanillaError> {
    let names = root.get(field).and_then(NbtTag::as_compound);
    Ok(names.ok_or(VanillaError::MissingField(field))?.iter())
}

pub fn collision_shapes(
    source: &[u8],
    palette: &BlockPalette,
) -> Result<CollisionShapes, VanillaError> {
    let root = decode_root(source)?;
    let expected = fnv(palette.hashes().flat_map(u32::to_le_bytes));
    if int(&root, "palette")?.cast_unsigned() != expected {
        return Err(VanillaError::PaletteMismatch);
    }
    let shapes = list(&root, "shapes")?
        .iter()
        .map(collision_boxes)
        .collect::<Result<Vec<_>, VanillaError>>()?;
    let indices = bytes(&root, "blocks")?;
    let (indices, rest) = indices.as_chunks::<2>();
    if indices.len() != palette.len() || !rest.is_empty() {
        return Err(VanillaError::PaletteMismatch);
    }
    let blocks = palette
        .hashes()
        .zip(indices)
        .map(|(block, index)| {
            let index = usize::from(u16::from_le_bytes(*index));
            if index >= shapes.len() {
                return Err(VanillaError::OutOfRange("blocks"));
            }
            Ok((block, index))
        })
        .collect::<Result<BTreeMap<_, _>, VanillaError>>()?;
    Ok(CollisionShapes::new(shapes, blocks))
}

fn collision_boxes(shape: &NbtTag) -> Result<Vec<CollisionBox>, VanillaError> {
    let NbtTag::List(coordinates) = shape else {
        return Err(VanillaError::MissingField("shapes"));
    };
    let coordinates = coordinates
        .iter()
        .map(|coordinate| match coordinate {
            NbtTag::Float(coordinate) => Ok(*coordinate),
            _ => Err(VanillaError::MissingField("shapes")),
        })
        .collect::<Result<Vec<f32>, VanillaError>>()?;
    let (boxes, rest) = coordinates.as_chunks::<6>();
    let valid = |[x, y, z, right, top, front]: &[f32; 6]| {
        [(x, right), (y, top), (z, front)]
            .iter()
            .all(|(low, high)| low.is_finite() && high.is_finite() && low <= high)
    };
    if !rest.is_empty() || !boxes.iter().all(valid) {
        return Err(VanillaError::OutOfRange("shapes"));
    }
    Ok(boxes
        .iter()
        .map(|[x, y, z, right, top, front]| CollisionBox {
            min: [*x, *y, *z],
            max: [*right, *top, *front],
        })
        .collect())
}

fn component_stack_size(data: &NbtTag) -> Result<Option<u8>, VanillaError> {
    let Some(component) = data
        .get("components")
        .and_then(|components| components.get("minecraft:max_stack_size"))
    else {
        return Ok(None);
    };
    let value = component.get("value").unwrap_or(component);
    let size = match value {
        NbtTag::Byte(size) => i32::from(*size),
        NbtTag::Short(size) => i32::from(*size),
        NbtTag::Int(size) => *size,
        _ => return Err(VanillaError::MissingField("minecraft:max_stack_size")),
    };
    u8::try_from(size)
        .ok()
        .filter(|size| (1..=DEFAULT_MAX_STACK_SIZE).contains(size))
        .map(Some)
        .ok_or(VanillaError::OutOfRange("minecraft:max_stack_size"))
}

pub fn creative_content(
    source: &[u8],
    items: &[ItemEntry],
    defaults: &BTreeMap<String, BlockStates>,
) -> Result<CreativeContent, VanillaError> {
    let root = decode_root(source)?;
    let runtime_ids: BTreeMap<&str, i16> = items
        .iter()
        .map(|item| (item.name.as_str(), item.runtime_id))
        .collect();
    let resolver = StackResolver {
        runtime_ids: &runtime_ids,
        defaults,
    };

    let groups = list(&root, "groups")?
        .iter()
        .map(|group| {
            Ok(CreativeGroup {
                category: u8::try_from(int(group, "category")?)
                    .map_err(|_| VanillaError::OutOfRange("category"))?,
                name: string(group, "name")?.to_owned(),
                icon: resolver.stack(
                    group
                        .get("icon")
                        .ok_or(VanillaError::MissingField("icon"))?,
                )?,
            })
        })
        .collect::<Result<Vec<_>, VanillaError>>()?;

    let items = list(&root, "items")?
        .iter()
        .enumerate()
        .map(|(index, item)| {
            Ok(CreativeItem {
                network_id: u32::try_from(index + 1)
                    .map_err(|_| VanillaError::OutOfRange("items"))?,
                item: resolver.stack(item)?,
                group_index: match item.get("group_index") {
                    Some(_) => u32::try_from(int(item, "group_index")?)
                        .map_err(|_| VanillaError::OutOfRange("group_index"))?,
                    None => 0,
                },
            })
        })
        .collect::<Result<Vec<_>, VanillaError>>()?;

    Ok(CreativeContent {
        groups,
        items,
        shield_runtime_id: runtime_ids.get(SHIELD).copied().map_or(0, i32::from),
    })
}

pub fn voxel_shapes(source: &[u8]) -> Result<VoxelShapes, VanillaError> {
    let root = decode_root(source)?;
    let shapes = list(&root, "shapes")?
        .iter()
        .map(|shape| {
            let cells = shape
                .get("cells")
                .ok_or(VanillaError::MissingField("cells"))?;
            Ok(VoxelShape {
                cells: VoxelCells {
                    size: [
                        unsigned_byte(cells, "x_size")?,
                        unsigned_byte(cells, "y_size")?,
                        unsigned_byte(cells, "z_size")?,
                    ],
                    storage: bytes(cells, "storage")?,
                },
                x: floats(shape, "x_coordinates")?,
                y: floats(shape, "y_coordinates")?,
                z: floats(shape, "z_coordinates")?,
            })
        })
        .collect::<Result<Vec<_>, VanillaError>>()?;
    let names = list(&root, "name_map")?
        .iter()
        .map(|entry| {
            Ok((
                string(entry, "name")?.to_owned(),
                unsigned_short(entry, "id")?,
            ))
        })
        .collect::<Result<Vec<_>, VanillaError>>()?;
    Ok(VoxelShapes {
        shapes,
        names,
        custom_shape_count: unsigned_short(&root, "custom_shape_count")?,
    })
}

struct StackResolver<'a> {
    runtime_ids: &'a BTreeMap<&'a str, i16>,
    defaults: &'a BTreeMap<String, BlockStates>,
}

impl StackResolver<'_> {
    fn stack(&self, entry: &NbtTag) -> Result<ItemStack, VanillaError> {
        let name = string(entry, "name")?;
        if name.is_empty() {
            return Ok(ItemStack::empty());
        }
        let runtime_id = self
            .runtime_ids
            .get(name)
            .copied()
            .ok_or_else(|| VanillaError::UnknownItem(name.to_owned()))?;
        let properties = match entry.get("block_properties") {
            Some(_) => Some(compound(entry, "block_properties")?),
            None => None,
        };
        let block = placed_by(name);
        let states = properties
            .filter(|states| !states.is_empty())
            .or_else(|| self.defaults.get(block));
        let block_runtime_id = match states {
            Some(states) => i32::from_ne_bytes(network_block_hash(block, states)?.to_ne_bytes()),
            None => 0,
        };
        let metadata = match entry.get("meta") {
            Some(NbtTag::Short(meta)) => u32::from(u16::from_ne_bytes(meta.to_ne_bytes())),
            Some(_) => return Err(VanillaError::MissingField("meta")),
            None => 0,
        };
        Ok(ItemStack {
            network_id: i32::from(runtime_id),
            count: 1,
            metadata,
            block_runtime_id,
            nbt: entry.get("nbt").cloned().map(Arc::new),
        })
    }
}

fn placed_by(item: &str) -> &str {
    match item {
        "minecraft:wheat" | "minecraft:beetroot" => "",
        "minecraft:wheat_seeds" => "minecraft:wheat",
        "minecraft:beetroot_seeds" => "minecraft:beetroot",
        "minecraft:pumpkin_seeds" => "minecraft:pumpkin_stem",
        "minecraft:melon_seeds" => "minecraft:melon_stem",
        "minecraft:torchflower_seeds" => "minecraft:torchflower_crop",
        "minecraft:pitcher_pod" => "minecraft:pitcher_crop",
        "minecraft:carrot" => "minecraft:carrots",
        "minecraft:potato" => "minecraft:potatoes",
        "minecraft:sweet_berries" => "minecraft:sweet_berry_bush",
        _ => item,
    }
}

fn decode_root(source: &[u8]) -> Result<NbtTag, VanillaError> {
    let mut reader = Reader::new(source);
    let (_, root) = xo_nbt::decode(&mut reader, NbtEncoding::NetworkLittleEndian)?;
    if reader.remaining() > 0 {
        return Err(VanillaError::OutOfRange("trailing bytes"));
    }
    Ok(root)
}

fn compound<'a>(tag: &'a NbtTag, field: &'static str) -> Result<&'a BlockStates, VanillaError> {
    tag.get(field)
        .and_then(NbtTag::as_compound)
        .ok_or(VanillaError::MissingField(field))
}

fn list<'a>(tag: &'a NbtTag, field: &'static str) -> Result<&'a [NbtTag], VanillaError> {
    tag.get(field)
        .and_then(NbtTag::as_list)
        .ok_or(VanillaError::MissingField(field))
}

fn string<'a>(tag: &'a NbtTag, field: &'static str) -> Result<&'a str, VanillaError> {
    tag.get(field)
        .and_then(NbtTag::as_str)
        .ok_or(VanillaError::MissingField(field))
}

fn int(tag: &NbtTag, field: &'static str) -> Result<i32, VanillaError> {
    match tag.get(field) {
        Some(NbtTag::Int(value)) => Ok(*value),
        _ => Err(VanillaError::MissingField(field)),
    }
}

fn float(tag: &NbtTag, field: &'static str) -> Result<f32, VanillaError> {
    tag.get(field)
        .and_then(NbtTag::as_f32)
        .ok_or(VanillaError::MissingField(field))
}

fn byte(tag: &NbtTag, field: &'static str) -> Result<i8, VanillaError> {
    match tag.get(field) {
        Some(NbtTag::Byte(value)) => Ok(*value),
        _ => Err(VanillaError::MissingField(field)),
    }
}

fn unsigned_byte(tag: &NbtTag, field: &'static str) -> Result<u8, VanillaError> {
    byte(tag, field).map(|value| u8::from_ne_bytes(value.to_ne_bytes()))
}

fn unsigned_short(tag: &NbtTag, field: &'static str) -> Result<u16, VanillaError> {
    match tag.get(field) {
        Some(NbtTag::Short(value)) => Ok(u16::from_ne_bytes(value.to_ne_bytes())),
        _ => Err(VanillaError::MissingField(field)),
    }
}

fn bytes(tag: &NbtTag, field: &'static str) -> Result<Vec<u8>, VanillaError> {
    match tag.get(field) {
        Some(NbtTag::ByteArray(values)) => Ok(values.clone()),
        Some(NbtTag::List(values)) => values
            .iter()
            .map(|value| match value {
                NbtTag::Byte(value) => Ok(u8::from_ne_bytes(value.to_ne_bytes())),
                _ => Err(VanillaError::MissingField(field)),
            })
            .collect(),
        _ => Err(VanillaError::MissingField(field)),
    }
}

fn floats(tag: &NbtTag, field: &'static str) -> Result<Vec<f32>, VanillaError> {
    list(tag, field)?
        .iter()
        .map(|value| match value {
            NbtTag::Float(value) => Ok(*value),
            _ => Err(VanillaError::MissingField(field)),
        })
        .collect()
}
