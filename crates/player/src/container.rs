use std::collections::{BTreeMap, BTreeSet};

use xo_nbt::NbtTag;
use xo_protocol::{
    BlockPalette, CollisionBox, InventorySlot, ItemInstance, SOUND_BARREL_CLOSE, SOUND_BARREL_OPEN,
    SOUND_CHEST_CLOSE, SOUND_CHEST_OPEN, SpawnCatalog, StackOutcome, StackRequest, StackResponse,
};
use xo_world::World;

use crate::inventory::{ContainerItems, ContainerSlot, PlayerInventory};
use crate::session::{BlockEffect, neighbour};
use crate::stored_item::{StoredStack, read_stored, slot_of, stored_items, with_stored};

pub const CONTAINER_SLOTS: usize = 27;

const FACE_UP: u8 = 1;
const OPEN: &str = "open_bit";
const ID: &str = "id";
const NO_SOUND_DATA: i32 = -1;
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
}

impl ContainerKind {
    pub(crate) fn of(palette: &BlockPalette, block: u32) -> Option<Self> {
        Self::named(&palette.state(block)?.name)
    }

    fn named(name: &str) -> Option<Self> {
        match name.strip_prefix("minecraft:")? {
            "barrel" => Some(Self::Barrel),
            "chest" | "trapped_chest" => Some(Self::Chest),
            name if name.ends_with("copper_chest") => Some(Self::Chest),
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
        }
    }

    const fn sound(self, is_open: bool) -> &'static str {
        match (self, is_open) {
            (Self::Chest, true) => SOUND_CHEST_OPEN,
            (Self::Chest, false) => SOUND_CHEST_CLOSE,
            (Self::Barrel, true) => SOUND_BARREL_OPEN,
            (Self::Barrel, false) => SOUND_BARREL_CLOSE,
        }
    }
}

#[derive(Debug)]
struct OpenContainer {
    kind: ContainerKind,
    halves: Vec<[i32; 3]>,
    items: ContainerItems,
    viewers: BTreeSet<u64>,
    unseen: BTreeMap<usize, u64>,
}

#[derive(Debug)]
pub struct Containers {
    catalog: SpawnCatalog,
    open: BTreeMap<[i32; 3], OpenContainer>,
    changed: Vec<[i32; 3]>,
    effects: Vec<BlockEffect>,
}

impl Containers {
    #[must_use]
    pub fn new(catalog: SpawnCatalog) -> Self {
        Self {
            catalog,
            open: BTreeMap::new(),
            changed: Vec::new(),
            effects: Vec::new(),
        }
    }

    pub(crate) fn enter(
        &mut self,
        world: &mut World,
        position: [i32; 3],
        viewer: u64,
    ) -> Option<[i32; 3]> {
        let (kind, halves) = self.layout(world, position)?;
        if kind == ContainerKind::Chest
            && halves.iter().any(|half| self.is_lid_blocked(world, *half))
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
        Some(key)
    }

    pub(crate) fn leave(&mut self, world: &mut World, key: [i32; 3], viewer: u64) {
        let Some(container) = self.open.get_mut(&key) else {
            return;
        };
        if !container.viewers.remove(&viewer) || !container.viewers.is_empty() {
            return;
        }
        if let Some(container) = self.open.remove(&key) {
            self.move_lid(world, container.kind, &container.halves, false);
        }
    }

    pub(crate) fn refresh(&mut self, world: &mut World, position: [i32; 3]) {
        let Some(key) = self
            .open
            .iter()
            .find(|(_, container)| container.halves.contains(&position))
            .map(|(key, _)| *key)
        else {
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

    pub(crate) fn answer(
        &mut self,
        world: &mut World,
        key: [i32; 3],
        viewer: u64,
        inventory: &mut PlayerInventory,
        request: &StackRequest,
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
            return inventory.handle(request);
        };
        let mut next_inventory = inventory.clone();
        let mut next_items = container.items.clone();
        let (response, touched) = next_inventory.handle_beside(request, &mut next_items, viewer);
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
            let Some(Ok(data)) = current
                .map(|data| with_stored(&data, slot % CONTAINER_SLOTS, stack, &self.catalog))
            else {
                return rejected;
            };
            stored.insert(half, data);
        }
        for (half, data) in stored {
            if world.set_block_data(half, data).is_err() {
                return rejected;
            }
        }
        *inventory = next_inventory;
        container.items = next_items;
        container
            .unseen
            .extend(touched.into_iter().map(|slot| (slot, viewer)));
        response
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

    pub(crate) fn take_changed(&mut self) -> Vec<[i32; 3]> {
        std::mem::take(&mut self.changed)
    }

    pub(crate) fn take_effects(&mut self) -> Vec<BlockEffect> {
        std::mem::take(&mut self.effects)
    }

    fn layout(&self, world: &World, position: [i32; 3]) -> Option<(ContainerKind, Vec<[i32; 3]>)> {
        let kind = ContainerKind::at(&self.catalog.blocks, world, position)?;
        Some((kind, vec![position]))
    }

    fn is_lid_blocked(&self, world: &World, position: [i32; 3]) -> bool {
        let Some(above) = neighbour(position, FACE_UP).and_then(|above| world.block(above)) else {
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
        let mut slots = vec![None; CONTAINER_SLOTS];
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
            if kind == ContainerKind::Chest {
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
                sound: kind.sound(is_open),
                data: NO_SOUND_DATA,
            });
        }
    }
}

pub(crate) fn new_block_data(name: &str) -> Option<NbtTag> {
    let kind = ContainerKind::named(name).map(ContainerKind::id);
    kind.or((name == "minecraft:ender_chest").then_some("EnderChest"))
        .map(empty_data)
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
