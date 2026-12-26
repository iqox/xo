use std::collections::{BTreeMap, BTreeSet};

use xo_protocol::{ItemStack, MiningTable};

use crate::dropped_item::{Body, Terrain, block_at, to_wire};
use crate::level::PlayerId;
use crate::projectile::{Target, first_solid};

pub const MAX_BLAST_POWER: f32 = 10.0;

const RAYS_PER_SIDE: i32 = 16;
const RAY_STEP: f64 = 0.3;
const FORCE_LOST_PER_STEP: f32 = 0.225;
const WEAKEST_RAY: f32 = 0.7;
const RAY_VARIATION: f32 = 0.6;
const DAMAGE_PER_POWER: f32 = 8.0;
const SAMPLES: [[f64; 3]; 12] = {
    let mut samples = [[0.0; 3]; 12];
    let (across, up) = ([0.1, 0.9], [0.05, 0.5, 0.95]);
    let mut index = 0;
    while index < 12 {
        samples[index] = [across[index % 2], up[index / 4], across[index / 2 % 2]];
        index += 1;
    }
    samples
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reached {
    pub id: PlayerId,
    pub damage: f32,
    pub push: [f32; 3],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Blast {
    pub broken: Vec<([i32; 3], u32)>,
    pub spilled: Vec<([i32; 3], ItemStack)>,
    pub reached: Vec<Reached>,
}

pub(crate) fn blocks_reached(
    terrain: Terrain<'_>,
    mining: &MiningTable,
    center: [f64; 3],
    power: f32,
    mut seed: u64,
) -> BTreeSet<[i32; 3]> {
    let air = terrain.world.air();
    let mut resistances: BTreeMap<u32, Option<f32>> = BTreeMap::new();
    let mut reached = BTreeSet::new();
    for direction in rays() {
        let mut force = power * (WEAKEST_RAY + RAY_VARIATION * next_chance(&mut seed));
        let mut at = center;
        while force > 0.0 {
            let position = block_at(at);
            let Some(block) = terrain.world.block(position) else {
                break;
            };
            if block != air {
                let resistance = *resistances.entry(block).or_insert_with(|| {
                    let state = terrain.blocks.state(block)?;
                    Some(mining.block(&state.name)?.resistance)
                });
                let Some(resistance) = resistance else {
                    break;
                };
                force -= (resistance + 0.3) * 0.3;
                if force > 0.0 {
                    reached.insert(position);
                }
            }
            at = std::array::from_fn(|axis| at[axis] + direction[axis] * RAY_STEP);
            force -= FORCE_LOST_PER_STEP;
        }
    }
    reached
}

#[allow(clippy::cast_precision_loss)]
pub(crate) fn exposure(terrain: Terrain<'_>, center: [f64; 3], body: Body) -> f64 {
    let Body { low, high } = body;
    let seen = SAMPLES.iter().filter(|sample| {
        let point = std::array::from_fn(|axis| low[axis] + (high[axis] - low[axis]) * sample[axis]);
        is_clear(terrain, center, point)
    });
    seen.count() as f64 / SAMPLES.len() as f64
}

pub(crate) fn players_reached(
    terrain: Terrain<'_>,
    targets: &[Target],
    center: [f64; 3],
    power: f32,
) -> Vec<Reached> {
    let reach = f64::from(power) * 2.0;
    let reached = targets.iter().filter_map(|target| {
        let Body { low, high } = target.body;
        let feet = [(low[0] + high[0]) / 2.0, low[1], (low[2] + high[2]) / 2.0];
        let distance = length(between(center, feet));
        if distance >= reach {
            return None;
        }
        let exposure = exposure(terrain, center, target.body);
        let impact = (1.0 - distance / reach) * exposure;
        if impact <= 0.0 {
            return None;
        }
        let middle = [feet[0], (low[1] + high[1]) / 2.0, feet[2]];
        let away = between(center, middle);
        let far = length(away);
        let direction = if far > 0.0 {
            away.map(|axis| axis / far)
        } else {
            [0.0, 1.0, 0.0]
        };
        let [strength, ..] = to_wire([impact, 0.0, 0.0]);
        Some(Reached {
            id: target.id,
            damage: ((strength * strength + strength) * DAMAGE_PER_POWER * power + 1.0).floor(),
            push: to_wire(direction.map(|axis| axis * impact)),
        })
    });
    reached.collect()
}

fn is_clear(terrain: Terrain<'_>, from: [f64; 3], to: [f64; 3]) -> bool {
    let way = between(from, to);
    let mut parts = 1.0;
    while parts < length(way) {
        parts += 1.0;
    }
    let step = way.map(|axis| axis / parts);
    let mut part = 0.0;
    while part < parts {
        let start = std::array::from_fn(|axis| from[axis] + step[axis] * part);
        if first_solid(terrain, start, step).is_some() {
            return false;
        }
        part += 1.0;
    }
    true
}

fn rays() -> impl Iterator<Item = [f64; 3]> {
    let side = 0..RAYS_PER_SIDE;
    let cells = side.clone().flat_map(move |x| {
        let side = side.clone();
        side.clone()
            .flat_map(move |y| side.clone().map(move |z| [x, y, z]))
    });
    let last = RAYS_PER_SIDE - 1;
    let outer = cells.filter(move |cell| cell.iter().any(|axis| *axis == 0 || *axis == last));
    outer.map(move |cell| {
        let ray = cell.map(|axis| f64::from(axis) / f64::from(last) * 2.0 - 1.0);
        let far = length(ray);
        ray.map(|axis| axis / far)
    })
}

fn between(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|axis| to[axis] - from[axis])
}

fn length([x, y, z]: [f64; 3]) -> f64 {
    x.hypot(y).hypot(z)
}

#[allow(clippy::cast_precision_loss)]
fn next_chance(seed: &mut u64) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 48) as f32 / 65_536.0
}
