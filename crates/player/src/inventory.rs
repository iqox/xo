use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use xo_protocol::{
    CONTAINER_ARMOUR, CONTAINER_BARREL, CONTAINER_COMBINED_HOTBAR_AND_INVENTORY,
    CONTAINER_CREATED_OUTPUT, CONTAINER_CURSOR, CONTAINER_HOTBAR, CONTAINER_INVENTORY,
    CONTAINER_LEVEL_ENTITY, CONTAINER_OFFHAND, CONTAINER_SHULKER_BOX, ContainerSlots,
    CreativeContent, DEFAULT_MAX_STACK_SIZE, EquipmentSlot, EquipmentSlots, GameMode, ItemDrop,
    ItemInstance, ItemStack, ItemStackSizes, SlotInfo, SlotRef, SpawnCatalog, StackAction,
    StackOutcome, StackRequest, StackResponse,
};

use crate::furnace::RESULT_SLOT;
use crate::station::{Bench, Craft, NoBench, Station};

pub const INVENTORY_SLOTS: usize = 36;
pub const HOTBAR_SLOTS: u8 = 9;
pub const CREATED_OUTPUT_SLOT: u8 = 50;
pub const ARMOUR_SLOTS: usize = 4;
pub const GRID_SLOTS: usize = 9;
pub const OFFHAND_PROTOCOL_SLOT: u8 = 1;
const FIRST_CONTAINER_STACK_ID: i32 = 1 << 30;

#[derive(Clone, Debug, PartialEq)]
struct Slot {
    item: ItemStack,
    id: i32,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Location {
    Slot(usize),
    Armour(usize),
    Offhand,
    Cursor,
    Grid(usize),
    Created,
    Container(usize),
}

impl Location {
    const fn is_container(self) -> bool {
        matches!(self, Self::Container(_))
    }
}

#[derive(Clone, Debug)]
pub(crate) enum ContainerSlot {
    Empty,
    Holding(ItemStack),
    Reserved,
}

#[derive(Clone, Debug)]
pub(crate) struct ContainerItems {
    slots: Vec<Option<Slot>>,
    reserved: BTreeSet<usize>,
    last_requests: BTreeMap<usize, (u64, i32)>,
    next_stack_id: i32,
}

impl ContainerItems {
    pub(crate) fn new(slots: Vec<ContainerSlot>) -> Self {
        let mut items = Self {
            slots: Vec::with_capacity(slots.len()),
            reserved: BTreeSet::new(),
            last_requests: BTreeMap::new(),
            next_stack_id: FIRST_CONTAINER_STACK_ID,
        };
        for (index, slot) in slots.into_iter().enumerate() {
            let stacked = match slot {
                ContainerSlot::Holding(item) => Some(Slot {
                    item,
                    id: items.next_id(),
                }),
                ContainerSlot::Reserved => {
                    items.reserved.insert(index);
                    None
                }
                ContainerSlot::Empty => None,
            };
            items.slots.push(stacked);
        }
        items
    }

    pub(crate) fn instances(&self) -> Vec<ItemInstance> {
        self.slots.iter().map(instance).collect()
    }

    pub(crate) fn instance(&self, index: usize) -> Option<ItemInstance> {
        self.slots.get(index).map(instance)
    }

    pub(crate) fn stack(&self, index: usize) -> Option<&ItemStack> {
        self.slots.get(index)?.as_ref().map(|slot| &slot.item)
    }

    pub(crate) fn put(&mut self, index: usize, item: Option<ItemStack>) {
        let id = self.next_id();
        if let Some(slot) = self.slots.get_mut(index) {
            *slot = item.map(|item| Slot { item, id });
            self.reserved.remove(&index);
            self.last_requests.remove(&index);
        }
    }

