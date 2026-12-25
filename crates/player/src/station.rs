use std::collections::BTreeMap;

use xo_protocol::{
    CONTAINER_TYPE_CHEST, CONTAINER_TYPE_CRAFTING_TABLE, CONTAINER_TYPE_INVENTORY, ItemStack,
};
use xo_world::World;

use crate::attempt::{Attempt, Surroundings};
use crate::inventory::GRID_SLOTS;
use crate::session::PlaySession;

const INVENTORY_GRID_SLOTS: usize = 4;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[non_exhaustive]
pub enum Station {
    Inventory,
    CraftingTable,
    Furnace,
    BlastFurnace,
    Smoker,
}

impl Station {
    pub(crate) const fn grid_slots(self) -> usize {
        match self {
            Self::Inventory => INVENTORY_GRID_SLOTS,
            Self::CraftingTable => GRID_SLOTS,
            Self::Furnace | Self::BlastFurnace | Self::Smoker => 0,
        }
    }

    pub(crate) const fn window_type(self) -> u8 {
        match self {
            Self::Inventory => CONTAINER_TYPE_INVENTORY,
            Self::CraftingTable => CONTAINER_TYPE_CRAFTING_TABLE,
            Self::Furnace | Self::BlastFurnace | Self::Smoker => CONTAINER_TYPE_CHEST,
        }
    }

    pub(crate) const fn recipe_block(self) -> &'static str {
        match self {
            Self::Inventory | Self::CraftingTable => "crafting_table",
            Self::Furnace => "furnace",
            Self::BlastFurnace => "blast_furnace",
            Self::Smoker => "smoker",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Craft {
    Recipe { id: u32, times: u8 },
    Auto { id: u32, times: u8 },
}

impl Craft {
    pub(crate) const fn recipe(&self) -> u32 {
        match self {
            Self::Recipe { id, .. } | Self::Auto { id, .. } => *id,
        }
    }

    pub(crate) const fn times(&self) -> u8 {
        match self {
            Self::Recipe { times, .. } | Self::Auto { times, .. } => *times,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Crafted {
    pub consumed: Vec<(usize, u8)>,
    pub results: Vec<ItemStack>,
}

pub(crate) trait Bench {
    fn station(&self) -> Option<Station> {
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

    fn craft(&mut self, craft: &Craft, inputs: &[ItemStack]) -> Option<Crafted> {
        let station = self.station?;
        self.around.craft(self.session, station, craft, inputs)
    }
}

pub(crate) type OpenStations = BTreeMap<Station, usize>;
