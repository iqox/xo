use std::sync::Arc;

use xo_protocol::{
    CONTAINER_COMBINED_HOTBAR_AND_INVENTORY, CONTAINER_CREATED_OUTPUT, CONTAINER_CURSOR,
    CONTAINER_HOTBAR, CONTAINER_INVENTORY, ContainerSlots, CreativeContent, DEFAULT_MAX_STACK_SIZE,
    GameMode, ItemInstance, ItemStack, ItemStackSizes, SlotInfo, SlotRef, SpawnCatalog,
    StackAction, StackOutcome, StackRequest, StackResponse,
};

pub const INVENTORY_SLOTS: usize = 36;
pub const HOTBAR_SLOTS: u8 = 9;
pub const CREATED_OUTPUT_SLOT: u8 = 50;

#[derive(Clone, Debug, PartialEq)]
struct Slot {
    item: ItemStack,
    id: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Location {
    Slot(usize),
    Cursor,
    Created,
}

#[derive(Clone, Debug)]
struct Contents {
    slots: [Option<Slot>; INVENTORY_SLOTS],
    cursor: Option<Slot>,
    created: Option<Slot>,
    next_stack_id: i32,
}

#[derive(Clone, Debug)]
pub struct PlayerInventory {
    contents: Contents,
    held_slot: u8,
    creative: Arc<CreativeContent>,
    stack_sizes: Arc<ItemStackSizes>,
    game_mode: GameMode,
}

struct Transaction<'a> {
    contents: Contents,
    creative: &'a CreativeContent,
    stack_sizes: &'a ItemStackSizes,
    creative_mode: bool,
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
                cursor: None,
                created: None,
                next_stack_id: 1,
            },
            held_slot: 0,
            creative: Arc::clone(&catalog.creative),
            stack_sizes: Arc::clone(&catalog.stack_sizes),
            game_mode,
        }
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
    pub fn cursor(&self) -> Option<&ItemStack> {
        self.contents.cursor.as_ref().map(|slot| &slot.item)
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
        self.contents
            .slots
            .iter()
            .map(|slot| match slot {
                Some(slot) => ItemInstance {
                    stack: slot.item.clone(),
                    stack_id: slot.id,
                },
                None => ItemInstance::empty(),
            })
            .collect()
    }

    #[must_use]
    pub fn shield_runtime_id(&self) -> i32 {
        self.creative.shield_runtime_id
    }

    pub fn handle(&mut self, request: &StackRequest) -> StackResponse {
        let mut transaction = Transaction {
            contents: self.contents.clone(),
            creative: &self.creative,
            stack_sizes: &self.stack_sizes,
            creative_mode: self.game_mode == GameMode::Creative,
            request_id: request.id,
            touched: Vec::new(),
            changed: Vec::new(),
        };
        let applied = request
            .actions
            .iter()
            .try_for_each(|action| transaction.apply(action));
        let outcome = match applied {
            Some(()) => {
                transaction.contents.created = None;
                let containers = transaction.report();
                self.contents = transaction.contents;
                StackOutcome::Accepted(containers)
            }
            None => StackOutcome::Rejected,
        };
        StackResponse {
            request_id: request.id,
            outcome,
        }
    }
}

