use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_protocol::{
    BlockPalette, CollisionBox, InventorySlot, ItemInstance, ItemStack, SOUND_BARREL_CLOSE,
    SOUND_BARREL_OPEN, SOUND_CHEST_CLOSE, SOUND_CHEST_OPEN, SOUND_SHULKER_BOX_CLOSE,
    SOUND_SHULKER_BOX_OPEN, SpawnCatalog, StackOutcome, StackRequest, StackResponse,
};
use xo_world::{ITEM_TAG_FIELD, World, column_position};

use crate::bed::{BED, bed_data};
use crate::frame::frame_data;
use crate::furnace::{FURNACE_SLOTS, Furnace, Heat, RESULT_SLOT};
use crate::inventory::{ContainerItems, ContainerSlot, PlayerInventory};
use crate::placement::is_skull;
use crate::session::{BlockEffect, neighbour};
use crate::sign::new_sign_data;
use crate::station::{PlayerBench, Station};
use crate::stored_item::{
    StoredStack, item_named, read_stored, slot_of, stored_items, with_stored,
};

pub const CONTAINER_SLOTS: usize = 27;

const FACE_UP: u8 = 1;
const BOX_FACING: &str = "facing";
const CUSTOM_NAME: &str = "CustomName";
const DISPLAY: &str = "display";
const DISPLAY_NAME: &str = "Name";
const ITEMS: &str = "Items";
const LIT: &str = "lit_";
const NAMESPACE: &str = "minecraft:";
const OPEN: &str = "open_bit";
const SKULL_TURN: f32 = 22.5;
const ID: &str = "id";
const PAIR: [&str; 3] = ["pairx", "pairz", "pairlead"];
const FACING: &str = "minecraft:cardinal_direction";
const TRAPPED_CHEST: &str = "minecraft:trapped_chest";
const NO_SOUND_DATA: i32 = -1;
const NO_AUTHOR: u64 = u64::MAX;
const CLEAR_BLOCKS: [&str; 10] = [
    "minecraft:barrier",
    "minecraft:beacon",
    "minecraft:frosted_ice",
    "minecraft:glowstone",
    "minecraft:ice",
    "minecraft:invisible_bedrock",
    "minecraft:mangrove_roots",
    "minecraft:mob_spawner",
    "minecraft:trial_spawner",
    "minecraft:vault",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ContainerKind {
    Chest,
    Barrel,
    ShulkerBox,
    Furnace,
    BlastFurnace,
    Smoker,
}

impl ContainerKind {
    pub(crate) fn of(palette: &BlockPalette, block: u32) -> Option<Self> {
        Self::named(&palette.state(block)?.name)
    }

    fn named(name: &str) -> Option<Self> {
        let name = name.strip_prefix("minecraft:")?;
        match name.strip_prefix(LIT).unwrap_or(name) {
            "furnace" => Some(Self::Furnace),
            "blast_furnace" => Some(Self::BlastFurnace),
            "smoker" => Some(Self::Smoker),
            "barrel" => Some(Self::Barrel),
            "chest" | "trapped_chest" => Some(Self::Chest),
            name if name.ends_with("copper_chest") => Some(Self::Chest),
            name if name.ends_with("shulker_box") => Some(Self::ShulkerBox),
            _ => None,
        }
    }

    pub(crate) fn at(palette: &BlockPalette, world: &World, position: [i32; 3]) -> Option<Self> {
        Self::of(palette, world.block(position)?)
    }

    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Chest => "Chest",
            Self::Barrel => "Barrel",
            Self::ShulkerBox => "ShulkerBox",
            Self::Furnace => "Furnace",
            Self::BlastFurnace => "BlastFurnace",
            Self::Smoker => "Smoker",
        }
    }

    pub(crate) const fn station(self) -> Option<Station> {
        match self {
            Self::Chest | Self::Barrel | Self::ShulkerBox => None,
            Self::Furnace => Some(Station::Furnace),
            Self::BlastFurnace => Some(Station::BlastFurnace),
            Self::Smoker => Some(Station::Smoker),
        }
    }

    const fn slots(self) -> usize {
        match self.station() {
            Some(_) => FURNACE_SLOTS,
            None => CONTAINER_SLOTS,
        }
    }

    const fn sound(self, is_open: bool) -> Option<&'static str> {
        Some(match (self, is_open) {
            (Self::Chest, true) => SOUND_CHEST_OPEN,
            (Self::Chest, false) => SOUND_CHEST_CLOSE,
            (Self::Barrel, true) => SOUND_BARREL_OPEN,
            (Self::Barrel, false) => SOUND_BARREL_CLOSE,
            (Self::ShulkerBox, true) => SOUND_SHULKER_BOX_OPEN,
            (Self::ShulkerBox, false) => SOUND_SHULKER_BOX_CLOSE,
            (Self::Furnace | Self::BlastFurnace | Self::Smoker, _) => return None,
        })
    }
}

