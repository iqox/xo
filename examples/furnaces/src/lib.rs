#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use xo_server::api::{
    Control, Furnace, Ingredient, ItemStack, KnownIngredient, Module, PlaySession, PlayerId,
    Product, Recipe, Setup, SetupError, Sound, Station,
};

const SMELTING: &str = include_str!("../data/smelting.txt");
const FUELS: &str = include_str!("../data/fuels.txt");
const EXPERIENCE: &str = include_str!("../data/experience.txt");
const COOK_TICKS: u16 = 200;
const FAST_COOK_TICKS: u16 = 100;
const STATIONS: [Station; 3] = [Station::Furnace, Station::BlastFurnace, Station::Smoker];

#[derive(Debug)]
struct Smelting {
    data: Option<u32>,
    result: ItemStack,
    most: u16,
}

#[derive(Debug, Default)]
pub struct Furnaces {
    smelting: BTreeMap<(Station, i32), Vec<Smelting>>,
    fuels: BTreeMap<i32, u16>,
    experience: BTreeMap<i32, f64>,
    lava_bucket: Option<ItemStack>,
    bucket: Option<ItemStack>,
}

#[must_use]
pub fn module() -> Furnaces {
    Furnaces::default()
}

impl Module for Furnaces {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        let recipes = SMELTING.lines().map(|line| {
            read_smelting(line).ok_or_else(|| format!("this recipe cannot be read: {line}").into())
        });
        setup.recipes(recipes.collect::<Result<Vec<Recipe>, SetupError>>()?);
        Ok(())
    }

    fn started(&mut self, level: &mut Control<'_, Self>) {
        for (_, recipe) in level.recipes().iter() {
            let ingredient = recipe.ingredients.first().and_then(Option::as_ref);
            if let Some(KnownIngredient::Item { network_id, data }) = ingredient
                && let [result] = recipe.results.as_slice()
                && STATIONS.contains(&recipe.station)
            {
                let known = self.smelting.entry((recipe.station, *network_id));
                known.or_default().push(Smelting {
                    data: *data,
                    most: level.max_stack(result),
                    result: result.clone(),
                });
            }
        }
        for line in FUELS.lines() {
            if let Some((name, ticks)) = line.split_once(' ')
                && let (Some(item), Ok(ticks)) = (level.item(name, 1), ticks.parse())
            {
                self.fuels.insert(item.network_id, ticks);
            }
        }
        for line in EXPERIENCE.lines() {
            if let Some((name, points)) = line.split_once(' ')
                && let (Some(item), Ok(points)) = (level.item(name, 1), points.parse())
            {
                self.experience.insert(item.network_id, points);
            }
        }
        self.lava_bucket = level.item("lava_bucket", 1);
        self.bucket = level.item("bucket", 1);
        level.open_stations(&STATIONS);
    }

    fn settled(&mut self, level: &mut Control<'_, Self>, changed: &[[i32; 3]]) {
        for position in changed {
            if level.furnace(*position).is_some() {
                level.schedule(*position, 1);
            }
        }
    }

    fn due(&mut self, level: &mut Control<'_, Self>, position: [i32; 3]) {
        let Some(mut furnace) = level.furnace(position) else {
            return;
        };
        let next = self.work(&mut furnace);
        if level.set_furnace(position, furnace)
            && let Some(ticks) = next
        {
            level.schedule(position, ticks.into());
        }
    }

    fn collected(
        &mut self,
        level: &mut Control<'_, Self>,
        id: PlayerId,
        _position: [i32; 3],
        stack: &ItemStack,
    ) {
        let each = self.experience.get(&stack.network_id).copied();
        let points = whole_points(each.unwrap_or(0.0) * f64::from(stack.count), level.roll());
        if points > 0
            && let Some(mut player) = level.player(id)
            && let Some(experience) = player.session().map(PlaySession::experience)
        {
            player.set_experience(experience.plus(points));
            player.play_sound(&Sound::new("random.orb"));
        }
    }
}

