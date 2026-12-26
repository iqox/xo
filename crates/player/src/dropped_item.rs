use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_protocol::{
    ACTOR_EVENT_STACK_SIZE, ACTOR_FLAG_HAS_COLLISION, ACTOR_FLAG_HAS_GRAVITY, ActorEvent,
    ActorMetadata, AddItemActor, BlockPalette, CollisionBox, CollisionShapes, GamePacket,
    ItemInstance, ItemStack, METADATA_HEIGHT, METADATA_WIDTH, MOVE_FLAG_ON_GROUND, MetadataValue,
    MoveActorAbsolute, SetActorMotion, SpawnCatalog,
};
use xo_world::{MIN_Y, World, column_position};

use crate::container::filled_box;
use crate::frame::{framed_stack, is_frame};
use crate::inventory::same_item;
use crate::record::RecordError;
use crate::stored_item::{StoredStack, known_items, read_stored, write_item};

pub const MAX_DROPPED_ITEMS_PER_CHUNK: usize = 256;
pub const FIRST_DROPPED_ITEM_ID: u64 = 1 << 32;
pub const DROPPED_ITEM_LIFE_TICKS: i16 = 6_000;
pub const THROWN_PICKUP_DELAY: i16 = 40;
pub const SCATTERED_PICKUP_DELAY: i16 = 10;
pub const DROPPED_ITEM_SIZE: f32 = 0.25;

const FOREVER: i16 = i16::MIN;
const NEVER_PICKED_UP: i16 = i16::MAX;
const GRAVITY: f64 = 0.04;
const DRAG: f64 = 0.02;
const THROW_SPEED: f64 = 0.4;
const SCATTER_SPEED: f64 = 0.1;
const SCATTER_RISE: f64 = 0.2;
const FIRST_SCATTER: u64 = 0x9e37_79b9_7f4a_7c15;
const ESCAPE_SPEED: f64 = 0.2;
const MAX_SPEED: f64 = 4.0;
const STILL_SPEED: f64 = 0.003;
const WATER_DRAG: f64 = 0.01;
const WATER_LIFT: f64 = 0.0005;
const MAX_WATER_RISE: f64 = 0.06;
const WATER_LEVELS: f64 = 9.0;
const VOID_DEPTH: i32 = 16;
const CONTACT: f64 = 1e-6;
const GROUND_PROBE: f64 = 0.1;
const STANDING_GAP: f64 = 0.02;
const FLOOR_MARGIN: f64 = 0.01;
const TALLEST_OVERHANG: f64 = 0.5;
const DEFAULT_SLIPPERINESS: f64 = 0.6;
const MERGE_REACH: f64 = 0.5;
const HEALTH: i16 = 5;

const IDENTIFIER: &str = "identifier";
const ITEM_IDENTIFIER: &str = "minecraft:item";
const ITEM: &str = "Item";
const POSITION: &str = "Pos";
const MOTION: &str = "Motion";
const AGE: &str = "Age";
const PICKUP_DELAY: &str = "PickupDelay";
const LIQUID_DEPTH: &str = "liquid_depth";

#[derive(Clone, Debug, PartialEq)]
pub struct DroppedItem {
    stack: ItemStack,
    position: [f64; 3],
    velocity: [f64; 3],
    age: i16,
    pickup_delay: i16,
    is_on_ground: bool,
    is_resting: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ItemChange {
    Added(u64),
    Moved(u64),
    Resized(u64),
    Removed(u64),
    Taken { id: u64, taker: u64 },
}

#[derive(Debug)]
pub struct DroppedItems {
    catalog: SpawnCatalog,
    items: BTreeMap<u64, DroppedItem>,
    chunks: BTreeMap<[i32; 2], BTreeSet<u64>>,
    other_entities: BTreeMap<[i32; 2], Vec<Arc<NbtTag>>>,
    changes: Vec<ItemChange>,
    unsaved: BTreeSet<[i32; 2]>,
    stirred: BTreeMap<[i32; 3], Vec<[i32; 3]>>,
    next_id: u64,
    scatter: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Body {
    pub(crate) low: [f64; 3],
    pub(crate) high: [f64; 3],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Terrain<'a> {
    pub(crate) world: &'a World,
    pub(crate) blocks: &'a BlockPalette,
    pub(crate) collision: &'a CollisionShapes,
}

impl DroppedItem {
    #[must_use]
    pub fn stack(&self) -> &ItemStack {
        &self.stack
    }