#[derive(Debug)]
struct OpenContainer {
    kind: ContainerKind,
    halves: Vec<[i32; 3]>,
    items: ContainerItems,
    viewers: BTreeSet<u64>,
    unseen: BTreeMap<usize, u64>,
    shown_heat: BTreeMap<u64, Heat>,
}

#[derive(Debug)]
pub struct Containers {
    catalog: SpawnCatalog,
    open: BTreeMap<[i32; 3], OpenContainer>,
    changed: Vec<[i32; 3]>,
    effects: Vec<BlockEffect>,
    stirred: Vec<(Station, [i32; 3])>,
}

impl Containers {
    #[must_use]
    pub fn new(catalog: SpawnCatalog) -> Self {
        Self {
            catalog,
            open: BTreeMap::new(),
            changed: Vec::new(),
            effects: Vec::new(),
            stirred: Vec::new(),
        }
    }

    pub(crate) fn enter(
        &mut self,
        world: &mut World,
        position: [i32; 3],
        viewer: u64,
    ) -> Option<[i32; 3]> {
        let (kind, halves) = self.layout(world, position)?;
        if halves
            .iter()
            .any(|half| self.is_lid_blocked(world, *half, kind))
        {
            return None;
        }
        let key = *halves.first()?;
        if !self.open.contains_key(&key) {
            let mut slots = Vec::new();
            for half in &halves {
                slots.extend(self.read_slots(world, *half, kind)?);
            }
            self.open.insert(
                key,
                OpenContainer {
                    kind,
                    halves,
                    items: ContainerItems::new(slots),
                    viewers: BTreeSet::new(),
                    unseen: BTreeMap::new(),
                    shown_heat: BTreeMap::new(),
                },
            );
        }
        let container = self.open.get_mut(&key)?;
        let is_first = container.viewers.is_empty();
        container.viewers.insert(viewer);
        if is_first {
            let halves = container.halves.clone();
            self.move_lid(world, kind, &halves, true);
        }
        self.stirred.extend(kind.station().zip(Some(key)));
        Some(key)
    }

    pub(crate) fn leave(&mut self, world: &mut World, key: [i32; 3], viewer: u64) {
        let Some(container) = self.open.get_mut(&key) else {
            return;
        };
        container.shown_heat.remove(&viewer);
        if !container.viewers.remove(&viewer) || !container.viewers.is_empty() {
            return;
        }
        if let Some(container) = self.open.remove(&key) {
            self.move_lid(world, container.kind, &container.halves, false);
        }
    }

    fn key_of(&self, position: [i32; 3]) -> Option<[i32; 3]> {
        let mut open = self.open.iter();
        let (key, _) = open.find(|(_, container)| container.halves.contains(&position))?;
        Some(*key)
    }

    pub(crate) fn forget(&mut self, world: &mut World, position: [i32; 3]) {
        let key = self.key_of(position);
        if let Some(container) = key.and_then(|key| self.open.remove(&key)) {
            self.move_lid(world, container.kind, &container.halves, false);
        }
    }

