#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::VecDeque;

use xo_server::api::{BlockSet, Click, Control, GameMode, Level, Module, PlayerId, Zone};

const WATER_NAMES: [&str; 2] = ["minecraft:water", "minecraft:flowing_water"];
const LAVA_NAMES: [&str; 2] = ["minecraft:lava", "minecraft:flowing_lava"];
const LIQUID_DEPTH: &str = "liquid_depth";
const UPPER_HALF: &str = "upper_block_bit";
const WATER_DELAY: u32 = 5;
const LAVA_DELAY: u32 = 30;
const WATER_STEP: i32 = 1;
const LAVA_STEP: i32 = 2;
const MAX_SPREAD_DEPTH: i32 = 7;
const FALLING_DEPTH: i32 = 8;
const MAX_HOLE_DISTANCE: u8 = 4;
const MAX_BFS_NODES: usize = 45;
const MAX_COLLAPSE: i32 = 64;
const MIN_HEIGHT: i32 = -64;
const MAX_HEIGHT: i32 = 319;
const SURVIVAL_REACH: f32 = 7.0;
const CREATIVE_REACH: f32 = 12.0;
const AIM_STEP: f32 = 0.1;

const DOWN: [i32; 3] = [0, -1, 0];
const UP: [i32; 3] = [0, 1, 0];
const HORIZ: [[i32; 3]; 4] = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]];
const AROUND: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [1, 0, 0],
    [-1, 0, 0],
    [0, 0, 1],
    [0, 0, -1],
];

#[derive(Clone, Copy, Eq, PartialEq)]
enum Kind {
    Water,
    Lava,
}

impl Kind {
    const fn delay(self) -> u32 {
        match self {
            Self::Water => WATER_DELAY,
            Self::Lava => LAVA_DELAY,
        }
    }