    #[must_use]
    pub fn position(&self) -> [f32; 3] {
        to_wire(self.position)
    }

    #[must_use]
    pub fn velocity(&self) -> [f32; 3] {
        to_wire(self.velocity)
    }

    #[must_use]
    pub fn is_resting(&self) -> bool {
        self.is_resting
    }

    #[must_use]
    pub fn chunk(&self) -> [i32; 2] {
        chunk_of(self.position)
    }

    fn thrown(stack: ItemStack, position: [f64; 3], velocity: [f64; 3], pickup_delay: i16) -> Self {
        Self {
            stack,
            position,
            velocity,
            age: 0,
            pickup_delay,
            is_on_ground: false,
            is_resting: false,
        }
    }

    pub(crate) fn appearance(&self, id: u64, shield_runtime_id: i32) -> GamePacket {
        let mut metadata = ActorMetadata::default();
        metadata.set_flag(ACTOR_FLAG_HAS_COLLISION);
        metadata.set_flag(ACTOR_FLAG_HAS_GRAVITY);
        metadata.0.extend(
            [METADATA_WIDTH, METADATA_HEIGHT]
                .map(|side| (side, MetadataValue::Float(DROPPED_ITEM_SIZE))),
        );
        GamePacket::AddItemActor(Box::new(AddItemActor {
            runtime_id: id,
            item: ItemInstance {
                stack: self.stack.clone(),
                stack_id: 0,
            },
            shield_runtime_id,
            position: self.position(),
            velocity: self.velocity(),
            metadata,
        }))
    }

    pub(crate) fn movement(&self, id: u64) -> [GamePacket; 2] {
        let [x, y, z] = self.position();
        [
            GamePacket::MoveActorAbsolute(MoveActorAbsolute {
                runtime_id: id,
                flags: if self.is_on_ground {
                    MOVE_FLAG_ON_GROUND
                } else {
                    0
                },
                position: [x, y + DROPPED_ITEM_SIZE / 2.0, z],
                rotation: [0.0; 3],
            }),
            GamePacket::SetActorMotion(SetActorMotion {
                runtime_id: id,
                velocity: self.velocity(),
            }),
        ]
    }

    pub(crate) fn resize(&self, id: u64) -> GamePacket {
        GamePacket::ActorEvent(ActorEvent {
            runtime_id: id,
            event: ACTOR_EVENT_STACK_SIZE,
            data: i32::from(self.stack.count),
        })
    }

    fn from_entity(entity: &NbtTag, chunk: [i32; 2], catalog: &SpawnCatalog) -> Option<Self> {
        if entity.get(IDENTIFIER)?.as_str()? != ITEM_IDENTIFIER {
            return None;
        }
        let StoredStack::Known(stack) = read_stored(entity.get(ITEM)?, catalog) else {
            return None;
        };
        let position = read_vector(entity.get(POSITION)?)?;
        let velocity = match entity.get(MOTION) {
            Some(motion) => read_vector(motion)?.map(|axis| axis.clamp(-MAX_SPEED, MAX_SPEED)),
            None => [0.0; 3],
        };
        let ticks = |name| entity.get(name).and_then(NbtTag::as_i16).unwrap_or(0);
        let item = Self {
            age: ticks(AGE),
            ..Self::thrown(stack, position, velocity, ticks(PICKUP_DELAY).max(0))
        };
        (item.chunk() == chunk).then_some(item)
    }

    fn to_entity(&self, catalog: &SpawnCatalog) -> Result<NbtTag, RecordError> {
        let vector = |value: [f32; 3]| NbtTag::List(value.map(NbtTag::Float).to_vec());
        let fields = [
            (IDENTIFIER, NbtTag::String(ITEM_IDENTIFIER.to_owned())),
            (ITEM, write_item(&self.stack, catalog)?),
            (POSITION, vector(self.position())),
            (MOTION, vector(self.velocity())),
            (AGE, NbtTag::Short(self.age)),
            (PICKUP_DELAY, NbtTag::Short(self.pickup_delay)),
            ("Health", NbtTag::Short(HEALTH)),
        ];
        let fields = fields.map(|(name, value)| (name.to_owned(), value));
        Ok(NbtTag::Compound(fields.into()))
    }