    pub(crate) fn refresh(&mut self, world: &mut World, position: [i32; 3]) {
        let Some(key) = self.key_of(position) else {
            return;
        };
        let layout = self.layout(world, key);
        let is_same = self.open.get(&key).is_some_and(|container| {
            layout.is_some_and(|(kind, halves)| {
                (kind, &halves) == (container.kind, &container.halves)
            })
        });
        if !is_same && let Some(container) = self.open.remove(&key) {
            self.move_lid(world, container.kind, &container.halves, false);
        }
    }

    pub(crate) fn blocks(&self) -> impl Iterator<Item = [i32; 3]> {
        self.open
            .values()
            .flat_map(|container| container.halves.iter().copied())
    }

    pub(crate) fn is_viewing(&self, key: [i32; 3], viewer: u64) -> bool {
        self.open
            .get(&key)
            .is_some_and(|container| container.viewers.contains(&viewer))
    }

    pub(crate) fn instances(&self, key: [i32; 3]) -> Vec<ItemInstance> {
        self.open
            .get(&key)
            .map(|container| container.items.instances())
            .unwrap_or_default()
    }

    pub(crate) fn made(&self, key: [i32; 3]) -> Option<&ItemStack> {
        let container = self.open.get(&key)?;
        container.kind.station()?;
        container.items.stack(RESULT_SLOT)
    }

    pub(crate) fn answer(
        &mut self,
        world: &mut World,
        key: [i32; 3],
        viewer: u64,
        inventory: &mut PlayerInventory,
        request: &StackRequest,
        bench: &mut PlayerBench<'_>,
    ) -> StackResponse {
        let rejected = StackResponse {
            request_id: request.id,
            outcome: StackOutcome::Rejected,
        };
        let Some(container) = self
            .open
            .get_mut(&key)
            .filter(|container| container.viewers.contains(&viewer))
        else {
            let response = inventory.handle_at(request, bench);
            return if bench.allows_drops(world, inventory.dropped()) {
                response
            } else {
                rejected
            };
        };
        let mut next_inventory = inventory.clone();
        let mut next_items = container.items.clone();
        let (response, touched) =
            next_inventory.handle_beside(request, &mut next_items, viewer, bench);
        let mut stored: BTreeMap<[i32; 3], NbtTag> = BTreeMap::new();
        for slot in &touched {
            let Some(half) = container.halves.get(slot / CONTAINER_SLOTS).copied() else {
                return rejected;
            };
            let current = match stored.remove(&half) {
                Some(data) => Some(data),
                None => world.block_data(half).map(|data| (**data).clone()),
            };
            let stack = next_items.stack(*slot);
            if container.kind == ContainerKind::ShulkerBox
                && stack.is_some_and(|stack| is_box(stack, &self.catalog))
            {
                return rejected;
            }
            let Some(Ok(data)) = current
                .map(|data| with_stored(&data, slot % CONTAINER_SLOTS, stack, &self.catalog))
            else {
                return rejected;
            };
            stored.insert(half, data);
        }
        if !bench.allows_drops(world, next_inventory.dropped()) {
            return rejected;
        }
        for (half, data) in stored {
            if world.set_block_data(half, data).is_err() {
                return rejected;
            }
        }
        *inventory = next_inventory;
        container.items = next_items;
        if !touched.is_empty() {
            self.stirred.extend(container.kind.station().zip(Some(key)));
        }
        container
            .unseen
            .extend(touched.into_iter().map(|slot| (slot, viewer)));
        response
    }

    pub(crate) fn items(
        &self,
        world: &World,
        position: [i32; 3],
    ) -> Option<Vec<Option<ItemStack>>> {
        let (kind, halves) = self.layout(world, position)?;
        let mut items = vec![None; halves.len() * kind.slots()];
        for (half, slots) in halves.iter().zip(items.chunks_mut(kind.slots())) {
            let data = world.block_data(*half);
            for stored in data.into_iter().flat_map(|data| stored_items(data)) {
                if let Some(slot) = slot_of(stored).and_then(|slot| slots.get_mut(slot))
                    && let StoredStack::Known(stack) = read_stored(stored, &self.catalog)
                {
                    *slot = Some(stack);
                }
            }
        }
        Some(items)
    }