impl Transaction<'_> {
    fn apply(&mut self, action: &StackAction) -> Option<()> {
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
            StackAction::Drop { count, source } | StackAction::Consume { count, source } => {
                self.remove(count, source)
            }
            StackAction::Destroy { count, source } => {
                self.creative_mode.then_some(())?;
                self.remove(count, source)
            }
            StackAction::CraftCreative { creative_id, .. } => {
                self.creative_mode.then_some(())?;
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

    fn craft_creative(&mut self, creative_id: u32) -> Option<()> {
        let entry = self
            .creative
            .items
            .iter()
            .find(|item| item.network_id == creative_id)?;
        let mut item = entry.item.clone();
        item.count = u16::from(self.stack_sizes.max(item.network_id));
        let id = self.next_id();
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
        let available = u8::try_from(moved.item.count).ok()?;
        if available < count {
            return None;
        }
        let merged = match self.get(to).clone() {
            Some(mut existing) => {
                if !same_item(&existing.item, &moved.item) {
                    return None;
                }
                let total = u8::try_from(existing.item.count).ok()?.checked_add(count)?;
                if total > self.stack_sizes.max(existing.item.network_id) {
                    return None;
                }
                existing.item.count = u16::from(total);
                existing
            }
            None => {
                let whole = available == count && from != Location::Created;
                let id = if whole { moved.id } else { self.next_id() };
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
        let first = self.get(from).clone();
        let second = self.get(to).clone();
        *self.get_mut(from) = second;
        *self.get_mut(to) = first;
        self.touch(source, from);
        self.touch(destination, to);
        Some(())
    }

    fn remove(&mut self, count: u8, source: SlotRef) -> Option<()> {
        let from = self.locate(source)?;
        let slot = self.get(from).clone()?;
        if count == 0 || u8::try_from(slot.item.count).ok()? < count {
            return None;
        }
        *self.get_mut(from) = shrink(slot, count);
        self.touch(source, from);
        Some(())
    }

    fn locate(&self, reference: SlotRef) -> Option<Location> {
        let location = match (reference.container, reference.slot) {
            (CONTAINER_HOTBAR, slot) if slot < HOTBAR_SLOTS => Location::Slot(usize::from(slot)),
            (CONTAINER_INVENTORY | CONTAINER_COMBINED_HOTBAR_AND_INVENTORY, slot)
                if usize::from(slot) < INVENTORY_SLOTS =>
            {
                Location::Slot(usize::from(slot))
            }
            (CONTAINER_CURSOR, 0) => Location::Cursor,
            (CONTAINER_CREATED_OUTPUT, CREATED_OUTPUT_SLOT) => Location::Created,
            _ => return None,
        };
        let expected = self.get(location).as_ref().map_or(0, |slot| slot.id);
        let matches = location == Location::Created
            || reference.stack_id == expected
            || (reference.stack_id < 0
                && reference.stack_id == self.request_id
                && self.changed.contains(&location));
        matches.then_some(location)
    }

    fn get(&self, location: Location) -> &Option<Slot> {
        match location {
            Location::Slot(index) => &self.contents.slots[index],
            Location::Cursor => &self.contents.cursor,
            Location::Created => &self.contents.created,
        }
    }

    fn get_mut(&mut self, location: Location) -> &mut Option<Slot> {
        match location {
            Location::Slot(index) => &mut self.contents.slots[index],
            Location::Cursor => &mut self.contents.cursor,
            Location::Created => &mut self.contents.created,
        }
    }

    fn next_id(&mut self) -> i32 {
        let id = self.contents.next_stack_id;
        self.contents.next_stack_id = id.checked_add(1).unwrap_or(1);
        id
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
            let Some(location) = self.location_of(reference) else {
                continue;
            };
            let info = match self.get(location) {
                Some(slot) => SlotInfo {
                    slot: reference.slot,
                    count: u8::try_from(slot.item.count).unwrap_or(DEFAULT_MAX_STACK_SIZE),
                    stack_id: slot.id,
                },
                None => SlotInfo {
                    slot: reference.slot,
                    count: 0,
                    stack_id: 0,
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

    fn location_of(&self, reference: &SlotRef) -> Option<Location> {
        match (reference.container, reference.slot) {
            (
                CONTAINER_HOTBAR | CONTAINER_INVENTORY | CONTAINER_COMBINED_HOTBAR_AND_INVENTORY,
                slot,
            ) => Some(Location::Slot(usize::from(slot))),
            (CONTAINER_CURSOR, _) => Some(Location::Cursor),
            _ => None,
        }
    }
}

fn shrink(mut slot: Slot, count: u8) -> Option<Slot> {
    slot.item.count = slot.item.count.saturating_sub(u16::from(count));
    (slot.item.count > 0).then_some(slot)
}

fn same_item(left: &ItemStack, right: &ItemStack) -> bool {
    left.network_id == right.network_id
        && left.metadata == right.metadata
        && left.block_runtime_id == right.block_runtime_id
        && left.nbt == right.nbt
}
