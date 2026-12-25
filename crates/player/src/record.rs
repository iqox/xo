use std::collections::BTreeMap;
use std::sync::Arc;

use bytes::BytesMut;
use xo_binary::{Reader, Writer};
use xo_config::WorldName;
use xo_nbt::{NbtEncoding, NbtError, NbtTag};
use xo_protocol::{EquipmentSlot, GameMode, ItemStack, SpawnCatalog};
use xo_world::BLOCK_STATE_VERSION;

use crate::effect::{ActiveEffect, Effect};
use crate::experience::{Experience, HIGHEST_LEVEL};
use crate::health::{DEFAULT_MAX_HEALTH, HIGHEST_ABSORPTION, HIGHEST_MAX_HEALTH};
use crate::hunger::{FULL_FOOD, HIGHEST_EXHAUSTION, Hunger};
use crate::inventory::{HOTBAR_SLOTS, InventoryItems};

pub const RECORD_VERSION: i32 = 2;
const FIRST_RECORD_VERSION: i32 = 1;

const VERSION: &str = "FormatVersion";
const POSITION: &str = "Pos";
const ROTATION: &str = "Rotation";
const HELD_SLOT: &str = "SelectedInventorySlot";
const INVENTORY: &str = "Inventory";
const ARMOUR: &str = "Armor";
const OFFHAND: &str = "Offhand";
const CURSOR: &str = "Cursor";
const GRID: &str = "Grid";
const GAME_MODE: &str = "PlayerGameMode";
const WORLD: &str = "World";
const BED: &str = "Bed";
const HOME: &str = "SpawnPoint";
const SET_ASIDE: &str = "SetAside";
const HEALTH: &str = "Health";
const MAX_HEALTH: &str = "MaxHealth";
const ABSORPTION: &str = "Absorption";
const HUNGER: &str = "Hunger";
const FOOD: &str = "Food";
const SATURATION: &str = "Saturation";
const EXHAUSTION: &str = "Exhaustion";
const EXPERIENCE: &str = "Experience";
const LEVEL: &str = "Level";
const PROGRESS: &str = "Progress";
const EFFECTS: &str = "ActiveEffects";
const EFFECT_ID: &str = "Id";
const AMPLIFIER: &str = "Amplifier";
const DURATION: &str = "Duration";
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
    #[error("the block palette has no block {0:#010x}")]
    UnknownBlock(u32),
    #[error("slot {slot} of `{list}` is repeated or does not exist")]
    InvalidSlot { list: &'static str, slot: i8 },
    #[error("a stack of {count} {name} is not possible")]
    InvalidCount { name: String, count: i32 },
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

#[derive(Clone, Debug, PartialEq)]
pub struct Home {
    pub world: WorldName,
    pub position: [f32; 3],
    pub bed: Option<[i32; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerRecord {
    pub world: Option<WorldName>,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub items: InventoryItems,
    pub set_aside: Vec<NbtTag>,
    pub game_mode: Option<GameMode>,
    pub health: Option<f32>,
    pub max_health: Option<f32>,
    pub absorption: Option<f32>,
    pub hunger: Option<Hunger>,
    pub experience: Option<Experience>,
    pub effects: Vec<ActiveEffect>,
    pub home: Option<Home>,
}

impl PlayerRecord {
    pub fn to_disk(&self, catalog: &SpawnCatalog) -> Result<Vec<u8>, RecordError> {
        let items = &self.items;
        let held_slot = i8::try_from(items.held_slot)
            .ok()
            .filter(|_| items.held_slot < HOTBAR_SLOTS)
            .ok_or(RecordError::InvalidField(HELD_SLOT))?;
        let mut root = compound([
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
            (SET_ASIDE, NbtTag::List(self.set_aside.clone())),
        ]);
        if let NbtTag::Compound(fields) = &mut root {
            let mode = self.game_mode.map(|mode| NbtTag::Int(mode.to_wire()));
            let effects = self.effects.iter().map(write_effect).collect();
            let effects = (!self.effects.is_empty()).then_some(NbtTag::List(effects));
            let world = self.world.as_ref().filter(|world| !world.is_main());
            let world = world.map(|world| NbtTag::String(world.to_string()));
            let home = self.home.as_ref().map(|home| {
                let bed = home.bed.unwrap_or_default().map(NbtTag::Int).to_vec();
                let mut stored = compound([
                    (WORLD, NbtTag::String(home.world.to_string())),
                    (POSITION, floats(home.position)),
                    (BED, NbtTag::List(bed)),
                ]);
                if home.bed.is_none()
                    && let NbtTag::Compound(fields) = &mut stored
                {
                    fields.remove(BED);
                }
                stored
            });
            let has_grid = items.grid.iter().any(Option::is_some);
            let grid = has_grid.then(|| write_stacks(&items.grid, catalog));
            for (name, value) in [
                (GRID, grid.transpose()?),
                (WORLD, world),
                (HOME, home),
                (GAME_MODE, mode),
                (EFFECTS, effects),
                (HEALTH, self.health.map(NbtTag::Float)),
                (MAX_HEALTH, self.max_health.map(NbtTag::Float)),
                (ABSORPTION, self.absorption.map(NbtTag::Float)),
                (HUNGER, self.hunger.map(write_hunger)),
                (EXPERIENCE, self.experience.map(write_experience)),
            ] {
                fields.extend(value.map(|value| (name.to_owned(), value)));
            }
        }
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
        let (_, root) = xo_nbt::decode_stored(&mut reader, NbtEncoding::LittleEndian)?;
        if reader.remaining() != 0 {
            return Err(RecordError::TrailingBytes(reader.remaining()));
        }
        let version = field(&root, VERSION, NbtTag::as_i32)?;
        if !(FIRST_RECORD_VERSION..=RECORD_VERSION).contains(&version) {
            return Err(RecordError::UnsupportedVersion(version));
        }
        let held_slot = u8::try_from(field(&root, HELD_SLOT, NbtTag::as_i8)?)
            .ok()
            .filter(|slot| *slot < HOTBAR_SLOTS)
            .ok_or(RecordError::InvalidField(HELD_SLOT))?;
        let game_mode = match root.get(GAME_MODE) {
            Some(stored) => Some(
                stored
                    .as_i32()
                    .and_then(GameMode::from_wire)
                    .ok_or(RecordError::InvalidField(GAME_MODE))?,
            ),
            None => None,
        };
        let world = match root.get(WORLD) {
            Some(stored) => Some(
                stored
                    .as_str()
                    .and_then(|name| WorldName::parse(name).ok())
                    .ok_or(RecordError::InvalidField(WORLD))?,
            ),
            None => None,
        };
        let max_health = read_health(&root, MAX_HEALTH, HIGHEST_MAX_HEALTH)?;
        let absorption = read_health(&root, ABSORPTION, HIGHEST_ABSORPTION)?;
        let most = max_health.unwrap_or(DEFAULT_MAX_HEALTH);
        let health = read_health(&root, HEALTH, most)?;
        let mut unusable = match root.get(SET_ASIDE) {
            Some(stored) => stored
                .as_list()
                .ok_or(RecordError::InvalidField(SET_ASIDE))?
                .to_vec(),
            None => Vec::new(),
        };
        let mut slots = read_stacks(&root, INVENTORY, catalog, &mut unusable, |_, _| true)?;
        let armour = read_stacks(&root, ARMOUR, catalog, &mut unusable, |index, stack| {
            let slot = catalog.equipment.slot(stack.network_id);
            stack.count == 1 && slot.and_then(EquipmentSlot::armour_index) == Some(index)
        })?;
        let [offhand] = read_stacks(&root, OFFHAND, catalog, &mut unusable, |_, stack| {
            catalog.equipment.slot(stack.network_id) == Some(EquipmentSlot::Offhand)
        })?;
        let [cursor] = read_stacks(&root, CURSOR, catalog, &mut unusable, |_, _| true)?;
        let grid = match root.get(GRID) {
            Some(_) => read_stacks(&root, GRID, catalog, &mut unusable, |_, _| true)?,
            None => std::array::from_fn(|_| None),
        };
        let set_aside = return_to_free_slots(unusable, &mut slots, catalog)?;
        Ok(Self {
            world,
            position: read_floats(&root, POSITION)?,
            rotation: read_floats(&root, ROTATION)?,
            items: InventoryItems {
                slots,
                armour,
                offhand,
                cursor,
                grid,
                held_slot,
            },
            set_aside,
            game_mode,
            health,
            max_health,
            absorption,
            hunger: root.get(HUNGER).map(read_hunger).transpose()?,
            experience: root.get(EXPERIENCE).map(read_experience).transpose()?,
            effects: read_effects(&root)?,
            home: root.get(HOME).map(read_home).transpose()?,
        })
    }
}

fn read_home(home: &NbtTag) -> Result<Home, RecordError> {
    let world = home.get(WORLD).and_then(NbtTag::as_str);
    let world = world.and_then(|name| WorldName::parse(name).ok());
    Ok(Home {
        world: world.ok_or(RecordError::InvalidField(HOME))?,
        position: read_floats(home, POSITION)?,
        bed: home.get(BED).map(read_bed).transpose()?,
    })
}

fn read_bed(stored: &NbtTag) -> Result<[i32; 3], RecordError> {
    let axes = stored.as_list().and_then(|axes| {
        let axes: Option<Vec<i32>> = axes.iter().take(4).map(NbtTag::as_i32).collect();
        axes?.try_into().ok()
    });
    axes.ok_or(RecordError::InvalidField(BED))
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

fn read_health(root: &NbtTag, name: &'static str, most: f32) -> Result<Option<f32>, RecordError> {
    match root.get(name) {
        None => Ok(None),
        Some(NbtTag::Float(value)) if *value > 0.0 && *value <= most => Ok(Some(*value)),
        Some(_) => Err(RecordError::InvalidField(name)),
    }
}

fn write_hunger(hunger: Hunger) -> NbtTag {
    let hunger = hunger.bounded();
    compound([
        (FOOD, NbtTag::Int(hunger.food.into())),
        (SATURATION, NbtTag::Float(hunger.saturation)),
        (EXHAUSTION, NbtTag::Float(hunger.exhaustion)),
    ])
}

fn read_hunger(stored: &NbtTag) -> Result<Hunger, RecordError> {
    let food = field(stored, FOOD, NbtTag::as_i32)?;
    let food = u8::try_from(food).ok().filter(|food| *food <= FULL_FOOD);
    let food = food.ok_or(RecordError::InvalidField(FOOD))?;
    Ok(Hunger {
        food,
        saturation: read_amount(stored, SATURATION, food.into())?,
        exhaustion: read_amount(stored, EXHAUSTION, HIGHEST_EXHAUSTION)?,
    })
}

fn write_experience(experience: Experience) -> NbtTag {
    let experience = experience.bounded();
    compound([
        (LEVEL, NbtTag::Int(experience.level.into())),
        (PROGRESS, NbtTag::Float(experience.progress)),
    ])
}

fn read_experience(stored: &NbtTag) -> Result<Experience, RecordError> {
    let level = field(stored, LEVEL, NbtTag::as_i32)?;
    let level = u16::try_from(level).ok();
    let level = level.filter(|level| *level <= HIGHEST_LEVEL);
    Ok(Experience {
        level: level.ok_or(RecordError::InvalidField(LEVEL))?,
        progress: read_amount(stored, PROGRESS, 1.0)?,
    })
}

fn read_amount(stored: &NbtTag, name: &'static str, most: f32) -> Result<f32, RecordError> {
    match stored.get(name) {
        Some(NbtTag::Float(value)) if (0.0..=most).contains(value) => Ok(*value),
        _ => Err(RecordError::InvalidField(name)),
    }
}

#[allow(clippy::cast_possible_wrap)]
fn write_effect(active: &ActiveEffect) -> NbtTag {
    compound([
        (EFFECT_ID, NbtTag::Int(active.effect as i32)),
        (
            AMPLIFIER,
            NbtTag::Byte(active.level.saturating_sub(1) as i8),
        ),
        (DURATION, NbtTag::Int(active.ticks.cast_signed())),
    ])
}

fn read_effects(root: &NbtTag) -> Result<Vec<ActiveEffect>, RecordError> {
    let Some(stored) = root.get(EFFECTS) else {
        return Ok(Vec::new());
    };
    let stored = stored
        .as_list()
        .filter(|stored| stored.len() <= Effect::ALL.len());
    let read = |entry: &NbtTag| match (
        entry.get(EFFECT_ID)?,
        entry.get(AMPLIFIER)?,
        entry.get(DURATION)?,
    ) {
        (NbtTag::Int(id), NbtTag::Byte(amplifier), NbtTag::Int(ticks)) => Some(ActiveEffect {
            effect: Effect::from_wire(*id)?,
            level: amplifier.cast_unsigned().checked_add(1)?,
            ticks: u32::try_from(*ticks).ok().filter(|ticks| *ticks > 0)?,
        }),
        _ => None,
    };
    stored
        .and_then(|stored| stored.iter().map(read).collect())
        .ok_or(RecordError::InvalidField(EFFECTS))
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
    unusable: &mut Vec<NbtTag>,
    fits: impl Fn(usize, &ItemStack) -> bool,
) -> Result<[Option<ItemStack>; N], RecordError> {
    let mut seen = [false; N];
    let mut stacks = std::array::from_fn(|_| None);
    for stored in field(root, list, NbtTag::as_list)? {
        let slot = field(stored, SLOT, NbtTag::as_i8)?;
        let index = usize::try_from(slot)
            .ok()
            .filter(|index| seen.get(*index) == Some(&false))
            .ok_or(RecordError::InvalidSlot { list, slot })?;
        seen[index] = true;
        match read_stack(stored, catalog)? {
            Some(stack) if fits(index, &stack) => stacks[index] = Some(stack),
            _ => unusable.push(stored.clone()),
        }
    }
    Ok(stacks)
}

fn return_to_free_slots(
    unusable: Vec<NbtTag>,
    slots: &mut [Option<ItemStack>],
    catalog: &SpawnCatalog,
) -> Result<Vec<NbtTag>, RecordError> {
    let mut set_aside = Vec::new();
    for stored in unusable {
        let stack = read_stack(&stored, catalog)?;
        let free = slots.iter_mut().find(|slot| slot.is_none());
        match (stack, free) {
            (Some(stack), Some(slot)) => *slot = Some(stack),
            _ => set_aside.push(stored),
        }
    }
    Ok(set_aside)
}

fn read_stack(stored: &NbtTag, catalog: &SpawnCatalog) -> Result<Option<ItemStack>, RecordError> {
    let name = field(stored, NAME, NbtTag::as_str)?;
    let damage = field(stored, DAMAGE, NbtTag::as_i32)?;
    let count = field(stored, COUNT, NbtTag::as_i32)?;
    let count = u8::try_from(count)
        .ok()
        .filter(|count| *count > 0)
        .ok_or_else(|| RecordError::InvalidCount {
            name: name.to_owned(),
            count,
        })?;
    let block = stored.get(BLOCK).map(stored_block).transpose()?;
    let Some((network_id, damage)) = current_item(name, damage, catalog) else {
        return Ok(None);
    };
    if count > catalog.stack_sizes.max(network_id) {
        return Ok(None);
    }
    let metadata = damage.cast_unsigned();
    let block_runtime_id = match block {
        Some((name, states)) => {
            let block = catalog.blocks.hash(name, states).map(u32::cast_signed);
            match block.or_else(|| created_block(network_id, metadata, catalog)) {
                Some(block) => block,
                None => return Ok(None),
            }
        }
        None => 0,
    };
    Ok(Some(ItemStack {
        network_id,
        count: u16::from(count),
        metadata,
        block_runtime_id,
        nbt: stored.get(TAG).cloned().map(Arc::new),
    }))
}

pub(crate) fn current_item(name: &str, damage: i32, catalog: &SpawnCatalog) -> Option<(i32, i32)> {
    let (name, damage) = catalog.item_upgrades.upgrade(name, damage);
    let entry = catalog.items.iter().find(|entry| entry.name == name)?;
    Some((i32::from(entry.runtime_id), damage))
}

pub(crate) fn created_block(network_id: i32, metadata: u32, catalog: &SpawnCatalog) -> Option<i32> {
    let mut created = catalog.creative.items.iter().map(|entry| &entry.item);
    created
        .find(|item| item.network_id == network_id && item.metadata == metadata)
        .map(|item| item.block_runtime_id)
}

type StoredBlock<'a> = (&'a str, &'a BTreeMap<String, NbtTag>);

pub(crate) fn stored_block(block: &NbtTag) -> Result<StoredBlock<'_>, RecordError> {
    let name = block.get("name").and_then(NbtTag::as_str);
    let states = block.get("states").and_then(NbtTag::as_compound);
    name.zip(states).ok_or(RecordError::InvalidField(BLOCK))
}