    pub(crate) fn put(
        &mut self,
        world: &mut World,
        position: [i32; 3],
        slot: usize,
        item: Option<ItemStack>,
    ) -> bool {
        let Some((kind, halves)) = self.layout(world, position) else {
            return false;
        };
        let half = halves.get(slot / CONTAINER_SLOTS).copied();
        let Some(half) = half.filter(|_| slot % CONTAINER_SLOTS < kind.slots()) else {
            return false;
        };
        let item = item.filter(|item| item.network_id != 0 && item.count > 0);
        let item = item.map(|item| ItemStack {
            count: item
                .count
                .min(self.catalog.stack_sizes.max(item.network_id).into()),
            ..item
        });
        let is_nested = |item: &ItemStack| is_box(item, &self.catalog);
        if kind == ContainerKind::ShulkerBox && item.as_ref().is_some_and(is_nested) {
            return false;
        }
        let slot_in_half = slot % CONTAINER_SLOTS;
        let data = world.block_data(half).map(|data| (**data).clone());
        let is_new = data.is_none();
        let data = data.unwrap_or_else(|| empty_data(kind.id()));
        let is_unknown = stored_items(&data).iter().any(|stored| {
            slot_of(stored) == Some(slot_in_half)
                && matches!(read_stored(stored, &self.catalog), StoredStack::Unknown)
        });
        if is_unknown {
            return false;
        }
        let is_written = with_stored(&data, slot_in_half, item.as_ref(), &self.catalog)
            .is_ok_and(|data| world.set_block_data(half, data).is_ok());
        if is_new && is_written {
            self.changed.push(half);
        }
        if is_written {
            self.stirred.extend(kind.station().zip(Some(half)));
        }
        let key = self.key_of(half).filter(|_| is_written);
        if let Some(container) = key.and_then(|key| self.open.get_mut(&key)) {
            container.items.put(slot, item);
            container.unseen.insert(slot, NO_AUTHOR);
        }
        is_written
    }

    pub(crate) fn take_updates(&mut self) -> Vec<(u64, [i32; 3], InventorySlot)> {
        let mut updates = Vec::new();
        for (key, container) in &mut self.open {
            for (slot, author) in std::mem::take(&mut container.unseen) {
                let Some((item, number)) =
                    container.items.instance(slot).zip(u32::try_from(slot).ok())
                else {
                    continue;
                };
                for viewer in container.viewers.iter().filter(|viewer| **viewer != author) {
                    updates.push((
                        *viewer,
                        *key,
                        InventorySlot {
                            window: 0,
                            slot: number,
                            item: item.clone(),
                            shield_runtime_id: self.catalog.creative.shield_runtime_id,
                        },
                    ));
                }
            }
        }
        updates
    }

    pub(crate) fn furnace(&self, world: &World, position: [i32; 3]) -> Option<Furnace> {
        let station = ContainerKind::at(&self.catalog.blocks, world, position)?.station()?;
        let mut slots = [const { None }; FURNACE_SLOTS];
        let data = world.block_data(position);
        for stored in data.into_iter().flat_map(|data| stored_items(data)) {
            let slot = slots.get_mut(slot_of(stored)?)?;
            match read_stored(stored, &self.catalog) {
                StoredStack::Known(stack) if slot.is_none() => *slot = Some(stack),
                StoredStack::Empty => {}
                _ => return None,
            }
        }
        let heat = data.map(|data| Heat::read(data)).unwrap_or_default();
        let [ingredient, fuel, result] = slots;
        Some(Furnace {
            station,
            ingredient,
            fuel,
            result,
            burn_left: heat.burn_left,
            burn_total: heat.burn_total,
            cooked: heat.cooked,
            is_cooking: false,
        })
    }

