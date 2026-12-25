use std::collections::{BTreeMap, BTreeSet};

use xo_nbt::NbtTag;
use xo_protocol::{ContainerSetData, ItemStack};
use xo_world::World;

use crate::station::Station;

pub(crate) const FURNACE_SLOTS: usize = 3;
pub(crate) const INGREDIENT_SLOT: usize = 0;
pub(crate) const FUEL_SLOT: usize = 1;
pub(crate) const RESULT_SLOT: usize = 2;
const BURN_LEFT: &str = "BurnTime";
const BURN_TOTAL: &str = "BurnDuration";
const COOKED: &str = "CookTime";
const COOKED_KEY: i32 = 0;
const BURN_LEFT_KEY: i32 = 1;
const BURN_TOTAL_KEY: i32 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Furnace {
    pub station: Station,
    pub ingredient: Option<ItemStack>,
    pub fuel: Option<ItemStack>,
    pub result: Option<ItemStack>,
    pub burn_left: u16,
    pub burn_total: u16,
    pub cooked: u16,
    pub is_cooking: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Heat {
    pub(crate) burn_left: u16,
    pub(crate) burn_total: u16,
    pub(crate) cooked: u16,
}

impl Heat {
    pub(crate) fn read(data: &NbtTag) -> Self {
        let ticks = |name| match data.get(name) {
            Some(NbtTag::Short(ticks)) => u16::try_from(*ticks).unwrap_or(0),
            _ => 0,
        };
        Self {
            burn_left: ticks(BURN_LEFT),
            burn_total: ticks(BURN_TOTAL),
            cooked: ticks(COOKED),
        }
    }

    pub(crate) fn write(self, data: NbtTag) -> Option<NbtTag> {
        let NbtTag::Compound(mut fields) = data else {
            return None;
        };
        for (name, ticks) in [
            (BURN_LEFT, self.burn_left),
            (BURN_TOTAL, self.burn_total),
            (COOKED, self.cooked),
        ] {
            let ticks = NbtTag::Short(i16::try_from(ticks).ok()?);
            fields.insert(name.to_owned(), ticks);
        }
        Some(NbtTag::Compound(fields))
    }

    fn after(self, ticks: u64, is_cooking: bool) -> Self {
        let burnt = u16::try_from(ticks).unwrap_or(u16::MAX).min(self.burn_left);
        Self {
            burn_left: self.burn_left - burnt,
            cooked: match is_cooking {
                true => self.cooked.saturating_add(burnt),
                false => self.cooked,
            },
            ..self
        }
    }

    pub(crate) fn shown_since(self, last: Option<Self>, window: u8) -> Vec<ContainerSetData> {
        let values = |heat: Self| {
            [
                (COOKED_KEY, heat.cooked),
                (BURN_LEFT_KEY, heat.burn_left),
                (BURN_TOTAL_KEY, heat.burn_total),
            ]
        };
        let last = last.map(values);
        let changed = values(self)
            .into_iter()
            .filter(|value| last.is_none_or(|last| !last.contains(value)));
        changed
            .map(|(key, value)| ContainerSetData {
                window,
                key,
                value: value.into(),
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug)]
struct Burning {
    since: u64,
    is_cooking: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Fires {
    burning: BTreeMap<[i32; 3], Burning>,
    paused: BTreeSet<[i32; 3]>,
}

impl Fires {
    pub(crate) fn light(&mut self, position: [i32; 3], now: u64, is_cooking: bool) {
        let burning = Burning {
            since: now,
            is_cooking,
        };
        self.burning.insert(position, burning);
    }

    pub(crate) fn put_out(&mut self, position: [i32; 3]) {
        self.burning.remove(&position);
        self.paused.remove(&position);
    }

    pub(crate) fn heat(&self, position: [i32; 3], stored: Heat, now: u64) -> (Heat, bool) {
        match self.burning.get(&position) {
            Some(burning) => {
                let ticks = now.saturating_sub(burning.since);
                (stored.after(ticks, burning.is_cooking), burning.is_cooking)
            }
            None => (stored, false),
        }
    }

    pub(crate) fn store(&mut self, world: &mut World, now: u64) {
        let positions: Vec<[i32; 3]> = self.burning.keys().copied().collect();
        for position in positions {
            self.store_one(world, position, now);
        }
    }

    fn store_one(&mut self, world: &mut World, position: [i32; 3], now: u64) {
        let Some(data) = world.block_data(position) else {
            self.burning.remove(&position);
            return;
        };
        let (heat, is_cooking) = self.heat(position, Heat::read(data), now);
        let stored = heat.write((**data).clone());
        if stored.is_some_and(|stored| world.set_block_data(position, stored).is_ok()) {
            self.light(position, now, is_cooking);
        }
    }

    pub(crate) fn pause(
        &mut self,
        world: &mut World,
        now: u64,
        is_used: impl Fn([i32; 3]) -> bool,
    ) -> Vec<[i32; 3]> {
        let unused = self.burning.keys().copied();
        let unused: Vec<[i32; 3]> = unused.filter(|position| !is_used(*position)).collect();
        for position in unused {
            self.store_one(world, position, now);
            self.burning.remove(&position);
            self.paused.insert(position);
        }
        self.paused
            .extract_if(.., |position| is_used(*position))
            .collect()
    }

    pub(crate) fn is_paused(&self, position: [i32; 3]) -> bool {
        self.paused.contains(&position)
    }

    pub(crate) fn resume(&mut self, position: [i32; 3]) {
        self.paused.remove(&position);
    }

    pub(crate) fn forget(&mut self, is_unloaded: impl Fn([i32; 3]) -> bool) {
        self.burning.retain(|position, _| !is_unloaded(*position));
        self.paused.retain(|position| !is_unloaded(*position));
    }
}