    const fn step(self) -> i32 {
        match self {
            Self::Water => WATER_STEP,
            Self::Lava => LAVA_STEP,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Sample {
    kind: Kind,
    depth: i32,
    second_layer: bool,
}

#[derive(Default)]
pub struct Liquids {
    water: BlockSet,
    lava: BlockSet,
    water_depths: [Option<u32>; 16],
    lava_depths: [Option<u32>; 16],
    obsidian: Option<u32>,
    cobblestone: Option<u32>,
    stone: Option<u32>,
}

#[must_use]
pub fn module() -> Liquids {
    Liquids::default()
}

impl Module for Liquids {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        self.water = level.blocks_named(|name| WATER_NAMES.contains(&name));
        self.lava = level.blocks_named(|name| LAVA_NAMES.contains(&name));
        self.water_depths = depths(level, "water", "flowing_water");
        self.lava_depths = depths(level, "lava", "flowing_lava");
        self.obsidian = level.block("obsidian");
        self.cobblestone = level.block("cobblestone");
        self.stone = level.block("stone");
    }

    fn settled(&mut self, level: &mut Control<'_, Self>, changed: &[[i32; 3]]) {
        for position in changed {
            let neighbors = AROUND.map(|side| beside(*position, side));
            for place in std::iter::once(*position).chain(neighbors) {
                if let Some(sample) = self.sample(level, place)
                    && self.needs_update(level, place, sample)
                {
                    level.schedule(place, sample.kind.delay());
                }
            }
        }
    }

    fn due(&mut self, level: &mut Control<'_, Self>, position: [i32; 3]) {
        let Some(mut sample) = self.sample(level, position) else {
            self.wake_liquid_neighbors(level, position);
            return;
        };
        if sample.kind == Kind::Lava && self.harden_if_wet(level, position, sample.depth) {
            return;
        }
        if sample.depth > 0 {
            let Some(updated) = self.update_flowing(level, position, sample) else {
                return;
            };
            sample.depth = updated;
        }
        if self.fall_first(level, position, sample) {
            return;
        }
        self.spread_horizontal(level, position, sample);
    }

    fn clicked(&mut self, level: &mut Control<'_, Self>, id: PlayerId, click: Click) {
        let shared: &Level = level;
        let held = shared
            .player(id)
            .and_then(|session| session.inventory().held());
        let Some(held_name) = held
            .and_then(|held| level.item_name(held))
            .map(str::to_owned)
        else {
            return;
        };
        match held_name.as_str() {
            "minecraft:water_bucket" => self.place_bucket(level, id, click, Kind::Water),
            "minecraft:lava_bucket" => self.place_bucket(level, id, click, Kind::Lava),
            "minecraft:bucket" => self.scoop_bucket(level, id, click),
            _ => {}
        }
    }
}

impl Liquids {
    fn wake_liquid_neighbors(&self, level: &mut Control<'_, Self>, position: [i32; 3]) {
        for side in std::iter::once(UP).chain(HORIZ) {
            let neighbor = beside(position, side);
            if let Some(sample) = self.sample(level, neighbor)
                && self.needs_update(level, neighbor, sample)
            {
                level.schedule(neighbor, sample.kind.delay());
            }
        }
    }

    fn harden_if_wet(&self, level: &mut Control<'_, Self>, position: [i32; 3], depth: i32) -> bool {
        let touches_water = std::iter::once(UP)
            .chain(HORIZ)
            .any(|side| self.is_water_at(level, beside(position, side)));
        if !touches_water {
            return false;
        }
        if let Some(rock) = self.lava_hardened(depth)
            && level.may_edit(Zone::between(position, position))
        {
            let _ = level.set_block(position, rock);
        }
        true
    }

    fn update_flowing(
        &self,
        level: &mut Control<'_, Self>,
        position: [i32; 3],
        sample: Sample,
    ) -> Option<i32> {
        let below = beside(position, DOWN);
        if sample.kind == Kind::Water
            && !self.can_fall_through(level, Kind::Water, below)
            && self.is_between_sources(level, position)
        {
            let source = self.liquid_block(Kind::Water, 0)?;
            return self
                .write_liquid(level, position, sample.second_layer, source)
                .then_some(0);
        }
        let expected = self.expected_depth(level, position, sample.kind);
        match expected {
            None => {
                self.drain_or_clear(level, position, sample.second_layer);
                None
            }
            Some(next) if next != sample.depth => {
                let block = self.liquid_block(sample.kind, next)?;
                if !self.write_liquid(level, position, sample.second_layer, block) {
                    return None;
                }
                let stronger =
                    next == FALLING_DEPTH || effective_depth(next) < effective_depth(sample.depth);
                stronger.then_some(next)
            }
            Some(next) => Some(next),
        }
    }

    fn is_between_sources(&self, level: &Level, position: [i32; 3]) -> bool {
        let beside = HORIZ.map(|side| self.sample(level, beside(position, side)));
        let sources = beside.into_iter().flatten();
        let sources = sources.filter(|other| other.kind == Kind::Water && other.depth == 0);
        sources.count() >= 2
    }

    fn expected_depth(&self, level: &Level, position: [i32; 3], kind: Kind) -> Option<i32> {
        let above = beside(position, UP);
        if self.sample(level, above).is_some_and(|s| s.kind == kind) {
            return Some(FALLING_DEPTH);
        }
        let mut best: Option<i32> = None;
        for side in HORIZ {
            let neighbor = beside(position, side);
            let Some(other) = self.sample(level, neighbor).filter(|s| s.kind == kind) else {
                continue;
            };
            if self.can_fall_through(level, kind, beside(neighbor, DOWN)) {
                continue;
            }
            let candidate = effective_depth(other.depth) + kind.step();
            if candidate <= MAX_SPREAD_DEPTH {
                best = Some(best.map_or(candidate, |prev| prev.min(candidate)));
            }
        }
        best
    }

    fn fall_first(
        &self,
        level: &mut Control<'_, Self>,
        position: [i32; 3],
        sample: Sample,
    ) -> bool {
        let below = beside(position, DOWN);
        if !in_bounds(below) || !is_loaded(level, below) {
            return false;
        }
        if let Some(below_sample) = self.sample(level, below) {
            if below_sample.kind == sample.kind {
                if below_sample.depth == 0 {
                    return false;
                }
                if below_sample.depth != FALLING_DEPTH
                    && let Some(falling) = self.liquid_block(sample.kind, FALLING_DEPTH)
                    && self.write_liquid(level, below, below_sample.second_layer, falling)
                {
                    self.wake_flowing_horiz(level, position, sample.kind);
                }
                return true;
            }
            if below_sample.second_layer {
                return false;
            }
            if level.may_edit(Zone::between(below, below)) {
                let rock = match sample.kind {
                    Kind::Water => self.lava_hardened(below_sample.depth),
                    Kind::Lava => self.stone,
                };
                if let Some(rock) = rock {
                    let _ = level.set_block(below, rock);
                }
            }
            return true;
        }
        let Some(existing) = level.world().block(below) else {
            return false;
        };
        if !self.can_enter(level, existing) {
            return false;
        }
        if level.may_edit(Zone::between(below, below))
            && let Some(falling) = self.liquid_block(sample.kind, FALLING_DEPTH)
            && self.replace_and_wash(level, &[(below, falling)])
        {
            self.wake_flowing_horiz(level, position, sample.kind);
        }
        true
    }

    fn wake_flowing_horiz(&self, level: &mut Control<'_, Self>, position: [i32; 3], kind: Kind) {
        for side in HORIZ {
            let neighbor = beside(position, side);
            if self
                .sample(level, neighbor)
                .is_some_and(|other| other.kind == kind && other.depth > 0)
            {
                level.schedule(neighbor, kind.delay());
            }
        }
    }

    fn spread_horizontal(&self, level: &mut Control<'_, Self>, position: [i32; 3], sample: Sample) {
        let next_depth = effective_depth(sample.depth) + sample.kind.step();
        if next_depth > MAX_SPREAD_DEPTH {
            return;
        }
        let mut open = [false; 4];
        let mut costs = [None; 4];
        for (index, side) in HORIZ.into_iter().enumerate() {
            let target = beside(position, side);
            if !in_bounds(target) {
                continue;
            }
            if !is_loaded(level, target) {
                level.schedule(target, sample.kind.delay());
                continue;
            }
            open[index] = self.can_spread_to(level, sample.kind, target, next_depth);
            if self.can_pass_in_bfs(level, sample.kind, target) {
                costs[index] = self.hole_distance(level, sample.kind, position, target);
            }
        }
        let best = costs.into_iter().flatten().min();
        let mut changes = Vec::new();
        let mut waterlogged_updates = Vec::new();
        for (index, side) in HORIZ.into_iter().enumerate() {
            if !open[index] || best.is_some_and(|min| costs[index] != Some(min)) {
                continue;
            }
            let target = beside(position, side);
            if !level.may_edit(Zone::between(target, target)) {
                continue;
            }
            if let Some(target_sample) = self.sample(level, target) {
                if target_sample.kind != sample.kind {
                    if !target_sample.second_layer
                        && sample.kind == Kind::Water
                        && let Some(rock) = self.lava_hardened(target_sample.depth)
                    {
                        changes.push((target, rock));
                    }
                    continue;
                }
                if let Some(block) = self.liquid_block(sample.kind, next_depth) {
                    if target_sample.second_layer {
                        waterlogged_updates.push((target, block));
                    } else {
                        changes.push((target, block));
                    }
                }
                continue;
            }
            let is_new_source = sample.kind == Kind::Water
                && self.is_between_sources(level, target)
                && !self.can_fall_through(level, sample.kind, beside(target, DOWN));
            let depth = if is_new_source { 0 } else { next_depth };
            if let Some(block) = self.liquid_block(sample.kind, depth) {
                changes.push((target, block));
            }
        }
        if !changes.is_empty() {
            self.replace_and_wash(level, &changes);
        }
        for (target, block) in waterlogged_updates {
            let _ = level.set_second_layer(target, block);
        }
    }

    fn hole_distance(
        &self,
        level: &mut Control<'_, Self>,
        kind: Kind,
        origin: [i32; 3],
        first: [i32; 3],
    ) -> Option<u8> {
        let mut queue = VecDeque::with_capacity(MAX_BFS_NODES);
        let mut visited = Vec::with_capacity(MAX_BFS_NODES);
        queue.push_back((first, 1_u8));
        visited.push(origin);
        visited.push(first);
        while let Some((place, distance)) = queue.pop_front() {
            if self.can_fall_through(level, kind, beside(place, DOWN)) {
                return Some(distance);
            }
            if distance >= MAX_HOLE_DISTANCE {
                continue;
            }
            for side in HORIZ {
                let next = beside(place, side);
                if visited.len() >= MAX_BFS_NODES || visited.contains(&next) {
                    continue;
                }
                if self.can_pass_in_bfs(level, kind, next) {
                    visited.push(next);
                    queue.push_back((next, distance + 1));
                }
            }
        }
        None
    }

    fn can_pass_in_bfs(
        &self,
        level: &mut Control<'_, Self>,
        kind: Kind,
        position: [i32; 3],
    ) -> bool {
        if !in_bounds(position) || !is_loaded(level, position) {
            return false;
        }
        if let Some(sample) = self.sample(level, position) {
            return sample.kind == kind && sample.depth > 0;
        }
        let Some(block) = level.world().block(position) else {
            return false;
        };
        self.can_enter(level, block) && level.may_edit(Zone::between(position, position))
    }

    fn needs_update(
        &self,
        level: &mut Control<'_, Self>,
        position: [i32; 3],
        sample: Sample,
    ) -> bool {
        if sample.depth > 0 {
            return true;
        }
        let below = beside(position, DOWN);
        if in_bounds(below)
            && is_loaded(level, below)
            && self.can_fall_through(level, sample.kind, below)
            && level.may_edit(Zone::between(below, below))
        {
            return true;
        }
        if sample.kind == Kind::Lava && self.is_water_at(level, beside(position, UP)) {
            return level.may_edit(Zone::between(position, position));
        }
        let next_depth = sample.kind.step();
        for side in HORIZ {
            let neighbor = beside(position, side);
            if !in_bounds(neighbor) {
                continue;
            }
            if !is_loaded(level, neighbor) {
                return true;
            }
            if let Some(other) = self.sample(level, neighbor) {
                if other.kind != sample.kind {
                    let can_react = match sample.kind {
                        Kind::Lava => level.may_edit(Zone::between(position, position)),
                        Kind::Water => {
                            !other.second_layer && level.may_edit(Zone::between(neighbor, neighbor))
                        }
                    };
                    if can_react {
                        return true;
                    }
                    continue;
                }
                if other.depth > next_depth
                    && other.depth < FALLING_DEPTH
                    && level.may_edit(Zone::between(neighbor, neighbor))
                {
                    return true;
                }
                continue;
            }
            if let Some(block) = level.world().block(neighbor)
                && self.can_enter(level, block)
                && level.may_edit(Zone::between(neighbor, neighbor))
            {
                return true;
            }
        }
        false
    }

    fn replace_and_wash(&self, level: &mut Control<'_, Self>, changes: &[([i32; 3], u32)]) -> bool {
        let mut washed = Vec::new();
        for &(position, _) in changes {
            if let Some(old) = level.world().block(position)
                && self.is_washable(level, old)
            {
                washed.push((position, old));
            }
        }
        if level.set_blocks(changes).is_err() {
            return false;
        }
        for (position, old) in washed {
            let is_upper = level.block_property(old, UPPER_HALF) == Some(1);
            if !is_upper {
                for stack in level.block_drops(old) {
                    let _ = level.drop_item(position, stack);
                }
            } else {
                let below = beside(position, DOWN);
                let air = level.world().air();
                if let Some(lower) = level.world().block(below).filter(|block| *block != air)
                    && !self.is_liquid(lower)
                    && !level.is_supported(below)
                    && level.may_edit(Zone::between(below, below))
                    && level.set_block(below, air).is_ok()
                {
                    for stack in level.block_drops(lower) {
                        let _ = level.drop_item(below, stack);
                    }
                }
            }
            self.collapse_above(level, position);
        }
        true
    }

    fn collapse_above(&self, level: &mut Control<'_, Self>, start: [i32; 3]) {
        let air = level.world().air();
        for step in 1..=MAX_COLLAPSE {
            let above = [start[0], start[1].saturating_add(step), start[2]];
            let Some(block) = level.world().block(above).filter(|block| *block != air) else {
                break;
            };
            if self.is_liquid(block)
                || level.is_supported(above)
                || !level.may_edit(Zone::between(above, above))
            {
                break;
            }
            let is_upper = level.block_property(block, UPPER_HALF) == Some(1);
            if level.set_block(above, air).is_err() {
                break;
            }
            if !is_upper {
                for stack in level.block_drops(block) {
                    let _ = level.drop_item(above, stack);
                }
            }
        }
    }

    fn write_liquid(
        &self,
        level: &mut Control<'_, Self>,
        position: [i32; 3],
        second_layer: bool,
        block: u32,
    ) -> bool {
        if !level.may_edit(Zone::between(position, position)) {
            return false;
        }
        if second_layer {
            level.set_second_layer(position, block).is_ok()
        } else {
            level.set_block(position, block).is_ok()
        }
    }

    fn drain_or_clear(
        &self,
        level: &mut Control<'_, Self>,
        position: [i32; 3],
        second_layer: bool,
    ) {
        if !level.may_edit(Zone::between(position, position)) {
            return;
        }
        let air = level.world().air();
        if second_layer {
            let _ = level.set_second_layer(position, air);
        } else {
            let _ = level.set_block(position, air);
        }
    }

    fn can_spread_to(
        &self,
        level: &Level,
        kind: Kind,
        position: [i32; 3],
        next_depth: i32,
    ) -> bool {
        if let Some(other) = self.sample(level, position) {
            if other.kind != kind {
                return kind == Kind::Water && !other.second_layer;
            }
            return other.depth > next_depth && other.depth < FALLING_DEPTH;
        }
        let Some(block) = level.world().block(position) else {
            return false;
        };
        self.can_enter(level, block)
    }

    fn can_fall_through(&self, level: &Level, kind: Kind, position: [i32; 3]) -> bool {
        if !in_bounds(position) || !is_loaded(level, position) {
            return false;
        }
        if let Some(other) = self.sample(level, position) {
            if other.kind != kind {
                return !other.second_layer;
            }
            return other.depth > 0;
        }
        level
            .world()
            .block(position)
            .is_some_and(|block| self.can_enter(level, block))
    }

    fn can_enter(&self, level: &Level, block: u32) -> bool {
        block == level.world().air() || self.is_washable(level, block)
    }

    fn is_washable(&self, level: &Level, block: u32) -> bool {
        if block == level.world().air() || self.is_liquid(block) || level.is_full_block(block) {
            return false;
        }
        let Some(name) = level.terrain().name_of(block) else {
            return false;
        };
        if name.ends_with("sign")
            || name.ends_with("fence_gate")
            || name.ends_with("banner")
            || name.starts_with("minecraft:light_block_")
            || matches!(
                name,
                "minecraft:seagrass"
                    | "minecraft:kelp"
                    | "minecraft:bubble_column"
                    | "minecraft:sea_pickle"
                    | "minecraft:frog_spawn"
                    | "minecraft:scaffolding"
                    | "minecraft:portal"
                    | "minecraft:end_portal"
                    | "minecraft:end_gateway"
                    | "minecraft:structure_void"
                    | "minecraft:barrier"
            )
            || name.contains("coral")
        {
            return false;
        }
        if !level.has_collision(block) {
            return true;
        }
        name.ends_with("_carpet")
            || name.ends_with("_pressure_plate")
            || name.ends_with("_candle")
            || name.ends_with("candle_cake")
            || name.ends_with("_head")
            || name.ends_with("_skull")
            || matches!(
                name,
                "minecraft:snow_layer"
                    | "minecraft:unpowered_repeater"
                    | "minecraft:powered_repeater"
                    | "minecraft:unpowered_comparator"
                    | "minecraft:powered_comparator"
                    | "minecraft:cake"
                    | "minecraft:candle"
                    | "minecraft:flower_pot"
                    | "minecraft:web"
                    | "minecraft:cocoa"
                    | "minecraft:bamboo_sapling"
                    | "minecraft:skeleton_skull"
                    | "minecraft:wither_skeleton_skull"
                    | "minecraft:turtle_egg"
                    | "minecraft:amethyst_cluster"
                    | "minecraft:small_amethyst_bud"
                    | "minecraft:medium_amethyst_bud"
                    | "minecraft:large_amethyst_bud"
                    | "minecraft:pointed_dripstone"
            )
    }

    fn is_waterloggable(&self, level: &Level, block: u32) -> bool {
        if block == level.world().air()
            || self.is_liquid(block)
            || level.is_full_block(block)
            || self.is_washable(level, block)
        {
            return false;
        }
        let Some(name) = level.terrain().name_of(block) else {
            return false;
        };
        !name.ends_with("banner")
            && !matches!(
                name,
                "minecraft:cactus"
                    | "minecraft:farmland"
                    | "minecraft:soul_sand"
                    | "minecraft:grass_path"
                    | "minecraft:dirt_path"
                    | "minecraft:bed"
                    | "minecraft:piston"
                    | "minecraft:sticky_piston"
                    | "minecraft:piston_arm_collision"
                    | "minecraft:moving_block"
                    | "minecraft:end_portal_frame"
                    | "minecraft:portal"
                    | "minecraft:end_portal"
                    | "minecraft:end_gateway"
                    | "minecraft:structure_void"
                    | "minecraft:barrier"
            )
    }

    fn is_liquid(&self, block: u32) -> bool {
        self.water.contains(block) || self.lava.contains(block)
    }

    fn is_water_at(&self, level: &Level, position: [i32; 3]) -> bool {
        self.sample(level, position)
            .is_some_and(|sample| sample.kind == Kind::Water)
    }

    fn sample(&self, level: &Level, position: [i32; 3]) -> Option<Sample> {
        let block = level.world().block(position)?;
        if self.water.contains(block) {
            return Some(Sample {
                kind: Kind::Water,
                depth: level.block_property(block, LIQUID_DEPTH).unwrap_or(0),
                second_layer: false,
            });
        }
        if self.lava.contains(block) {
            return Some(Sample {
                kind: Kind::Lava,
                depth: level.block_property(block, LIQUID_DEPTH).unwrap_or(0),
                second_layer: false,
            });
        }
        let second = level.world().second_layer(position)?;
        self.water.contains(second).then(|| Sample {
            kind: Kind::Water,
            depth: level.block_property(second, LIQUID_DEPTH).unwrap_or(0),
            second_layer: true,
        })
    }

    fn liquid_block(&self, kind: Kind, depth: i32) -> Option<u32> {
        let index = usize::try_from(depth).ok()?;
        let table = match kind {
            Kind::Water => &self.water_depths,
            Kind::Lava => &self.lava_depths,
        };
        table.get(index).copied().flatten()
    }

    fn lava_hardened(&self, depth: i32) -> Option<u32> {
        if depth == 0 {
            self.obsidian
        } else {
            self.cobblestone
        }
    }

    fn place_bucket(&self, level: &mut Control<'_, Self>, id: PlayerId, click: Click, kind: Kind) {
        let Some(clicked) = click.block else {
            return;
        };
        let Some((mode, slot, sneaking)) = level.player(id).and_then(|player| {
            let session = player.session()?;
            let mode = session.game_mode();
            let editable = matches!(mode, GameMode::Creative | GameMode::Survival);
            (editable && session.is_alive() && session.open_container().is_none()).then(|| {
                (
                    mode,
                    session.inventory().held_slot(),
                    session.pose().sneaking,
                )
            })
        }) else {
            return;
        };
        let air = level.world().air();
        let Some(clicked_block) = level.world().block(clicked) else {
            return;
        };
        if !sneaking
            && level
                .terrain()
                .name_of(clicked_block)
                .is_some_and(is_interactive)
        {
            return;
        }
        let waterlogged_already = |place: [i32; 3]| {
            level
                .world()
                .second_layer(place)
                .is_some_and(|block| self.water.contains(block))
        };
        let (target, waterlog) = if kind == Kind::Water
            && self.is_waterloggable(level, clicked_block)
            && !waterlogged_already(clicked)
        {
            (clicked, true)
        } else if self.can_enter(level, clicked_block) || self.is_liquid(clicked_block) {
            (clicked, false)
        } else {
            let Some(side) = face_offset(click.face) else {
                return;
            };
            let next = beside(clicked, side);
            let Some(next_block) = level.world().block(next) else {
                return;
            };
            if kind == Kind::Water
                && self.is_waterloggable(level, next_block)
                && !waterlogged_already(next)
            {
                (next, true)
            } else if self.can_enter(level, next_block) || self.is_liquid(next_block) {
                (next, false)
            } else {
                return;
            }
        };
        let Some(source) = self.liquid_block(kind, 0) else {
            return;
        };
        if !in_bounds(target) || !is_loaded(level, target) {
            return;
        }
        let allowed = level
            .player(id)
            .is_some_and(|mut player| player.may_place(target, source));
        if !allowed {
            return;
        }
        if waterlog {
            if level.set_second_layer(target, source).is_err() {
                return;
            }
        } else if level.world().block(target) != Some(air) && self.sample(level, target).is_none() {
            if !self.replace_and_wash(level, &[(target, source)]) {
                return;
            }
        } else if level.set_block(target, source).is_err() {
            return;
        }
        if mode == GameMode::Survival {
            let empty = level.item("bucket", 1);
            if let Some(mut player) = level.player(id) {
                player.set_item(usize::from(slot), empty);
            }
        }
    }

    fn scoop_bucket(&self, level: &mut Control<'_, Self>, id: PlayerId, click: Click) {
        let Some((mode, slot, count, sneaking, (eyes, ahead))) =
            level.player(id).and_then(|player| {
                let session = player.session()?;
                let mode = session.game_mode();
                let editable = matches!(mode, GameMode::Creative | GameMode::Survival);
                let count = session.inventory().held().map_or(0, |item| item.count);
                (editable && session.is_alive() && session.open_container().is_none() && count > 0)
                    .then(|| {
                        (
                            mode,
                            session.inventory().held_slot(),
                            count,
                            session.pose().sneaking,
                            session.aim(),
                        )
                    })
            })
        else {
            return;
        };
        let found = match click.block {
            Some(clicked) => {
                if !sneaking && level.terrain().name_at(clicked).is_some_and(is_interactive) {
                    return;
                }
                let direct = self
                    .sample(level, clicked)
                    .filter(|sample| sample.depth == 0)
                    .map(|sample| (clicked, sample));
                direct.or_else(|| {
                    let block = level.world().block(clicked)?;
                    if self.can_enter(level, block) || self.is_liquid(block) {
                        return None;
                    }
                    let target = beside(clicked, face_offset(click.face)?);
                    let sample = self
                        .sample(level, target)
                        .filter(|sample| sample.depth == 0)?;
                    Some((target, sample))
                })
            }
            None => self.aimed_source(level, eyes, ahead, mode),
        };
        let Some((target, sample)) = found else {
            return;
        };
        let allowed = level
            .player(id)
            .is_some_and(|mut player| player.may_break(target));
        if !allowed {
            return;
        }
        let air = level.world().air();
        if sample.second_layer {
            if level.set_second_layer(target, air).is_err() {
                return;
            }
        } else if level.set_block(target, air).is_err() {
            return;
        }
        if mode == GameMode::Survival {
            let bucket = match sample.kind {
                Kind::Water => "water_bucket",
                Kind::Lava => "lava_bucket",
            };
            let rest = (count > 1)
                .then(|| level.item("bucket", count - 1))
                .flatten();
            if let Some(filled) = level.item(bucket, 1)
                && let Some(mut player) = level.player(id)
            {
                if count == 1 {
                    player.set_item(usize::from(slot), Some(filled));
                } else {
                    player.set_item(usize::from(slot), rest);
                    player.give(filled);
                }
            }
        }
    }

    fn aimed_source(
        &self,
        level: &Level,
        eyes: [f32; 3],
        ahead: [f32; 3],
        mode: GameMode,
    ) -> Option<([i32; 3], Sample)> {
        let reach = if mode == GameMode::Creative {
            CREATIVE_REACH
        } else {
            SURVIVAL_REACH
        };
        let mut distance = 0.0;
        let air = level.world().air();
        while distance <= reach {
            let point = std::array::from_fn(|axis| eyes[axis] + ahead[axis] * distance);
            #[allow(clippy::cast_possible_truncation)]
            let position = point.map(|axis| axis.floor() as i32);
            if let Some(sample) = self.sample(level, position) {
                if sample.depth == 0 {
                    return Some((position, sample));
                }
                if sample.second_layer {
                    return None;
                }
            } else {
                let block = level.world().block(position)?;
                if block != air && level.has_collision(block) {
                    return None;
                }
            }
            distance += AIM_STEP;
        }
        None
    }
}

const fn effective_depth(depth: i32) -> i32 {
    if depth >= FALLING_DEPTH { 0 } else { depth }
}

fn is_interactive(name: &str) -> bool {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    name == "lever"
        || name.ends_with("_button")
        || name.ends_with("sign")
        || (!matches!(name, "iron_door" | "iron_trapdoor")
            && (name.ends_with("_door")
                || name.ends_with("trapdoor")
                || name.ends_with("fence_gate")))
}

fn depths(level: &Level, still: &str, flowing: &str) -> [Option<u32>; 16] {
    let base_still = level.block(still);
    let base_flowing = level.block(flowing);
    std::array::from_fn(|depth| {
        let Ok(depth) = i32::try_from(depth) else {
            return None;
        };
        if depth == 0 {
            base_still.and_then(|block| level.with_block_property(block, LIQUID_DEPTH, 0))
        } else {
            base_flowing.and_then(|block| level.with_block_property(block, LIQUID_DEPTH, depth))
        }
    })
}

fn beside(position: [i32; 3], side: [i32; 3]) -> [i32; 3] {
    std::array::from_fn(|axis| position[axis].saturating_add(side[axis]))
}

fn face_offset(face: u8) -> Option<[i32; 3]> {
    match face {
        0 => Some([0, -1, 0]),
        1 => Some([0, 1, 0]),
        2 => Some([0, 0, -1]),
        3 => Some([0, 0, 1]),
        4 => Some([-1, 0, 0]),
        5 => Some([1, 0, 0]),
        _ => None,
    }
}

fn in_bounds([_, y, _]: [i32; 3]) -> bool {
    (MIN_HEIGHT..=MAX_HEIGHT).contains(&y)
}

fn is_loaded(level: &Level, [x, _, z]: [i32; 3]) -> bool {
    level.world().is_loaded([x >> 4, z >> 4])
}