    pub(crate) fn set_furnace(
        &mut self,
        world: &mut World,
        position: [i32; 3],
        furnace: &Furnace,
    ) -> bool {
        let Some(before) = self.furnace(world, position) else {
            return false;
        };
        let slots = [&furnace.ingredient, &furnace.fuel, &furnace.result];
        let is_possible = slots.iter().copied().flatten().all(|stack| {
            let max = u16::from(self.catalog.stack_sizes.max(stack.network_id));
            (1..=max).contains(&stack.count)
        });
        if before.station != furnace.station || !is_possible {
            return false;
        }
        let Some(kind) = ContainerKind::at(&self.catalog.blocks, world, position) else {
            return false;
        };
        let data = world.block_data(position).map(|data| (**data).clone());
        let is_new = data.is_none();
        let mut data = data.unwrap_or_else(|| empty_data(kind.id()));
        for (slot, stack) in slots.iter().enumerate() {
            match with_stored(&data, slot, stack.as_ref(), &self.catalog) {
                Ok(next) => data = next,
                Err(_) => return false,
            }
        }
        let heat = Heat {
            burn_left: furnace.burn_left,
            burn_total: furnace.burn_total,
            cooked: furnace.cooked,
        };
        let Some(data) = heat.write(data) else {
            return false;
        };
        let is_changed = match world.block_data(position) {
            Some(stored) => **stored != data,
            None => heat != Heat::default() || slots.iter().any(|stack| stack.is_some()),
        };
        if is_changed && world.set_block_data(position, data).is_err() {
            return false;
        }
        let is_shown = is_changed && is_new;
        if self.show_fire(world, position, furnace.burn_left > 0) || is_shown {
            self.changed.push(position);
        }
        if let Some(container) = self.open.get_mut(&position) {
            for (slot, stack) in slots.iter().enumerate() {
                if container.items.stack(slot) != stack.as_ref() {
                    container.items.put(slot, (*stack).clone());
                    container.unseen.insert(slot, NO_AUTHOR);
                }
            }
        }
        true
    }

    fn show_fire(&self, world: &mut World, position: [i32; 3], is_lit: bool) -> bool {
        let palette = &self.catalog.blocks;
        let state = world.block(position).and_then(|block| palette.state(block));
        let Some((state, name)) =
            state.and_then(|state| Some((state, state.name.strip_prefix(NAMESPACE)?)))
        else {
            return false;
        };
        let unlit = name.strip_prefix(LIT).unwrap_or(name);
        let name = match is_lit {
            true => format!("{NAMESPACE}{LIT}{unlit}"),
            false => format!("{NAMESPACE}{unlit}"),
        };
        let block = palette.hash(&name, &state.states);
        name != state.name && block.is_some_and(|block| world.set_state(position, block).is_ok())
    }

    pub(crate) fn take_stirred(&mut self) -> Vec<(Station, [i32; 3])> {
        std::mem::take(&mut self.stirred)
    }

    pub(crate) fn show_heat(
        &mut self,
        heat_at: impl Fn([i32; 3]) -> Heat,
    ) -> Vec<(u64, [i32; 3], Heat, Option<Heat>)> {
        let mut shown = Vec::new();
        for (key, container) in &mut self.open {
            if container.kind.station().is_none() {
                continue;
            }
            let heat = heat_at(*key);
            for viewer in &container.viewers {
                let last = container.shown_heat.insert(*viewer, heat);
                if last != Some(heat) {
                    shown.push((*viewer, *key, heat, last));
                }
            }
        }
        shown
    }

    pub(crate) fn take_changed(&mut self) -> Vec<[i32; 3]> {
        std::mem::take(&mut self.changed)
    }

    pub(crate) fn take_effects(&mut self) -> Vec<BlockEffect> {
        std::mem::take(&mut self.effects)
    }

    fn layout(&self, world: &World, position: [i32; 3]) -> Option<(ContainerKind, Vec<[i32; 3]>)> {
        let palette = &self.catalog.blocks;
        let kind = ContainerKind::at(palette, world, position)?;
        let claimed = claimed_partner(world, position);
        if claimed.is_some_and(|partner| !world.is_loaded(column_position(partner))) {
            return None;
        }
        let halves = match partner(palette, world, position) {
            Some(partner) if is_lead(world, position, partner) => vec![position, partner],
            Some(partner) => vec![partner, position],
            None => vec![position],
        };
        Some((kind, halves))
    }

