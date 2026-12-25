use std::collections::BTreeMap;

use xo_protocol::{
    CONTAINER_ANVIL_INPUT, CONTAINER_ANVIL_MATERIAL, CONTAINER_BLAST_FURNACE_INGREDIENT,
    CONTAINER_CRAFTING_INPUT, CONTAINER_ENCHANTING_INPUT, CONTAINER_ENCHANTING_MATERIAL,
    CONTAINER_FURNACE_FUEL, CONTAINER_FURNACE_INGREDIENT, CONTAINER_FURNACE_RESULT,
    CONTAINER_SMOKER_INGREDIENT, CONTAINER_TYPE_ANVIL, CONTAINER_TYPE_BLAST_FURNACE,
    CONTAINER_TYPE_CRAFTING_TABLE, CONTAINER_TYPE_ENCHANTING_TABLE, CONTAINER_TYPE_FURNACE,
    CONTAINER_TYPE_INVENTORY, CONTAINER_TYPE_SMOKER, Enchantment, ItemStack, SlotRef,
};
use xo_world::World;

use crate::attempt::{Attempt, Surroundings};
use crate::furnace::{FUEL_SLOT, INGREDIENT_SLOT, RESULT_SLOT};
use crate::inventory::GRID_SLOTS;
use crate::session::PlaySession;

const INVENTORY_GRID_SLOTS: usize = 4;
const PAIR_SLOTS: usize = 2;
const INVENTORY_START: u8 = 28;
const CRAFTING_TABLE_START: u8 = 32;
const ENCHANTING_TABLE_START: u8 = 14;
const ANVIL_START: u8 = 1;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[non_exhaustive]
pub enum Station {
    Inventory,
    CraftingTable,
    Furnace,
    BlastFurnace,
    Smoker,
    EnchantingTable,
    Anvil,
}

impl Station {
    pub(crate) fn of_block(name: &str) -> Option<Self> {
        match name {
            "minecraft:crafting_table" => Some(Self::CraftingTable),
            "minecraft:enchanting_table" => Some(Self::EnchantingTable),
            "minecraft:anvil" | "minecraft:chipped_anvil" | "minecraft:damaged_anvil" => {
                Some(Self::Anvil)
            }
            _ => None,
        }
    }

    pub(crate) const fn first_grid_slot(self) -> u8 {
        match self {
            Self::CraftingTable => CRAFTING_TABLE_START,
            Self::EnchantingTable => ENCHANTING_TABLE_START,
            Self::Anvil => ANVIL_START,
            Self::Inventory | Self::Furnace | Self::BlastFurnace | Self::Smoker => INVENTORY_START,
        }
    }

    const fn grid_container(self, cell: usize) -> Option<u8> {
        match (self, cell) {
            (Self::Inventory | Self::CraftingTable, _) => Some(CONTAINER_CRAFTING_INPUT),
            (Self::EnchantingTable, 0) => Some(CONTAINER_ENCHANTING_INPUT),
            (Self::EnchantingTable, _) => Some(CONTAINER_ENCHANTING_MATERIAL),
            (Self::Anvil, 0) => Some(CONTAINER_ANVIL_INPUT),
            (Self::Anvil, _) => Some(CONTAINER_ANVIL_MATERIAL),
            (Self::Furnace | Self::BlastFurnace | Self::Smoker, _) => None,
        }
    }

    pub(crate) fn grid_cell(self, container: u8, slot: u8) -> Option<usize> {
        let cell = usize::from(slot.checked_sub(self.first_grid_slot())?);
        let is_own = cell < self.grid_slots() && self.grid_container(cell) == Some(container);
        is_own.then_some(cell)
    }

    #[must_use]
    pub fn grid_slot(self, cell: u8, stack_id: i32) -> Option<SlotRef> {
        let is_known = usize::from(cell) < self.grid_slots();
        let container = self.grid_container(cell.into()).filter(|_| is_known)?;
        Some(SlotRef {
            container,
            dynamic_id: None,
            slot: self.first_grid_slot() + cell,
            stack_id,
        })
    }

    pub(crate) const fn grid_slots(self) -> usize {
        match self {
            Self::Inventory => INVENTORY_GRID_SLOTS,
            Self::CraftingTable => GRID_SLOTS,
            Self::EnchantingTable | Self::Anvil => PAIR_SLOTS,
            Self::Furnace | Self::BlastFurnace | Self::Smoker => 0,
        }
    }

    pub(crate) const fn is_furnace(self) -> bool {
        matches!(self, Self::Furnace | Self::BlastFurnace | Self::Smoker)
    }

    pub(crate) const fn furnace_slot(self, container: u8) -> Option<usize> {
        match (self, container) {
            (Self::Furnace, CONTAINER_FURNACE_INGREDIENT)
            | (Self::BlastFurnace, CONTAINER_BLAST_FURNACE_INGREDIENT)
            | (Self::Smoker, CONTAINER_SMOKER_INGREDIENT) => Some(INGREDIENT_SLOT),
            (Self::Furnace | Self::BlastFurnace | Self::Smoker, CONTAINER_FURNACE_FUEL) => {
                Some(FUEL_SLOT)
            }
            (Self::Furnace | Self::BlastFurnace | Self::Smoker, CONTAINER_FURNACE_RESULT) => {
                Some(RESULT_SLOT)
            }
            _ => None,
        }
    }