    fn body(&self) -> Body {
        let [x, y, z] = self.position;
        let side = f64::from(DROPPED_ITEM_SIZE);
        let half = side / 2.0;
        Body {
            low: [x - half, y, z - half],
            high: [x + half, y + side, z + half],
        }
    }

    fn grow_older(&mut self) {
        if self.age != FOREVER {
            self.age = self.age.saturating_add(1);
        }
        if self.pickup_delay != NEVER_PICKED_UP {
            self.pickup_delay = self.pickup_delay.saturating_sub(1).max(0);
        }
    }

    fn is_over(&self) -> bool {
        self.age >= DROPPED_ITEM_LIFE_TICKS || self.position[1] < f64::from(MIN_Y - VOID_DEPTH)
    }

    fn advance(&mut self, terrain: &Terrain<'_>, may_enter: &dyn Fn([i32; 2]) -> bool) {
        let water = terrain.water_at(self.position);
        if water.is_some() {
            self.velocity[0] *= 1.0 - WATER_DRAG;
            self.velocity[2] *= 1.0 - WATER_DRAG;
            if self.velocity[1] < MAX_WATER_RISE {
                self.velocity[1] += WATER_LIFT;
            }
        } else {
            self.velocity[1] -= GRAVITY;
        }
        let body = self.body();
        let is_stuck = terrain.overlaps(body);
        let mut step = if is_stuck {
            self.velocity = terrain.way_out(body).unwrap_or_default();
            self.velocity
        } else {
            terrain.clip(body, self.velocity)
        };
        let next = [
            self.position[0] + step[0],
            self.position[1],
            self.position[2] + step[2],
        ];
        if chunk_of(next) != self.chunk() && !may_enter(chunk_of(next)) {
            step = [0.0, step[1], 0.0];
        }
        self.is_on_ground = !is_stuck && self.velocity[1] < 0.0 && step[1] > self.velocity[1];
        for ((velocity, step), position) in self
            .velocity
            .iter_mut()
            .zip(step)
            .zip(self.position.iter_mut())
        {
            if (*velocity - step).abs() > CONTACT {
                *velocity = 0.0;
            }
            *position += step;
        }
        let mut is_floating = false;
        if let Some(surface) = water.flatten()
            && !is_stuck
            && self.position[1] >= surface
        {
            self.position[1] = surface;
            self.velocity[1] = 0.0;
            is_floating = true;
        }
        let mut friction = 1.0 - DRAG;
        if self.is_on_ground {
            friction *= terrain.slipperiness_under(self.position);
        }
        self.velocity[0] *= friction;
        self.velocity[1] *= 1.0 - DRAG;
        self.velocity[2] *= friction;
        for axis in [0, 2] {
            if self.velocity[axis].abs() < STILL_SPEED {
                self.velocity[axis] = 0.0;
            }
        }
        let is_held = self.is_on_ground || is_floating || is_stuck;
        self.is_resting = is_held && self.velocity == [0.0; 3];
    }
}

impl DroppedItems {
    #[must_use]
    pub fn new(catalog: SpawnCatalog) -> Self {
        Self {
            catalog,
            items: BTreeMap::new(),
            chunks: BTreeMap::new(),
            other_entities: BTreeMap::new(),
            changes: Vec::new(),
            unsaved: BTreeSet::new(),
            stirred: BTreeMap::new(),
            next_id: FIRST_DROPPED_ITEM_ID,
            scatter: FIRST_SCATTER,
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (u64, &DroppedItem)> {
        self.items.iter().map(|(id, item)| (*id, item))
    }

    #[must_use]
    pub fn get(&self, id: u64) -> Option<&DroppedItem> {
        self.items.get(&id)
    }

    pub(crate) fn in_chunks(
        &self,
        is_shown: impl Fn([i32; 2]) -> bool,
    ) -> impl Iterator<Item = (u64, &DroppedItem)> {
        self.chunks
            .iter()
            .filter(move |(chunk, _)| is_shown(**chunk))
            .flat_map(|(_, ids)| ids)
            .filter_map(|id| Some((*id, self.items.get(id)?)))
    }

    #[must_use]
    pub fn room(&self, world: &World, chunk: [i32; 2]) -> usize {
        if !world.is_editable(chunk) {
            return 0;
        }
        let used = self.chunks.get(&chunk).map_or(0, BTreeSet::len);
        MAX_DROPPED_ITEMS_PER_CHUNK.saturating_sub(used)
    }

    pub(crate) fn throw(
        &mut self,
        world: &World,
        from: [f32; 3],
        [pitch, yaw]: [f32; 2],
        stack: ItemStack,
    ) -> bool {
        let position = from.map(f64::from);
        if self.room(world, chunk_of(position)) == 0 {
            return false;
        }
        let (pitch, yaw) = (f64::from(pitch).to_radians(), f64::from(yaw).to_radians());
        let direction = [
            -yaw.sin() * pitch.cos(),
            -pitch.sin(),
            yaw.cos() * pitch.cos(),
        ];
        let velocity = direction.map(|axis| axis * THROW_SPEED);
        self.add(DroppedItem::thrown(
            stack,
            position,
            velocity,
            THROWN_PICKUP_DELAY,
        ));
        true
    }

    pub(crate) fn contents_to_scatter(
        &self,
        world: &World,
        position: [i32; 3],
    ) -> Option<Vec<ItemStack>> {
        let block = world.block(position);
        let state = block.and_then(|block| self.catalog.blocks.state(block));
        let boxed = state.zip(world.block_data(position));
        let boxed = boxed.and_then(|(state, data)| filled_box(&state.name, data, &self.catalog));
        let stacks = match world.block_data(position) {
            _ if boxed.is_some() => boxed.into_iter().collect(),
            Some(data) if state.is_some_and(|state| is_frame(&state.name)) => {
                framed_stack(data, &self.catalog)
                    .ok()?
                    .into_iter()
                    .collect()
            }
            Some(data) => known_items(data, &self.catalog)?,
            None => Vec::new(),
        };
        let has_room =
            stacks.is_empty() || stacks.len() <= self.room(world, column_position(position));
        has_room.then_some(stacks)
    }

    pub(crate) fn scatter(&mut self, position: [i32; 3], stacks: Vec<ItemStack>) {
        let centre = position.map(|axis| f64::from(axis) + 0.5);
        for stack in stacks {
            let velocity = [self.next_scatter(), SCATTER_RISE, self.next_scatter()];
            self.add(DroppedItem::thrown(
                stack,
                centre,
                velocity,
                SCATTERED_PICKUP_DELAY,
            ));
        }
    }

    fn next_scatter(&mut self) -> f64 {
        (self.next_roll() * 2.0 - 1.0) * SCATTER_SPEED
    }

    pub(crate) fn next_roll(&mut self) -> f64 {
        self.scatter ^= self.scatter << 13;
        self.scatter ^= self.scatter >> 7;
        self.scatter ^= self.scatter << 17;
        let [.., a, b, c, d] = self.scatter.to_le_bytes();
        f64::from(u32::from_le_bytes([a, b, c, d])) / (f64::from(u32::MAX) + 1.0)
    }

    fn add(&mut self, item: DroppedItem) {
        self.unsaved.insert(item.chunk());
        let id = self.place(item);
        self.changes.push(ItemChange::Added(id));
    }

    fn place(&mut self, item: DroppedItem) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.chunks.entry(item.chunk()).or_default().insert(id);
        self.items.insert(id, item);
        id
    }

    fn remove(&mut self, id: u64, change: ItemChange) -> Option<DroppedItem> {
        let item = self.items.remove(&id)?;
        self.leave_chunk(id, item.chunk());
        self.unsaved.insert(item.chunk());
        self.changes.push(change);
        Some(item)
    }

    pub(crate) fn discard(&mut self, id: u64) -> bool {
        self.remove(id, ItemChange::Removed(id)).is_some()
    }

    fn within(&self, area: Body) -> Vec<u64> {
        let [low, high] = [area.low, area.high].map(chunk_of);
        let mut found = Vec::new();
        for x in low[0]..=high[0] {
            for z in low[1]..=high[1] {
                let ids = self.chunks.get(&[x, z]).into_iter().flatten();
                found.extend(ids.copied().filter(|id| {
                    self.items.get(id).is_some_and(|item| {
                        let body = item.body();
                        (0..3).all(|axis| area.overlaps(&body, axis))
                    })
                }));
            }
        }
        found
    }

    pub(crate) fn pick_up(
        &mut self,
        taker: u64,
        area: [[f32; 3]; 2],
        mut take: impl FnMut(&ItemStack) -> u16,
    ) {
        let side = f64::from(DROPPED_ITEM_SIZE);
        let [low, high] = area.map(|corner| corner.map(f64::from));
        let reachable = self.within(Body { low, high }.grown(side));
        for id in reachable {
            let Some(item) = self.items.get(&id).filter(|item| {
                let body = item.body();
                item.pickup_delay == 0
                    && (0..3).all(|axis| Body { low, high }.overlaps(&body, axis))
            }) else {
                continue;
            };
            let taken = take(&item.stack);
            if taken == 0 {
                continue;
            }
            if let Some(mut left) = self.remove(id, ItemChange::Taken { id, taker }) {
                left.stack.count = left.stack.count.saturating_sub(taken);
                if left.stack.count > 0 {
                    self.add(left);
                }
            }
        }
    }

    fn merge(&mut self, id: u64) {
        let Some(item) = self.items.get(&id) else {
            return;
        };
        let max = u16::from(self.catalog.stack_sizes.max(item.stack.network_id));
        let mut kept = (id, item.clone());
        for other_id in self.within(item.body().grown(MERGE_REACH)) {
            let Some(other) = self.items.get(&other_id).filter(|other| {
                other_id != kept.0
                    && other.is_resting
                    && same_item(&other.stack, &kept.1.stack)
                    && other.stack.count.saturating_add(kept.1.stack.count) <= max
            }) else {
                continue;
            };
            let other = (other_id, other.clone());
            let (larger, smaller) = if other.1.stack.count > kept.1.stack.count {
                (other, kept)
            } else {
                (kept, other)
            };
            self.remove(smaller.0, ItemChange::Removed(smaller.0));
            kept = larger;
            kept.1.stack.count += smaller.1.stack.count;
            kept.1.age = kept.1.age.min(smaller.1.age);
            kept.1.pickup_delay = kept.1.pickup_delay.max(smaller.1.pickup_delay);
            self.unsaved.insert(kept.1.chunk());
            self.changes.push(ItemChange::Resized(kept.0));
            self.items.insert(kept.0, kept.1.clone());
        }
    }

    fn leave_chunk(&mut self, id: u64, chunk: [i32; 2]) {
        if let Some(ids) = self.chunks.get_mut(&chunk) {
            ids.remove(&id);
            if ids.is_empty() {
                self.chunks.remove(&chunk);
            }
        }
    }

    pub(crate) fn load(&mut self, world: &World, chunk: [i32; 2]) {
        if !world.is_editable(chunk) {
            return;
        }
        let mut others = Vec::new();
        for entity in world.entities(chunk) {
            match DroppedItem::from_entity(entity, chunk, &self.catalog) {
                Some(item) => {
                    self.place(item);
                }
                None => others.push(Arc::clone(entity)),
            }
        }
        if !others.is_empty() {
            self.other_entities.insert(chunk, others);
        }
    }

    pub(crate) fn keep_entity(&mut self, world: &mut World, chunk: [i32; 2], entity: Arc<NbtTag>) {
        self.other_entities.entry(chunk).or_default().push(entity);
        self.store(world, chunk);
    }

    pub(crate) fn drop_entity(&mut self, world: &mut World, chunk: [i32; 2], entity: &Arc<NbtTag>) {
        if let Some(others) = self.other_entities.get_mut(&chunk)
            && let Some(index) = others.iter().position(|other| other == entity)
        {
            others.remove(index);
            self.store(world, chunk);
        }
    }

    pub(crate) fn store_unsaved(&mut self, world: &mut World) {
        for chunk in std::mem::take(&mut self.unsaved) {
            self.store(world, chunk);
        }
    }

    pub(crate) fn store_chunks(&mut self, world: &mut World, is_stored: impl Fn([i32; 2]) -> bool) {
        let chunks: Vec<[i32; 2]> = self.chunks.keys().copied().collect();
        for chunk in chunks.into_iter().filter(|chunk| is_stored(*chunk)) {
            self.store(world, chunk);
        }
    }

    fn store(&self, world: &mut World, chunk: [i32; 2]) {
        let others = self.other_entities.get(&chunk).into_iter().flatten();
        let ids = self.chunks.get(&chunk).into_iter().flatten();
        let items = ids
            .filter_map(|id| self.items.get(id)?.to_entity(&self.catalog).ok())
            .map(Arc::new);
        let entities = others.cloned().chain(items).collect();
        let _ = world.set_entities(chunk, entities);
    }

    pub(crate) fn forget_unloaded(&mut self, world: &World) {
        let gone = self
            .chunks
            .extract_if(.., |chunk, _| !world.is_loaded(*chunk));
        for id in gone.flat_map(|(_, ids)| ids) {
            self.items.remove(&id);
        }
        self.other_entities
            .retain(|chunk, _| world.is_loaded(*chunk));
    }

    pub(crate) fn wake(&mut self, position: [i32; 3]) {
        if self.items.is_empty() {
            return;
        }
        let [low, high] = [-1, 1].map(|side| cell(position.map(|axis| axis.saturating_add(side))));
        for x in low[0]..=high[0] {
            for y in low[1]..=high[1] {
                for z in low[2]..=high[2] {
                    self.stirred.entry([x, y, z]).or_default().push(position);
                }
            }
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    fn wake_stirred(&mut self) {
        let stirred = std::mem::take(&mut self.stirred);
        let chunks: BTreeSet<_> = stirred.keys().map(|[x, _, z]| [x >> 2, z >> 2]).collect();
        for id in chunks
            .iter()
            .filter_map(|chunk| self.chunks.get(chunk))
            .flatten()
        {
            let Some(item) = self.items.get_mut(id).filter(|item| item.is_resting) else {
                continue;
            };
            let near = stirred.get(&cell(item.position.map(|axis| axis.floor() as i32)));
            let is_touched = near.into_iter().flatten().any(|block| {
                item.position.iter().zip(block).all(|(axis, block)| {
                    (axis - f64::from(*block) - 0.5).abs() <= 1.0 + f64::from(DROPPED_ITEM_SIZE)
                })
            });
            item.is_resting = !is_touched;
        }
    }

    pub(crate) fn tick(&mut self, world: &World, is_active: &dyn Fn([i32; 2]) -> bool) {
        self.wake_stirred();
        let active = self.chunks.iter().filter(|(chunk, _)| is_active(**chunk));
        let active: Vec<u64> = active.flat_map(|(_, ids)| ids).copied().collect();
        for id in active {
            self.tick_item(world, id);
        }
    }

    fn tick_item(&mut self, world: &World, id: u64) {
        let Some(item) = self.items.get_mut(&id) else {
            return;
        };
        item.grow_older();
        if item.is_over() {
            self.remove(id, ItemChange::Removed(id));
            return;
        }
        if item.is_resting {
            return;
        }
        let mut item = item.clone();
        let before = (item.position, item.velocity, item.is_resting);
        let chunk = item.chunk();
        let terrain = Terrain {
            world,
            blocks: &self.catalog.blocks,
            collision: &self.catalog.collision,
        };
        item.advance(&terrain, &|next| self.room(world, next) > 0);
        if before != (item.position, item.velocity, item.is_resting) {
            self.changes.push(ItemChange::Moved(id));
            self.unsaved.insert(chunk);
        }
        if item.chunk() != chunk {
            self.leave_chunk(id, chunk);
            self.chunks.entry(item.chunk()).or_default().insert(id);
            self.unsaved.insert(item.chunk());
        }
        let is_resting = item.is_resting;
        self.items.insert(id, item);
        if is_resting {
            self.merge(id);
        }
    }

    pub(crate) fn shield_runtime_id(&self) -> i32 {
        self.catalog.creative.shield_runtime_id
    }

    pub(crate) fn take_changes(&mut self) -> Vec<ItemChange> {
        std::mem::take(&mut self.changes)
    }
}

impl Body {
    pub(crate) fn moved(self, step: [f64; 3]) -> Self {
        let shift = |corner: [f64; 3]| std::array::from_fn(|axis| corner[axis] + step[axis]);
        Self {
            low: shift(self.low),
            high: shift(self.high),
        }
    }

    pub(crate) fn grown(self, margin: f64) -> Self {
        Self {
            low: self.low.map(|axis| axis - margin),
            high: self.high.map(|axis| axis + margin),
        }
    }

    fn overlaps(&self, other: &Self, axis: usize) -> bool {
        self.low[axis] + CONTACT < other.high[axis] && self.high[axis] - CONTACT > other.low[axis]
    }
}

impl Terrain<'_> {
    pub(crate) fn bodies(&self, area: Body) -> Vec<Body> {
        let solids = self.solids(area).into_iter();
        solids.map(|(_, body)| body).collect()
    }

    pub(crate) fn solids(&self, area: Body) -> Vec<([i32; 3], Body)> {
        let low = block_at([area.low[0], area.low[1] - TALLEST_OVERHANG, area.low[2]]);
        let high = block_at(area.high);
        let mut bodies = Vec::new();
        for x in low[0]..=high[0] {
            for y in low[1]..=high[1] {
                for z in low[2]..=high[2] {
                    let boxes = self
                        .world
                        .block([x, y, z])
                        .map_or(&[CollisionBox::CUBE][..], |block| {
                            self.collision.boxes(block)
                        });
                    let origin = [x, y, z].map(f64::from);
                    bodies.extend(boxes.iter().map(|shape| {
                        let body = Body {
                            low: shape.min.map(f64::from),
                            high: shape.max.map(f64::from),
                        };
                        ([x, y, z], body.moved(origin))
                    }));
                }
            }
        }
        bodies
    }

    pub(crate) fn overlaps(&self, body: Body) -> bool {
        self.bodies(body)
            .iter()
            .any(|other| (0..3).all(|axis| body.overlaps(other, axis)))
    }

    pub(crate) fn clip(&self, mut body: Body, mut step: [f64; 3]) -> [f64; 3] {
        let target = body.moved(step);
        let obstacles = self.bodies(Body {
            low: std::array::from_fn(|axis| body.low[axis].min(target.low[axis])),
            high: std::array::from_fn(|axis| body.high[axis].max(target.high[axis])),
        });
        for axis in [1, 0, 2] {
            let mut distance = step[axis];
            for obstacle in &obstacles {
                if (0..3).any(|other| other != axis && !body.overlaps(obstacle, other)) {
                    continue;
                }
                if distance > 0.0 && body.high[axis] <= obstacle.low[axis] + CONTACT {
                    distance = distance.min((obstacle.low[axis] - body.high[axis]).max(0.0));
                } else if distance < 0.0 && body.low[axis] >= obstacle.high[axis] - CONTACT {
                    distance = distance.max((obstacle.high[axis] - body.low[axis]).min(0.0));
                }
            }
            step[axis] = distance;
            let mut shift = [0.0; 3];
            shift[axis] = distance;
            body = body.moved(shift);
        }
        step
    }

    fn way_out(&self, body: Body) -> Option<[f64; 3]> {
        let mut nearest: Option<(f64, [f64; 3])> = None;
        for obstacle in self.bodies(body) {
            if !(0..3).all(|axis| body.overlaps(&obstacle, axis)) {
                continue;
            }
            for axis in [0, 2, 1] {
                for distance in [
                    obstacle.high[axis] - body.low[axis],
                    obstacle.low[axis] - body.high[axis],
                ] {
                    let mut step = [0.0; 3];
                    step[axis] = distance;
                    let is_nearer = nearest.is_none_or(|(best, _)| distance.abs() < best);
                    if is_nearer && !self.overlaps(body.moved(step)) {
                        step[axis] = distance.clamp(-ESCAPE_SPEED, ESCAPE_SPEED);
                        nearest = Some((distance.abs(), step));
                    }
                }
            }
        }
        nearest.map(|(_, step)| step)
    }

    pub(crate) fn supports(&self, position: [f32; 3], half_width: f32) -> bool {
        let [x, y, z] = position.map(f64::from);
        let half = f64::from(half_width);
        self.overlaps(Body {
            low: [x - half, y - STANDING_GAP, z - half],
            high: [x + half, y + CONTACT, z + half],
        })
    }

    pub(crate) fn is_floor(&self, position: [f32; 3], half_width: f32) -> bool {
        let [x, y, z] = position.map(f64::from);
        let half = f64::from(half_width) - FLOOR_MARGIN;
        let feet = Body {
            low: [x - half, y - STANDING_GAP, z - half],
            high: [x + half, y + STANDING_GAP, z + half],
        };
        self.bodies(feet).iter().any(|floor| {
            (0..3).all(|axis| feet.overlaps(floor, axis)) && floor.high[1] <= feet.high[1]
        })
    }

    #[allow(clippy::cast_possible_truncation)]
    pub(crate) fn floor_below(
        &self,
        [x, y, z]: [f32; 3],
        half_width: f32,
        reach: f32,
    ) -> Option<[f32; 3]> {
        let [middle, height, depth] = [x, y, z].map(f64::from);
        let half = f64::from(half_width) - FLOOR_MARGIN;
        let feet = Body {
            low: [middle - half, height, depth - half],
            high: [middle + half, height + STANDING_GAP, depth + half],
        };
        let wanted = -f64::from(reach);
        let [_, drop, _] = self.clip(feet, [0.0, wanted, 0.0]);
        (drop > wanted).then_some([x, (height + drop) as f32, z])
    }

    pub(crate) fn name_at(&self, position: [f32; 3]) -> Option<&str> {
        let block = self.world.block(block_at(position.map(f64::from)))?;
        Some(&self.blocks.state(block)?.name)
    }

    pub(crate) fn submerges(&self, position: [f32; 3]) -> bool {
        self.water_at(position.map(f64::from)).is_some()
    }

    fn water_at(&self, position: [f64; 3]) -> Option<Option<f64>> {
        let block = block_at(position);
        let depth = self.water_depth(block)?;
        let above = [block[0], block[1].checked_add(1)?, block[2]];
        if self.water_depth(above).is_some() {
            return Some(None);
        }
        let height = if depth < 8 { 8 - depth } else { 8 };
        let surface = f64::from(block[1]) + f64::from(height) / WATER_LEVELS;
        (position[1] <= surface + CONTACT).then_some(Some(surface))
    }

    pub(crate) fn is_water(&self, position: [i32; 3]) -> bool {
        self.water_depth(position).is_some()
    }

    fn water_depth(&self, position: [i32; 3]) -> Option<i32> {
        [
            self.world.block(position),
            self.world.second_layer(position),
        ]
        .into_iter()
        .flatten()
        .filter_map(|block| self.blocks.state(block))
        .find(|state| matches!(&*state.name, "minecraft:water" | "minecraft:flowing_water"))
        .map(|state| {
            let depth = state.states.get(LIQUID_DEPTH).and_then(NbtTag::as_i32);
            depth.unwrap_or(0).max(0)
        })
    }

    pub(crate) fn slipperiness_under(&self, [x, y, z]: [f64; 3]) -> f64 {
        let block = self.world.block(block_at([x, y - GROUND_PROBE, z]));
        let state = block.and_then(|block| self.blocks.state(block));
        match state.map(|state| state.name.as_str()) {
            Some("minecraft:ice" | "minecraft:packed_ice" | "minecraft:frosted_ice") => 0.98,
            Some("minecraft:blue_ice") => 0.989,
            Some("minecraft:slime") => 0.8,
            _ => DEFAULT_SLIPPERINESS,
        }
    }
}

#[allow(clippy::cast_possible_truncation)]
pub(crate) fn to_wire(vector: [f64; 3]) -> [f32; 3] {
    vector.map(|axis| axis as f32)
}

#[allow(clippy::cast_possible_truncation)]
pub(crate) fn block_at(position: [f64; 3]) -> [i32; 3] {
    position.map(|axis| axis.floor() as i32)
}

fn chunk_of(position: [f64; 3]) -> [i32; 2] {
    column_position(block_at(position))
}

fn read_vector(stored: &NbtTag) -> Option<[f64; 3]> {
    match stored.as_list()? {
        [NbtTag::Float(x), NbtTag::Float(y), NbtTag::Float(z)]
            if [x, y, z].iter().all(|axis| axis.is_finite()) =>
        {
            Some([*x, *y, *z].map(f64::from))
        }
        _ => None,
    }
}

fn cell(position: [i32; 3]) -> [i32; 3] {
    position.map(|axis| axis >> 2)
}