    fn is_lid_blocked(&self, world: &World, position: [i32; 3], kind: ContainerKind) -> bool {
        let face = match kind {
            ContainerKind::Chest => FACE_UP,
            ContainerKind::Barrel
            | ContainerKind::Furnace
            | ContainerKind::BlastFurnace
            | ContainerKind::Smoker => return false,
            ContainerKind::ShulkerBox => {
                let data = world.block_data(position);
                let face = data.and_then(|data| data.get(BOX_FACING)?.as_i8());
                face.map_or(FACE_UP, i8::cast_unsigned)
            }
        };
        let Some(above) = neighbour(position, face).and_then(|above| world.block(above)) else {
            return false;
        };
        let is_clear = self.catalog.blocks.state(above).is_none_or(|state| {
            let name = state.name.as_str();
            CLEAR_BLOCKS.contains(&name)
                || ["glass", "leaves", "copper_grate"]
                    .iter()
                    .any(|part| name.contains(part))
        });
        !is_clear && self.catalog.collision.boxes(above) == [CollisionBox::CUBE]
    }

    fn read_slots(
        &mut self,
        world: &mut World,
        position: [i32; 3],
        kind: ContainerKind,
    ) -> Option<Vec<ContainerSlot>> {
        if world.block_data(position).is_none() {
            world.set_block_data(position, empty_data(kind.id())).ok()?;
            self.changed.push(position);
        }
        let data = world.block_data(position)?;
        if data.get(ID).and_then(NbtTag::as_str) != Some(kind.id()) {
            return None;
        }
        let mut slots = vec![None; kind.slots()];
        for stored in stored_items(data) {
            let Some(slot) = slot_of(stored).and_then(|slot| slots.get_mut(slot)) else {
                continue;
            };
            *slot = Some(match (&slot, read_stored(stored, &self.catalog)) {
                (None, StoredStack::Empty) => ContainerSlot::Empty,
                (None, StoredStack::Known(stack)) => ContainerSlot::Holding(stack),
                _ => ContainerSlot::Reserved,
            });
        }
        let slots = slots.into_iter();
        Some(
            slots
                .map(|slot| slot.unwrap_or(ContainerSlot::Empty))
                .collect(),
        )
    }

    fn move_lid(
        &mut self,
        world: &mut World,
        kind: ContainerKind,
        halves: &[[i32; 3]],
        is_open: bool,
    ) {
        let Some(sound) = kind.sound(is_open) else {
            return;
        };
        let palette = &self.catalog.blocks;
        let mut moved = Vec::new();
        for position in halves {
            let Some(block) = world
                .block(*position)
                .filter(|block| ContainerKind::of(palette, *block) == Some(kind))
            else {
                continue;
            };
            moved.push(*position);
            if kind != ContainerKind::Barrel {
                self.effects.push(BlockEffect::Lid {
                    position: *position,
                    is_open,
                });
            } else if let Some(block) = palette.state(block).and_then(|state| {
                let mut states = state.states.clone();
                states.insert(OPEN.to_owned(), NbtTag::Byte(i8::from(is_open)));
                palette.hash(&state.name, &states)
            }) && world.set_state(*position, block).is_ok()
            {
                self.changed.push(*position);
            }
        }
        if let Some(position) = moved.first() {
            self.effects.push(BlockEffect::Used {
                position: *position,
                sound,
                data: NO_SOUND_DATA,
            });
        }
    }
}

fn claimed_partner(world: &World, position: [i32; 3]) -> Option<[i32; 3]> {
    let data = world.block_data(position)?;
    let [x, y, z] = position;
    let [pair_x, pair_z] = [PAIR[0], PAIR[1]].map(|axis| data.get(axis).and_then(NbtTag::as_i32));
    let (pair_x, pair_z) = (pair_x?, pair_z?);
    let distance = u64::from(pair_x.abs_diff(x)) + u64::from(pair_z.abs_diff(z));
    (distance == 1).then_some([pair_x, y, pair_z])
}

pub(crate) fn partner(
    palette: &BlockPalette,
    world: &World,
    position: [i32; 3],
) -> Option<[i32; 3]> {
    let partner = claimed_partner(world, position)?;
    let is_mutual = claimed_partner(world, partner) == Some(position)
        && ContainerKind::at(palette, world, position) == Some(ContainerKind::Chest)
        && facing(palette, world, position)?.0 == facing(palette, world, partner)?.0;
    is_mutual.then_some(partner)
}