    pub(crate) const fn window_type(self) -> u8 {
        match self {
            Self::Inventory => CONTAINER_TYPE_INVENTORY,
            Self::CraftingTable => CONTAINER_TYPE_CRAFTING_TABLE,
            Self::Furnace => CONTAINER_TYPE_FURNACE,
            Self::BlastFurnace => CONTAINER_TYPE_BLAST_FURNACE,
            Self::Smoker => CONTAINER_TYPE_SMOKER,
            Self::EnchantingTable => CONTAINER_TYPE_ENCHANTING_TABLE,
            Self::Anvil => CONTAINER_TYPE_ANVIL,
        }
    }

    pub(crate) const fn recipe_block(self) -> &'static str {
        match self {
            Self::Inventory | Self::CraftingTable => "crafting_table",
            Self::Furnace => "furnace",
            Self::BlastFurnace => "blast_furnace",
            Self::Smoker => "smoker",
            Self::EnchantingTable => "enchanting_table",
            Self::Anvil => "anvil",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Craft {
    Recipe { id: u32, times: u8 },
    Auto { id: u32, times: u8 },
    Enchant { offer: usize },
    Combine { name: Option<String> },
}

impl Craft {
    pub(crate) const fn recipe(&self) -> Option<u32> {
        match self {
            Self::Recipe { id, .. } | Self::Auto { id, .. } => Some(*id),
            Self::Enchant { .. } | Self::Combine { .. } => None,
        }
    }

    pub(crate) const fn times(&self) -> u8 {
        match self {
            Self::Recipe { times, .. } | Self::Auto { times, .. } => *times,
            Self::Enchant { .. } | Self::Combine { .. } => 1,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Crafted {
    pub consumed: Vec<(usize, u8)>,
    pub results: Vec<ItemStack>,
    pub levels: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Craftwork {
    pub station: Station,
    pub position: Option<[i32; 3]>,
    pub results: Vec<ItemStack>,
    pub levels: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnchantOffer {
    pub levels: u8,
    pub enchantments: Vec<(Enchantment, u8)>,
    pub name: String,
}

pub const MAX_ENCHANT_OFFERS: usize = 3;
const FIRST_OFFER_ID: u32 = 100_000;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Offers {
    stack_id: i32,
    first: u32,
    count: usize,
}

impl Offers {
    pub(crate) fn renewed(self, stack_id: i32, count: usize) -> Self {
        let used = u32::try_from(self.count).unwrap_or(u32::MAX);
        Self {
            stack_id,
            first: self
                .first
                .checked_add(used)
                .filter(|next| (FIRST_OFFER_ID..u32::MAX / 2).contains(next))
                .unwrap_or(FIRST_OFFER_ID),
            count,
        }
    }

    pub(crate) fn ids(self) -> impl Iterator<Item = u32> {
        (self.first..).take(self.count)
    }

    fn chosen(self, id: u32, stack_id: i32) -> Option<usize> {
        let offer = usize::try_from(id.checked_sub(self.first)?).ok()?;
        (stack_id == self.stack_id && offer < self.count).then_some(offer)
    }
}

pub(crate) trait Bench {
    fn station(&self) -> Option<Station> {
        None
    }

    fn offer(&self, _id: u32, _stack_id: i32) -> Option<usize> {
        None
    }

    fn craft(&mut self, _craft: &Craft, _inputs: &[ItemStack]) -> Option<Crafted> {
        None
    }
}

pub(crate) struct NoBench;

impl Bench for NoBench {}

pub(crate) struct PlayerBench<'a> {
    pub(crate) session: &'a PlaySession,
    pub(crate) around: &'a mut dyn Surroundings,
    pub(crate) station: Option<Station>,
    pub(crate) offers: Offers,
    pub(crate) work: Option<Craftwork>,
}

impl PlayerBench<'_> {
    pub(crate) fn allows_drops(&mut self, world: &World, stacks: &[ItemStack]) -> bool {
        let mut stacks = stacks.iter();
        stacks.all(|stack| {
            self.around
                .allows(self.session, world, Attempt::Drop(stack))
        })
    }
}

impl Bench for PlayerBench<'_> {
    fn station(&self) -> Option<Station> {
        self.station
    }

    fn offer(&self, id: u32, stack_id: i32) -> Option<usize> {
        self.offers.chosen(id, stack_id)
    }

    fn craft(&mut self, craft: &Craft, inputs: &[ItemStack]) -> Option<Crafted> {
        let station = self.station?;
        let crafted = self
            .around
            .craft(self.session, station, craft, inputs)
            .filter(|crafted| crafted.levels <= self.session.experience().level)?;
        self.work = Some(Craftwork {
            station,
            position: self.session.open_container(),
            results: crafted.results.clone(),
            levels: crafted.levels,
        });
        Some(crafted)
    }
}

pub(crate) type OpenStations = BTreeMap<Station, usize>;