    fn next_id(&mut self) -> i32 {
        let id = self.next_stack_id;
        self.next_stack_id = id.checked_add(1).unwrap_or(FIRST_CONTAINER_STACK_ID);
        id
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ItemPlace {
    Slot(usize),
    Armour(usize),
    Offhand,
}

#[derive(Debug, Default)]
pub(crate) struct PickedUp {
    pub(crate) count: u16,
    pub(crate) slots: Vec<usize>,
    pub(crate) is_offhand_changed: bool,
}

pub(crate) struct Picked {
    pub(crate) source: usize,
    pub(crate) target: usize,
}

impl PickedUp {
    fn changed(&mut self, slot: Option<usize>) {
        match slot {
            Some(slot) => self.slots.push(slot),
            None => self.is_offhand_changed = true,
        }
    }
}

impl Contents {
    fn next_id(&mut self) -> i32 {
        let id = self.next_stack_id;
        self.next_stack_id = Some(id + 1)
            .filter(|next| *next < FIRST_CONTAINER_STACK_ID)
            .unwrap_or(1);
        id
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InventoryItems {
    pub slots: [Option<ItemStack>; INVENTORY_SLOTS],
    pub armour: [Option<ItemStack>; ARMOUR_SLOTS],
    pub offhand: Option<ItemStack>,
    pub cursor: Option<ItemStack>,
    pub grid: [Option<ItemStack>; GRID_SLOTS],
    pub held_slot: u8,
}

impl Default for InventoryItems {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| None),
            armour: std::array::from_fn(|_| None),
            offhand: None,
            cursor: None,
            grid: std::array::from_fn(|_| None),
            held_slot: 0,
        }
    }
}

#[derive(Clone, Debug)]
struct Contents {
    slots: [Option<Slot>; INVENTORY_SLOTS],
    armour: [Option<Slot>; ARMOUR_SLOTS],
    offhand: Option<Slot>,
    cursor: Option<Slot>,
    grid: [Option<Slot>; GRID_SLOTS],
    created: Option<Slot>,
    next_stack_id: i32,
}

#[derive(Clone, Debug)]
pub struct PlayerInventory {
    contents: Contents,
    last_requests: BTreeMap<Location, i32>,
    held_slot: u8,
    creative: Arc<CreativeContent>,
    stack_sizes: Arc<ItemStackSizes>,
    equipment: Arc<EquipmentSlots>,
    game_mode: GameMode,
    drop_room: usize,
    dropped: Vec<ItemStack>,
}

struct Transaction<'a> {
    contents: Contents,
    beside: ContainerItems,
    viewer: u64,
    last_requests: &'a BTreeMap<Location, i32>,
    creative: &'a CreativeContent,
    stack_sizes: &'a ItemStackSizes,
    equipment: &'a EquipmentSlots,
    creative_mode: bool,
    drop_room: usize,
    dropped: Vec<ItemStack>,
    bench: &'a mut dyn Bench,
    station: Option<Station>,
    has_crafted: bool,
    results: Vec<Option<ItemStack>>,
    request_id: i32,
    touched: Vec<SlotRef>,
    changed: Vec<Location>,
}

impl PlayerInventory {
    #[must_use]
    pub fn new(catalog: &SpawnCatalog, game_mode: GameMode) -> Self {
        Self {
            contents: Contents {
                slots: std::array::from_fn(|_| None),
                armour: std::array::from_fn(|_| None),
                offhand: None,
                cursor: None,
                grid: std::array::from_fn(|_| None),
                created: None,
                next_stack_id: 1,
            },
            last_requests: BTreeMap::new(),
            held_slot: 0,
            creative: Arc::clone(&catalog.creative),
            stack_sizes: Arc::clone(&catalog.stack_sizes),
            equipment: Arc::clone(&catalog.equipment),
            game_mode,
            drop_room: usize::MAX,
            dropped: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_items(catalog: &SpawnCatalog, game_mode: GameMode, items: InventoryItems) -> Self {
        let mut inventory = Self::new(catalog, game_mode);
        inventory.select(items.held_slot);
        let mut ids = 1..;
        let mut stacked = |item: Option<ItemStack>| {
            let item = item?;
            ids.next().map(|id| Slot { item, id })
        };
        let contents = &mut inventory.contents;
        contents.slots = items.slots.map(&mut stacked);
        contents.armour = items.armour.map(&mut stacked);
        contents.offhand = stacked(items.offhand);
        contents.cursor = stacked(items.cursor);
        contents.grid = items.grid.map(&mut stacked);
        contents.next_stack_id = ids.next().unwrap_or(1);
        inventory
    }

    #[must_use]
    pub fn items(&self) -> InventoryItems {
        let mut settled = self.clone();
        settled.return_cursor();
        settled.return_grid();
        let item = |slot: Option<Slot>| slot.map(|slot| slot.item);
        InventoryItems {
            slots: settled.contents.slots.map(item),
            armour: settled.contents.armour.map(item),
            offhand: item(settled.contents.offhand),
            cursor: item(settled.contents.cursor),
            grid: settled.contents.grid.map(item),
            held_slot: settled.held_slot,
        }
    }

    pub(crate) fn set_game_mode(&mut self, game_mode: GameMode) {
        self.game_mode = game_mode;
        self.contents.created = None;
    }

    #[must_use]
    pub fn held_slot(&self) -> u8 {
        self.held_slot
    }

    #[must_use]
    pub fn held(&self) -> Option<&ItemStack> {
        self.slot(usize::from(self.held_slot))
    }

    #[must_use]
    pub fn slot(&self, index: usize) -> Option<&ItemStack> {
        self.contents
            .slots
            .get(index)
            .and_then(Option::as_ref)
            .map(|slot| &slot.item)
    }

    #[must_use]
    pub fn held_instance(&self) -> ItemInstance {
        self.contents
            .slots
            .get(usize::from(self.held_slot))
            .map_or_else(ItemInstance::empty, instance)
    }

    #[must_use]
    pub fn cursor(&self) -> Option<&ItemStack> {
        self.contents.cursor.as_ref().map(|slot| &slot.item)
    }

    #[must_use]
    pub fn cursor_instance(&self) -> ItemInstance {
        instance(&self.contents.cursor)
    }

    pub fn select(&mut self, hotbar_slot: u8) -> bool {
        if hotbar_slot >= HOTBAR_SLOTS {
            return false;
        }
        self.held_slot = hotbar_slot;
        true
    }

    #[must_use]
    pub fn instances(&self) -> Vec<ItemInstance> {
        self.contents.slots.iter().map(instance).collect()
    }

    #[must_use]
    pub fn armour(&self) -> [ItemInstance; ARMOUR_SLOTS] {
        std::array::from_fn(|index| instance(&self.contents.armour[index]))
    }

    #[must_use]
    pub fn offhand(&self) -> ItemInstance {
        instance(&self.contents.offhand)
    }

    #[must_use]
    pub fn is_wearable(&self, network_id: i32) -> bool {
        self.wearable_index(network_id).is_some()
    }

    pub fn wear_held(&mut self) -> bool {
        let Some(index) = self
            .held()
            .filter(|held| held.count == 1)
            .and_then(|held| self.wearable_index(held.network_id))
        else {
            return false;
        };
        let contents = &mut self.contents;
        std::mem::swap(
            &mut contents.slots[usize::from(self.held_slot)],
            &mut contents.armour[index],
        );
        self.last_requests
            .remove(&Location::Slot(usize::from(self.held_slot)));
        self.last_requests.remove(&Location::Armour(index));
        true
    }

    pub fn return_cursor(&mut self) -> bool {
        let Some(held) = self.contents.cursor.take() else {
            return false;
        };
        self.last_requests.remove(&Location::Cursor);
        self.contents.cursor = self.stow(held);
        true
    }

    #[must_use]
    pub fn grid(&self) -> [ItemInstance; GRID_SLOTS] {
        std::array::from_fn(|index| instance(&self.contents.grid[index]))
    }

    pub(crate) fn has_grid_items(&self) -> bool {
        self.contents.grid.iter().any(Option::is_some)
    }

    pub(crate) fn return_grid(&mut self) -> bool {
        let mut has_moved = false;
        for index in 0..GRID_SLOTS {
            let Some(held) = self.contents.grid[index].take() else {
                continue;
            };
            let count = held.item.count;
            let left = self.stow(held);
            if left.as_ref().is_none_or(|left| left.item.count != count) {
                self.last_requests.remove(&Location::Grid(index));
                has_moved = true;
            }
            self.contents.grid[index] = left;
        }
        has_moved
    }

    fn stow(&mut self, mut held: Slot) -> Option<Slot> {
        let max = u16::from(self.stack_sizes.max(held.item.network_id));
        for (index, slot) in self.contents.slots.iter_mut().enumerate() {
            let Some(slot) = slot
                .as_mut()
                .filter(|slot| same_item(&slot.item, &held.item))
            else {
                continue;
            };
            let moved = held.item.count.min(max.saturating_sub(slot.item.count));
            if moved > 0 {
                slot.item.count += moved;
                held.item.count -= moved;
                self.last_requests.remove(&Location::Slot(index));
            }
        }
        if held.item.count == 0 {
            return None;
        }
        let Some(index) = self.contents.slots.iter().position(Option::is_none) else {
            return Some(held);
        };
        self.contents.slots[index] = Some(held);
        self.last_requests.remove(&Location::Slot(index));
        None
    }

    pub(crate) fn pick_up(&mut self, stack: &ItemStack) -> PickedUp {
        let max = u16::from(self.stack_sizes.max(stack.network_id));
        let mut left = stack.count;
        let mut picked = PickedUp::default();
        let contents = &mut self.contents;
        for (index, slot) in std::iter::once((None, &mut contents.offhand)).chain(
            contents
                .slots
                .iter_mut()
                .enumerate()
                .map(|(index, slot)| (Some(index), slot)),
        ) {
            let Some(slot) = slot.as_mut().filter(|slot| same_item(&slot.item, stack)) else {
                continue;
            };
            let moved = left.min(max.saturating_sub(slot.item.count));
            if moved > 0 {
                slot.item.count += moved;
                left -= moved;
                picked.changed(index);
            }
        }
        while left > 0
            && let Some(index) = self.contents.slots.iter().position(Option::is_none)
        {
            let count = left.min(max.max(1));
            let id = self.contents.next_id();
            self.contents.slots[index] = Some(Slot {
                item: ItemStack {
                    count,
                    ..stack.clone()
                },
                id,
            });
            self.last_requests.remove(&Location::Slot(index));
            left -= count;
            picked.changed(Some(index));
        }
        picked.count = stack.count - left;
        picked
    }

    pub(crate) fn set_item(&mut self, place: ItemPlace, item: Option<ItemStack>) {
        let item = item.filter(|item| item.network_id != 0 && item.count > 0);
        let item = item.map(|item| ItemStack {
            count: item.count.min(self.max_stack(item.network_id)),
            ..item
        });
        let id = self.contents.next_id();
        let contents = &mut self.contents;
        let (slot, location) = match place {
            ItemPlace::Slot(index) => (contents.slots.get_mut(index), Location::Slot(index)),
            ItemPlace::Armour(index) => (contents.armour.get_mut(index), Location::Armour(index)),
            ItemPlace::Offhand => (Some(&mut contents.offhand), Location::Offhand),
        };
        if let Some(slot) = slot {
            *slot = item.map(|item| Slot { item, id });
            self.last_requests.remove(&location);
        }
    }

    pub(crate) fn pick(&mut self, item: ItemStack, can_create: bool) -> Option<Picked> {
        let hotbar = usize::from(HOTBAR_SLOTS);
        let held = usize::from(self.held_slot);
        let is_same = |slot: &Option<Slot>| {
            slot.as_ref()
                .is_some_and(|slot| same_item(&slot.item, &item))
        };
        let slots = &self.contents.slots;
        let known = if slots.get(held).is_some_and(is_same) {
            Some(held)
        } else {
            slots.iter().position(is_same)
        };
        if known.is_none() && !can_create {
            return None;
        }
        let source = known.or_else(|| slots.iter().position(Option::is_none));
        let source = source.unwrap_or(held);
        let target = if source < hotbar { source } else { held };
        if source != target {
            self.contents.slots.swap(source, target);
            self.last_requests.remove(&Location::Slot(source));
            self.last_requests.remove(&Location::Slot(target));
        }
        if known.is_none() {
            self.set_item(ItemPlace::Slot(target), Some(item));
        }
        Some(Picked { source, target })
    }

    pub(crate) fn creative(&self) -> &CreativeContent {
        &self.creative
    }

    pub(crate) fn restore(&mut self, items: InventoryItems) {
        self.clear();
        for (index, item) in items.slots.into_iter().enumerate() {
            self.set_item(ItemPlace::Slot(index), item);
        }
        for (index, item) in items.armour.into_iter().enumerate() {
            self.set_item(ItemPlace::Armour(index), item);
        }
        self.set_item(ItemPlace::Offhand, items.offhand);
        let id = self.contents.next_id();
        self.contents.cursor = items.cursor.map(|item| Slot { item, id });
        for (index, item) in items.grid.into_iter().enumerate() {
            let id = self.contents.next_id();
            self.contents.grid[index] = item.map(|item| Slot { item, id });
        }
    }

    pub(crate) fn clear(&mut self) -> u32 {
        let next_stack_id = self.contents.next_id();
        let contents = &self.contents;
        let worn = contents.armour.iter().chain([&contents.offhand]);
        let stacks = contents.slots.iter().chain(worn);
        let stacks = stacks.chain([&contents.cursor]).chain(&contents.grid);
        let removed = stacks.flatten().map(|slot| u32::from(slot.item.count));
        let removed = removed.sum();
        self.contents = Contents {
            slots: std::array::from_fn(|_| None),
            armour: std::array::from_fn(|_| None),
            offhand: None,
            cursor: None,
            grid: std::array::from_fn(|_| None),
            created: None,
            next_stack_id,
        };
        self.last_requests.clear();
        removed
    }

    pub(crate) fn max_stack(&self, network_id: i32) -> u16 {
        u16::from(self.stack_sizes.max(network_id)).max(1)
    }

    #[must_use]
    pub fn count_item(&self, network_id: i32) -> u32 {
        let slots = self.contents.slots.iter().flatten();
        let same = slots.filter(|slot| slot.item.network_id == network_id);
        same.map(|slot| u32::from(slot.item.count)).sum()
    }

    pub(crate) fn take_item(&mut self, network_id: i32, count: u32) -> bool {
        if self.count_item(network_id) < count {
            return false;
        }
        let mut left = count;
        for (index, place) in self.contents.slots.iter_mut().enumerate() {
            let is_same = |slot: &Slot| slot.item.network_id == network_id;
            if left == 0 || !place.as_ref().is_some_and(is_same) {
                continue;
            }
            *place = place.take().and_then(|mut slot| {
                let taken = u16::try_from(left).unwrap_or(u16::MAX).min(slot.item.count);
                left -= u32::from(taken);
                slot.item.count -= taken;
                (slot.item.count > 0).then_some(slot)
            });
            self.last_requests.remove(&Location::Slot(index));
        }
        true
    }

    pub(crate) fn spend_held(&mut self) {
        let index = usize::from(self.held_slot());
        if let Some(slot) = self.contents.slots.get_mut(index) {
            *slot = slot.take().and_then(|slot| shrink(slot, 1));
        }
    }

    pub(crate) fn replace_held(&mut self, item: Option<ItemStack>) {
        let index = usize::from(self.held_slot());
        if let Some(slot) = self.contents.slots.get_mut(index) {
            *slot = slot.take().and_then(|slot| {
                Some(Slot {
                    item: item?,
                    ..slot
                })
            });
        }
    }

    pub(crate) fn replace_armour(&mut self, piece: usize, item: Option<ItemStack>) {
        if let Some(slot) = self.contents.armour.get_mut(piece) {
            *slot = slot.take().and_then(|slot| {
                Some(Slot {
                    item: item?,
                    ..slot
                })
            });
        }
    }

    pub(crate) fn has_room_for_some(&self, stack: &ItemStack) -> bool {
        let max = self.max_stack(stack.network_id);
        let slots = self.contents.slots.iter().chain([&self.contents.offhand]);
        self.contents.slots.iter().any(Option::is_none)
            || slots
                .flatten()
                .any(|slot| same_item(&slot.item, stack) && slot.item.count < max)
    }

    pub(crate) fn has_room_for(&self, stacks: &[ItemStack]) -> bool {
        let mut trial = self.clone();
        stacks
            .iter()
            .all(|stack| trial.pick_up(stack).count == stack.count)
    }

    pub(crate) fn limit_drops(&mut self, room: usize) {
        self.drop_room = room;
    }

    pub(crate) fn dropped(&self) -> &[ItemStack] {
        &self.dropped
    }

    pub fn take_dropped(&mut self) -> Vec<ItemStack> {
        std::mem::take(&mut self.dropped)
    }

    pub(crate) fn loose(&self) -> Vec<(Location, ItemStack)> {
        let grid = self.contents.grid.iter().enumerate();
        let grid = grid.map(|(index, slot)| (Location::Grid(index), slot));
        [(Location::Cursor, &self.contents.cursor)]
            .into_iter()
            .chain(grid)
            .filter_map(|(location, slot)| Some((location, slot.as_ref()?.item.clone())))
            .collect()
    }

    pub(crate) fn take_loose(&mut self, location: Location) {
        let slot = match location {
            Location::Cursor => &mut self.contents.cursor,
            Location::Grid(index) => &mut self.contents.grid[index],
            _ => return,
        };
        *slot = None;
        self.last_requests.remove(&location);
    }

    pub(crate) fn drop_from_slot(
        &mut self,
        drop: &ItemDrop,
        request_id: i32,
    ) -> Option<(ItemStack, ItemInstance)> {
        let index = usize::try_from(drop.slot).ok()?;
        let count = u8::try_from(drop.count).ok().filter(|count| *count > 0)?;
        let slot = self.contents.slots.get_mut(index)?;
        let held = slot.as_ref().filter(|held| {
            held.item.count >= drop.count
                && held.item.network_id == drop.held.network_id
                && held.item.metadata == drop.held.metadata
        })?;
        let dropped = ItemStack {
            count: drop.count,
            ..held.item.clone()
        };
        *slot = shrink(held.clone(), count);
        let left = instance(slot);
        if request_id < 0 {
            self.last_requests.insert(Location::Slot(index), request_id);
        }
        Some((dropped, left))
    }

    fn wearable_index(&self, network_id: i32) -> Option<usize> {
        self.equipment
            .slot(network_id)
            .and_then(EquipmentSlot::armour_index)
            .filter(|_| self.stack_sizes.max(network_id) == 1)
    }

    #[must_use]
    pub fn shield_runtime_id(&self) -> i32 {
        self.creative.shield_runtime_id
    }

    pub fn handle(&mut self, request: &StackRequest) -> StackResponse {
        self.handle_at(request, &mut NoBench)
    }

    pub(crate) fn handle_at(
        &mut self,
        request: &StackRequest,
        bench: &mut dyn Bench,
    ) -> StackResponse {
        self.handle_beside(request, &mut ContainerItems::new(Vec::new()), 0, bench)
            .0
    }

    pub(crate) fn handle_beside(
        &mut self,
        request: &StackRequest,
        beside: &mut ContainerItems,
        viewer: u64,
        bench: &mut dyn Bench,
    ) -> (StackResponse, Vec<usize>) {
        let mut touched = Vec::new();
        let mut transaction = Transaction {
            contents: self.contents.clone(),
            beside: beside.clone(),
            viewer,
            last_requests: &self.last_requests,
            creative: &self.creative,
            stack_sizes: &self.stack_sizes,
            equipment: &self.equipment,
            creative_mode: self.game_mode == GameMode::Creative,
            drop_room: self.drop_room,
            dropped: Vec::new(),
            station: bench.station(),
            bench,
            has_crafted: false,
            results: Vec::new(),
            request_id: request.id,
            touched: Vec::new(),
            changed: Vec::new(),
        };
        let mut actions = request.actions.as_slice();
        let mut applied = Some(());
        while let ([action, next @ ..], Some(())) = (actions, applied) {
            applied = transaction.apply(action, next);
            actions = next;
        }
        let applied = applied.filter(|()| transaction.has_taken_results());
        let outcome = match applied {
            Some(()) => {
                transaction.contents.created = None;
                let containers = transaction.report();
                let changed = transaction.changed;
                self.contents = transaction.contents;
                self.dropped.extend(transaction.dropped);
                *beside = transaction.beside;
                for location in changed {
                    if let Location::Container(index) = location {
                        beside.last_requests.insert(index, (viewer, request.id));
                        touched.push(index);
                    } else {
                        self.last_requests.insert(location, request.id);
                    }
                }
                StackOutcome::Accepted(containers)
            }
            None => StackOutcome::Rejected,
        };
        let response = StackResponse {
            request_id: request.id,
            outcome,
        };
        (response, touched)
    }
}

impl Transaction<'_> {
    fn apply(&mut self, action: &StackAction, next: &[StackAction]) -> Option<()> {
        match *action {
            StackAction::Take {
                count,
                source,
                destination,
            }
            | StackAction::Place {
                count,
                source,
                destination,
            } => self.transfer(count, source, destination),
            StackAction::Swap {
                source,
                destination,
            } => self.swap(source, destination),
            StackAction::Drop { count, source } => {
                self.drop_room = self.drop_room.checked_sub(1)?;
                let item = self.remove(count, source)?;
                self.dropped.push(item);
                Some(())
            }
            StackAction::Consume { source, .. } if self.has_crafted => {
                let location = location_of(&source, self.station)?;
                matches!(location, Location::Slot(_) | Location::Grid(_)).then_some(())?;
                self.touch(source, location);
                Some(())
            }
            StackAction::CraftRecipe { recipe_id, .. }
                if self.station == Some(Station::EnchantingTable) =>
            {
                let laid = self.contents.grid[0].as_ref()?.id;
                let offer = self.bench.offer(recipe_id, laid)?;
                self.work(&Craft::Enchant { offer })
            }
            StackAction::CraftRecipeOptional { ref name, .. } => {
                (self.station == Some(Station::Anvil)).then_some(())?;
                self.work(&Craft::Combine { name: name.clone() })
            }
            StackAction::CraftRecipe { recipe_id, times } => {
                let id = recipe_id;
                self.craft(&Craft::Recipe { id, times }, next)
            }
            StackAction::CraftRecipeAuto { recipe_id, times } => {
                let id = recipe_id;
                self.craft(&Craft::Auto { id, times }, next)
            }
            StackAction::Create { results_slot } if !self.results.is_empty() => {
                let result = self.results.get_mut(usize::from(results_slot))?.take()?;
                self.make(result)
            }
            StackAction::Consume { count, source } | StackAction::Destroy { count, source } => {
                self.creative_mode.then_some(())?;
                self.remove(count, source).map(drop)
            }
            StackAction::CraftCreative { creative_id, .. } => {
                (self.creative_mode && !self.has_crafted).then_some(())?;
                self.craft_creative(creative_id)
            }
            StackAction::MineBlock {
                hotbar_slot,
                stack_id,
                ..
            } => self.mine_block(hotbar_slot, stack_id),
            StackAction::Create { .. } | StackAction::CraftResultsDeprecated => Some(()),
            StackAction::Unsupported(_) => None,
        }
    }

    fn work(&mut self, craft: &Craft) -> Option<()> {
        let station = self.station?;
        if self.has_crafted || self.contents.created.is_some() {
            return None;
        }
        let cells = self.contents.grid.iter().take(station.grid_slots());
        let inputs: Vec<ItemStack> = cells.map(|cell| instance(cell).stack).collect();
        let crafted = self.bench.craft(craft, &inputs)?;
        let [result] = crafted.results.as_slice() else {
            return None;
        };
        if result.network_id == 0 || result.count == 0 {
            return None;
        }
        for (cell, count) in crafted.consumed.into_iter().filter(|(_, count)| *count > 0) {
            let reference = station.grid_slot(u8::try_from(cell).ok()?, 0)?;
            let location = Location::Grid(cell);
            let slot = self.get(location).clone()?;
            (slot.item.count >= u16::from(count)).then_some(())?;
            *self.get_mut(location) = shrink(slot, count);
            self.touch(reference, location);
        }
        self.has_crafted = true;
        self.make(result.clone())
    }

    fn craft(&mut self, craft: &Craft, next: &[StackAction]) -> Option<()> {
        let station = self.station?;
        if self.has_crafted || self.contents.created.is_some() || craft.times() == 0 {
            return None;
        }
        let claimed = self.claims(matches!(craft, Craft::Auto { .. }), next)?;
        let inputs: Vec<(Location, ItemStack)> = match craft {
            Craft::Auto { .. } => claimed
                .iter()
                .filter_map(|(location, count)| {
                    let stack = self.get(*location).as_ref()?.item.clone();
                    let count = u16::from(*count);
                    Some((*location, ItemStack { count, ..stack }))
                })
                .collect(),
            _ => (0..station.grid_slots())
                .map(|index| {
                    (
                        Location::Grid(index),
                        instance(&self.contents.grid[index]).stack,
                    )
                })
                .collect(),
        };
        let stacks: Vec<ItemStack> = inputs.iter().map(|(_, stack)| stack.clone()).collect();
        let crafted = self.bench.craft(craft, &stacks)?;
        let mut consumed: BTreeMap<Location, u8> = BTreeMap::new();
        for (index, count) in crafted.consumed.into_iter().filter(|(_, count)| *count > 0) {
            let spent = consumed.entry(inputs.get(index)?.0).or_default();
            *spent = spent.checked_add(count)?;
        }
        let is_real = |result: &ItemStack| result.network_id != 0 && result.count > 0;
        if consumed != claimed || crafted.results.is_empty() || !crafted.results.iter().all(is_real)
        {
            return None;
        }
        for (location, count) in claimed {
            let slot = self.get(location).clone()?;
            *self.get_mut(location) = shrink(slot, count);
        }
        self.has_crafted = true;
        if let [result] = crafted.results.as_slice() {
            return self.make(result.clone());
        }
        self.results = crafted.results.into_iter().map(Some).collect();
        Some(())
    }

    fn claims(&self, is_auto: bool, next: &[StackAction]) -> Option<BTreeMap<Location, u8>> {
        let mut claims: BTreeMap<Location, u8> = BTreeMap::new();
        for action in next {
            let StackAction::Consume { count, source } = *action else {
                continue;
            };
            let claimed_before = (source.stack_id == self.request_id)
                .then(|| location_of(&source, self.station))
                .flatten()
                .filter(|location| claims.contains_key(location));
            let location = claimed_before.or_else(|| self.locate(source))?;
            let is_usable = match location {
                Location::Grid(_) => true,
                Location::Slot(_) => is_auto,
                _ => false,
            };
            let claimed = claims.entry(location).or_default();
            *claimed = claimed.checked_add(count)?;
            let held = self.get(location).as_ref()?.item.count;
            if !is_usable || count == 0 || held < u16::from(*claimed) {
                return None;
            }
        }
        (!claims.is_empty()).then_some(claims)
    }

    fn make(&mut self, item: ItemStack) -> Option<()> {
        if self.contents.created.is_some() {
            return None;
        }
        let id = self.next_id(Location::Created);
        self.contents.created = Some(Slot { item, id });
        Some(())
    }

    fn has_taken_results(&self) -> bool {
        !self.has_crafted
            || (self.contents.created.is_none() && self.results.iter().all(Option::is_none))
    }

    fn craft_creative(&mut self, creative_id: u32) -> Option<()> {
        let mut item = self.creative.item(creative_id)?.clone();
        item.count = u16::from(self.stack_sizes.max(item.network_id));
        let id = self.next_id(Location::Created);
        self.contents.created = Some(Slot { item, id });
        Some(())
    }

    fn mine_block(&self, hotbar_slot: i32, stack_id: i32) -> Option<()> {
        let index = u8::try_from(hotbar_slot)
            .ok()
            .filter(|slot| *slot < HOTBAR_SLOTS)?;
        let expected = self
            .get(Location::Slot(usize::from(index)))
            .as_ref()
            .map_or(0, |slot| slot.id);
        (stack_id == expected).then_some(())
    }

    fn transfer(&mut self, count: u8, source: SlotRef, destination: SlotRef) -> Option<()> {
        let from = self.locate(source)?;
        let to = self.locate(destination)?;
        if count == 0 || from == to || to == Location::Created {
            return None;
        }
        let moved = self.get(from).clone()?;
        let available = moved.item.count;
        if available < u16::from(count)
            || self.is_too_many(from, &moved.item, count)
            || !self.fits(to, &moved.item, count)
        {
            return None;
        }
        let merged = match self.get(to).clone() {
            Some(mut existing) => {
                if !same_item(&existing.item, &moved.item) {
                    return None;
                }
                let total = u8::try_from(existing.item.count).ok()?.checked_add(count)?;
                if total > self.stack_sizes.max(existing.item.network_id)
                    || !self.fits(to, &existing.item, total)
                {
                    return None;
                }
                existing.item.count = u16::from(total);
                existing
            }
            None => {
                let whole = available == u16::from(count) && from != Location::Created;
                let id = if whole && from.is_container() == to.is_container() {
                    moved.id
                } else {
                    self.next_id(to)
                };
                let mut item = moved.item.clone();
                item.count = u16::from(count);
                Slot { item, id }
            }
        };
        *self.get_mut(from) = shrink(moved, count);
        *self.get_mut(to) = Some(merged);
        self.touch(source, from);
        self.touch(destination, to);
        Some(())
    }

    fn swap(&mut self, source: SlotRef, destination: SlotRef) -> Option<()> {
        let from = self.locate(source)?;
        let to = self.locate(destination)?;
        if from == Location::Created || to == Location::Created {
            return None;
        }
        let mut first = self.get(from).clone();
        let mut second = self.get(to).clone();
        for (location, slot) in [(to, &first), (from, &second)] {
            if let Some(slot) = slot {
                let count = u8::try_from(slot.item.count).ok()?;
                self.fits(location, &slot.item, count).then_some(())?;
            }
        }
        if from.is_container() != to.is_container() {
            for (location, slot) in [(to, &mut first), (from, &mut second)] {
                if let Some(slot) = slot {
                    slot.id = self.next_id(location);
                }
            }
        }
        *self.get_mut(from) = second;
        *self.get_mut(to) = first;
        self.touch(source, from);
        self.touch(destination, to);
        Some(())
    }

    fn remove(&mut self, count: u8, source: SlotRef) -> Option<ItemStack> {
        let from = self.locate(source)?;
        let slot = self.get(from).clone()?;
        if count == 0
            || slot.item.count < u16::from(count)
            || self.is_too_many(from, &slot.item, count)
        {
            return None;
        }
        let removed = ItemStack {
            count: u16::from(count),
            ..slot.item.clone()
        };
        *self.get_mut(from) = shrink(slot, count);
        self.touch(source, from);
        Some(removed)
    }

    fn is_too_many(&self, from: Location, item: &ItemStack, count: u8) -> bool {
        from == Location::Created && count > self.stack_sizes.max(item.network_id)
    }

    fn fits(&self, location: Location, item: &ItemStack, count: u8) -> bool {
        match location {
            Location::Armour(index) => {
                let slot = self.equipment.slot(item.network_id);
                count == 1 && slot.and_then(EquipmentSlot::armour_index) == Some(index)
            }
            Location::Offhand => {
                self.equipment.slot(item.network_id) == Some(EquipmentSlot::Offhand)
            }
            Location::Container(RESULT_SLOT) => !self.station.is_some_and(Station::is_furnace),
            Location::Slot(_)
            | Location::Cursor
            | Location::Grid(_)
            | Location::Created
            | Location::Container(_) => true,
        }
    }

    fn locate(&self, reference: SlotRef) -> Option<Location> {
        let location = location_of(&reference, self.station)?;
        let last_request = match location {
            Location::Container(index) => {
                if index >= self.beside.slots.len() || self.beside.reserved.contains(&index) {
                    return None;
                }
                let last_request = self.beside.last_requests.get(&index);
                last_request
                    .filter(|(viewer, _)| *viewer == self.viewer)
                    .map(|(_, id)| *id)
            }
            _ => self.last_requests.get(&location).copied(),
        };
        let expected = self.get(location).as_ref().map_or(0, |slot| slot.id);
        let matches = location == Location::Created
            || reference.stack_id == expected
            || (reference.stack_id < 0
                && (last_request == Some(reference.stack_id)
                    || (reference.stack_id == self.request_id
                        && self.changed.contains(&location))));
        matches.then_some(location)
    }

    fn get(&self, location: Location) -> &Option<Slot> {
        match location {
            Location::Slot(index) => &self.contents.slots[index],
            Location::Armour(index) => &self.contents.armour[index],
            Location::Offhand => &self.contents.offhand,
            Location::Cursor => &self.contents.cursor,
            Location::Grid(index) => &self.contents.grid[index],
            Location::Created => &self.contents.created,
            Location::Container(index) => &self.beside.slots[index],
        }
    }

    fn get_mut(&mut self, location: Location) -> &mut Option<Slot> {
        match location {
            Location::Slot(index) => &mut self.contents.slots[index],
            Location::Armour(index) => &mut self.contents.armour[index],
            Location::Offhand => &mut self.contents.offhand,
            Location::Cursor => &mut self.contents.cursor,
            Location::Grid(index) => &mut self.contents.grid[index],
            Location::Created => &mut self.contents.created,
            Location::Container(index) => &mut self.beside.slots[index],
        }
    }

    fn next_id(&mut self, owner: Location) -> i32 {
        if owner.is_container() {
            return self.beside.next_id();
        }
        self.contents.next_id()
    }

    fn touch(&mut self, reference: SlotRef, location: Location) {
        if location == Location::Created {
            return;
        }
        if !self.changed.contains(&location) {
            self.changed.push(location);
        }
        self.touched.retain(|seen| {
            (seen.container, seen.dynamic_id, seen.slot)
                != (reference.container, reference.dynamic_id, reference.slot)
        });
        self.touched.push(reference);
    }

    fn report(&self) -> Vec<ContainerSlots> {
        let mut containers: Vec<ContainerSlots> = Vec::new();
        for reference in &self.touched {
            let Some(location) = location_of(reference, self.station) else {
                continue;
            };
            let info = match self.get(location) {
                Some(slot) => SlotInfo {
                    slot: reference.slot,
                    count: u8::try_from(slot.item.count).unwrap_or(DEFAULT_MAX_STACK_SIZE),
                    stack_id: slot.id,
                    damage: slot.item.damage(),
                },
                None => SlotInfo {
                    slot: reference.slot,
                    count: 0,
                    stack_id: 0,
                    damage: 0,
                },
            };
            match containers.iter_mut().find(|container| {
                container.container == reference.container
                    && container.dynamic_id == reference.dynamic_id
            }) {
                Some(container) => container.slots.push(info),
                None => containers.push(ContainerSlots {
                    container: reference.container,
                    dynamic_id: reference.dynamic_id,
                    slots: vec![info],
                }),
            }
        }
        containers
    }
}

fn location_of(reference: &SlotRef, station: Option<Station>) -> Option<Location> {
    let index = usize::from(reference.slot);
    match reference.container {
        CONTAINER_HOTBAR if reference.slot < HOTBAR_SLOTS => Some(Location::Slot(index)),
        CONTAINER_INVENTORY | CONTAINER_COMBINED_HOTBAR_AND_INVENTORY
            if index < INVENTORY_SLOTS =>
        {
            Some(Location::Slot(index))
        }
        CONTAINER_LEVEL_ENTITY | CONTAINER_BARREL | CONTAINER_SHULKER_BOX
            if !station.is_some_and(Station::is_furnace) =>
        {
            Some(Location::Container(index))
        }
        CONTAINER_ARMOUR if index < ARMOUR_SLOTS => Some(Location::Armour(index)),
        CONTAINER_OFFHAND if reference.slot <= OFFHAND_PROTOCOL_SLOT => Some(Location::Offhand),
        CONTAINER_CURSOR if index == 0 => Some(Location::Cursor),
        CONTAINER_CREATED_OUTPUT if reference.slot == CREATED_OUTPUT_SLOT => {
            Some(Location::Created)
        }
        container => {
            let station = station?;
            let furnace_slot = station.furnace_slot(container);
            let cell = station.grid_cell(container, reference.slot);
            cell.map(Location::Grid).or(furnace_slot
                .filter(|slot| *slot == index)
                .map(Location::Container))
        }
    }
}

fn instance(slot: &Option<Slot>) -> ItemInstance {
    match slot {
        Some(slot) => ItemInstance {
            stack: slot.item.clone(),
            stack_id: slot.id,
        },
        None => ItemInstance::empty(),
    }
}

fn shrink(mut slot: Slot, count: u8) -> Option<Slot> {
    slot.item.count = slot.item.count.saturating_sub(u16::from(count));
    (slot.item.count > 0).then_some(slot)
}

pub(crate) fn same_item(left: &ItemStack, right: &ItemStack) -> bool {
    left.network_id == right.network_id
        && left.metadata == right.metadata
        && left.block_runtime_id == right.block_runtime_id
        && left.nbt == right.nbt
}