fn is_lead(world: &World, position: [i32; 3], partner: [i32; 3]) -> bool {
    let leads = [position, partner].map(|half| {
        let data = world.block_data(half);
        data.and_then(|data| data.get(PAIR[2])?.as_i8())
            .unwrap_or(0)
            != 0
    });
    match leads {
        [true, false] => true,
        [false, true] => false,
        _ => position < partner,
    }
}

fn facing<'a>(
    palette: &'a BlockPalette,
    world: &World,
    position: [i32; 3],
) -> Option<(&'a str, &'a str)> {
    let state = palette.state(world.block(position)?)?;
    Some((&state.name, state.states.get(FACING)?.as_str()?))
}

pub(crate) fn join_chest(
    palette: &BlockPalette,
    world: &mut World,
    position: [i32; 3],
) -> Option<[i32; 3]> {
    if ContainerKind::at(palette, world, position)? != ContainerKind::Chest {
        return None;
    }
    let (name, direction) = facing(palette, world, position)?;
    let sides = match direction {
        "north" => [5, 4],
        "south" => [4, 5],
        "east" => [3, 2],
        _ => [2, 3],
    };
    let partner = sides.into_iter().find_map(|side| {
        let beside = neighbour(position, side)?;
        let is_free = facing(palette, world, beside)? == (name, direction)
            && claimed_partner(world, beside).is_none();
        is_free.then_some(beside)
    })?;
    let partner_leads = name != TRAPPED_CHEST || partner < position;
    let halves = [
        (position, partner, !partner_leads),
        (partner, position, partner_leads),
    ];
    let joined = halves.map(|(half, other, leads)| {
        let NbtTag::Compound(mut fields) = chest_data(world, half)? else {
            return None;
        };
        let values = [
            NbtTag::Int(other[0]),
            NbtTag::Int(other[2]),
            NbtTag::Byte(i8::from(leads)),
        ];
        fields.extend(PAIR.map(str::to_owned).into_iter().zip(values));
        Some((half, NbtTag::Compound(fields)))
    });
    let [Some(placed), Some(existing)] = joined else {
        return None;
    };
    for (half, data) in [placed, existing] {
        world.set_block_data(half, data).ok()?;
    }
    Some(partner)
}

fn chest_data(world: &World, position: [i32; 3]) -> Option<NbtTag> {
    let chest = ContainerKind::Chest.id();
    match world.block_data(position) {
        Some(data) if data.get(ID).and_then(NbtTag::as_str) == Some(chest) => {
            Some((**data).clone())
        }
        Some(_) => None,
        None => Some(empty_data(chest)),
    }
}

pub(crate) fn separate_chest(world: &mut World, position: [i32; 3]) -> bool {
    let Some(NbtTag::Compound(mut fields)) = chest_data(world, position) else {
        return false;
    };
    fields.retain(|name, _| !PAIR.contains(&name.as_str()));
    world
        .set_block_data(position, NbtTag::Compound(fields))
        .is_ok()
}

pub(crate) fn new_block_data(name: &str) -> Option<NbtTag> {
    let kind = ContainerKind::named(name).filter(|kind| kind.station().is_none());
    let kind = kind.map(ContainerKind::id);
    kind.or((name == "minecraft:ender_chest").then_some("EnderChest"))
        .or((name == "minecraft:enchanting_table").then_some("EnchantTable"))
        .map(empty_data)
        .or_else(|| new_sign_data(name))
        .or_else(|| frame_data(name))
        .or_else(|| (name == BED).then(|| bed_data(0)))
        .or_else(|| is_skull(name).then(|| skull_data(0.0)))
}