impl Furnaces {
    fn work(&self, furnace: &mut Furnace) -> Option<u16> {
        let cook_ticks = match furnace.station {
            Station::Furnace => COOK_TICKS,
            _ => FAST_COOK_TICKS,
        };
        if furnace.cooked >= cook_ticks
            && let Some(made) = self.result_with_room(furnace)
        {
            furnace.ingredient = furnace.ingredient.take().and_then(without_one);
            furnace.result = Some(made);
            furnace.cooked = 0;
        }
        let can_cook = self.result_with_room(furnace).is_some();
        if can_cook && furnace.burn_left == 0 {
            self.add_fuel(furnace, cook_ticks);
        }
        furnace.is_cooking = can_cook && furnace.burn_left > 0;
        if !furnace.is_cooking {
            furnace.cooked = 0;
        }
        let until_done = match furnace.is_cooking {
            true => cook_ticks.saturating_sub(furnace.cooked).max(1),
            false => u16::MAX,
        };
        (furnace.burn_left > 0).then(|| furnace.burn_left.min(until_done))
    }

    fn result_with_room(&self, furnace: &Furnace) -> Option<ItemStack> {
        let ingredient = furnace.ingredient.as_ref()?;
        let known = self
            .smelting
            .get(&(furnace.station, ingredient.network_id))?;
        let is_same = |data: Option<u32>| data.is_none_or(|data| data == ingredient.metadata);
        let smelting = known.iter().find(|smelting| is_same(smelting.data))?;
        let made = &smelting.result;
        let Some(held) = &furnace.result else {
            return Some(made.clone());
        };
        let joined = ItemStack {
            count: held.count + made.count,
            ..made.clone()
        };
        let is_stackable = ItemStack {
            count: joined.count,
            ..held.clone()
        } == joined;
        (is_stackable && joined.count <= smelting.most).then_some(joined)
    }

    fn add_fuel(&self, furnace: &mut Furnace, cook_ticks: u16) {
        let Some(fuel) = furnace.fuel.take() else {
            return;
        };
        let Some(ticks) = self.fuels.get(&fuel.network_id) else {
            furnace.fuel = Some(fuel);
            return;
        };
        furnace.burn_left = ticks / (COOK_TICKS / cook_ticks);
        furnace.burn_total = furnace.burn_left;
        let is_lava = self
            .lava_bucket
            .as_ref()
            .is_some_and(|lava| lava.network_id == fuel.network_id);
        furnace.fuel = match is_lava {
            true => self.bucket.clone(),
            false => without_one(fuel),
        };
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn whole_points(points: f64, roll: f64) -> u32 {
    points.floor() as u32 + u32::from(roll < points.fract())
}

fn without_one(stack: ItemStack) -> Option<ItemStack> {
    let count = stack.count.checked_sub(1).filter(|count| *count > 0)?;
    Some(ItemStack { count, ..stack })
}

fn read_smelting(line: &str) -> Option<Recipe> {
    let (needed, made) = line.split_once(" > ")?;
    let mut words = needed.split(' ');
    let station = match words.next()? {
        "furnace" => Station::Furnace,
        "blast_furnace" => Station::BlastFurnace,
        "smoker" => Station::Smoker,
        _ => return None,
    };
    let name = words.next()?.to_owned();
    let ingredient = words.next()?;
    let (item, data) = match ingredient.split_once('=') {
        Some((item, data)) => (item, Some(data.parse().ok()?)),
        None => (ingredient, None),
    };
    let (result, count) = made.split_once('*')?;
    Some(Recipe::Smelting {
        name,
        station,
        ingredient: Ingredient::Item {
            name: format!("minecraft:{item}"),
            data,
        },
        result: Product::new(format!("minecraft:{result}"), count.parse().ok()?),
    })
}