pub(crate) fn name_container(
    palette: &BlockPalette,
    world: &mut World,
    position: [i32; 3],
    title: &str,
) {
    let data = match world.block_data(position) {
        Some(data) => Some((**data).clone()),
        None => world
            .block(position)
            .and_then(|block| ContainerKind::of(palette, block))
            .map(|kind| empty_data(kind.id())),
    };
    if let Some(NbtTag::Compound(mut fields)) = data
        && fields.contains_key(ITEMS)
    {
        fields.insert(CUSTOM_NAME.to_owned(), NbtTag::String(title.to_owned()));
        let _ = world.set_block_data(position, NbtTag::Compound(fields));
    }
}

pub(crate) fn skull_data(yaw: f32) -> NbtTag {
    let turn = (yaw / SKULL_TURN).round() * SKULL_TURN;
    NbtTag::Compound(
        [
            (ID, NbtTag::String("Skull".to_owned())),
            ("SkullType", NbtTag::Byte(-1)),
            ("Rotation", NbtTag::Float(turn.rem_euclid(360.0))),
        ]
        .map(|(name, value)| (name.to_owned(), value))
        .into(),
    )
}

fn is_box(stack: &ItemStack, catalog: &SpawnCatalog) -> bool {
    let mut items = catalog.items.iter();
    items.any(|item| {
        i32::from(item.runtime_id) == stack.network_id
            && ContainerKind::named(&item.name) == Some(ContainerKind::ShulkerBox)
    })
}

pub(crate) fn holds_items(data: &NbtTag) -> bool {
    let items = data.get(ITEMS);
    items.is_some_and(|items| !matches!(items, NbtTag::List(items) if items.is_empty()))
}

pub(crate) fn is_marked(data: &NbtTag) -> bool {
    let marks = [CUSTOM_NAME, ITEM_TAG_FIELD];
    holds_items(data) || marks.iter().any(|field| data.get(field).is_some())
}

pub(crate) fn box_data(stack: &ItemStack, face: u8) -> NbtTag {
    let mut data = empty_data(ContainerKind::ShulkerBox.id());
    if let NbtTag::Compound(fields) = &mut data {
        fields.insert(BOX_FACING.to_owned(), NbtTag::Byte(face.cast_signed()));
        if let Some(NbtTag::Compound(tag)) = stack.nbt.as_deref() {
            let mut tag = tag.clone();
            tag.remove(ITEMS);
            if !tag.is_empty() {
                fields.insert(ITEM_TAG_FIELD.to_owned(), NbtTag::Compound(tag));
            }
        }
        let held = stack.nbt.as_ref();
        let items = held.and_then(|held| held.get(ITEMS));
        let name = held.and_then(|held| held.get(DISPLAY)?.get(DISPLAY_NAME));
        for (field, value) in [(ITEMS, items), (CUSTOM_NAME, name)] {
            fields.extend(value.map(|value| (field.to_owned(), value.clone())));
        }
    }
    data
}

pub(crate) fn filled_box(name: &str, data: &NbtTag, catalog: &SpawnCatalog) -> Option<ItemStack> {
    if ContainerKind::named(name)? != ContainerKind::ShulkerBox || !is_marked(data) {
        return None;
    }
    let mut stack = item_named(name, catalog)?;
    let tag = data.get(ITEM_TAG_FIELD).and_then(NbtTag::as_compound);
    let mut fields = tag.cloned().unwrap_or_default();
    if let Some(items) = data.get(ITEMS).filter(|_| holds_items(data)) {
        fields.insert(ITEMS.to_owned(), items.clone());
    }
    if let Some(name) = data.get(CUSTOM_NAME)
        && !fields.contains_key(DISPLAY)
    {
        let display = [(DISPLAY_NAME.to_owned(), name.clone())];
        fields.insert(DISPLAY.to_owned(), NbtTag::Compound(display.into()));
    }
    stack.count = 1;
    stack.nbt = Some(Arc::new(NbtTag::Compound(fields)));
    Some(stack)
}

fn empty_data(id: &str) -> NbtTag {
    NbtTag::Compound(
        [
            (ID, NbtTag::String(id.to_owned())),
            ("Items", NbtTag::List(Vec::new())),
            ("Findable", NbtTag::Byte(0)),
        ]
        .map(|(name, value)| (name.to_owned(), value))
        .into(),
    )
}
