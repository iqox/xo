use std::collections::{BTreeMap, BTreeSet};

use xo_protocol::{
    ACTOR_EVENT_FIREWORK, ACTOR_FLAG_HAS_COLLISION, ACTOR_FLAG_HAS_GRAVITY, ActorEvent,
    ActorMetadata, AddActor, GamePacket, ItemStack, METADATA_FIREWORK, METADATA_HEIGHT,
    METADATA_VARIANT, METADATA_WIDTH, MOVE_FLAG_ON_GROUND, MetadataValue, MoveActorAbsolute,
};

use crate::dropped_item::{Body, Terrain, block_at, to_wire};
use crate::firework::Firework;
use crate::level::{Moving, PlayerId};
use crate::screen::Sound;

pub const FIRST_PROJECTILE_ID: u64 = 1 << 41;
pub const MAX_PROJECTILES: usize = 1_024;
pub const PROJECTILE_LIFE_TICKS: u32 = 1_200;
pub const MAX_PROJECTILE_STAY_TICKS: u32 = PROJECTILE_LIFE_TICKS;
pub const MAX_PROJECTILE_SPEED: f32 = 10.0;
pub const MAX_AIM_DISTANCE: f32 = 128.0;

const TICKS_PAST_THROWER: u32 = 5;
const PLAYER_MARGIN: f64 = 0.3;
const SIZE: f32 = 0.25;
const DEFAULT_GRAVITY: f32 = 0.03;
const ARROW_GRAVITY: f32 = 0.05;
const XP_BOTTLE_GRAVITY: f32 = 0.07;
const DEFAULT_DRAG: f32 = 0.01;
const ROCKET_VOLUME: f32 = 3.0;
const ROCKET_LIFT: f32 = 0.04;

#[derive(Clone, Debug, PartialEq)]
pub struct Projectile {
    kind: String,
    gravity: f32,
    drag: f32,
    firework: Option<Firework>,
    item: Option<ItemStack>,
    stays: u32,
    variant: Option<i32>,
}

impl Projectile {
    #[must_use]
    pub fn new(kind: &str) -> Self {
        let kind = if kind.contains(':') {
            kind.to_owned()
        } else {
            format!("minecraft:{kind}")
        };
        Self {
            kind,
            gravity: DEFAULT_GRAVITY,
            drag: DEFAULT_DRAG,
            firework: None,
            item: None,
            stays: 0,
            variant: None,
        }
    }

    #[must_use]
    pub fn snowball() -> Self {
        Self::new("snowball")
    }

    #[must_use]
    pub fn egg() -> Self {
        Self::new("egg")
    }

    #[must_use]
    pub fn ender_pearl() -> Self {
        Self::new("ender_pearl")
    }

    #[must_use]
    pub fn arrow() -> Self {
        Self::new("arrow").with_gravity(ARROW_GRAVITY)
    }

    #[must_use]
    pub fn trident() -> Self {
        Self::new("thrown_trident").with_gravity(ARROW_GRAVITY)
    }

    #[must_use]
    pub fn splash_potion() -> Self {
        Self::new("splash_potion").with_gravity(ARROW_GRAVITY)
    }

    #[must_use]
    pub fn lingering_potion() -> Self {
        Self::new("lingering_potion").with_gravity(ARROW_GRAVITY)
    }

    #[must_use]
    pub fn xp_bottle() -> Self {
        Self::new("xp_bottle").with_gravity(XP_BOTTLE_GRAVITY)
    }

    #[must_use]
    pub fn wind_charge() -> Self {
        Self::new("wind_charge_projectile")
            .with_gravity(0.0)
            .with_drag(0.0)
    }

    pub(crate) fn rocket(firework: Firework) -> Self {
        Self {
            gravity: -ROCKET_LIFT,
            drag: 0.0,
            firework: Some(firework),
            ..Self::new("fireworks_rocket")
        }
    }

    #[must_use]
    pub fn with_gravity(mut self, gravity: f32) -> Self {
        if gravity.is_finite() {
            self.gravity = gravity.clamp(-1.0, 1.0);
        }
        self
    }

    #[must_use]
    pub fn with_drag(mut self, drag: f32) -> Self {
        if drag.is_finite() {
            self.drag = drag.clamp(0.0, 1.0);
        }
        self
    }

    #[must_use]
    pub fn with_item(mut self, item: ItemStack) -> Self {
        if item.network_id != 0 && item.count > 0 {
            self.item = Some(item);
        }
        self
    }

    #[must_use]
    pub fn stays(mut self, ticks: u32) -> Self {
        self.stays = ticks.min(MAX_PROJECTILE_STAY_TICKS);
        self
    }

    #[must_use]
    pub fn with_variant(mut self, variant: i32) -> Self {
        self.variant = Some(variant);
        self
    }

    #[must_use]
    pub fn kind(&self) -> &str {
        &self.kind
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Struck {
    Player(PlayerId),
    Block { position: [i32; 3], face: u8 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Impact {
    pub id: u64,
    pub kind: String,
    pub thrower: Option<PlayerId>,
    pub struck: Struck,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub item: Option<ItemStack>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aim {
    pub struck: Struck,
    pub position: [f32; 3],
    pub distance: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Target {
    pub(crate) id: PlayerId,
    pub(crate) body: Body,
}

#[derive(Clone, Copy, Debug)]
struct Stuck {
    block: [i32; 3],
    ticks_left: u32,
    just_landed: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Flying {
    projectile: Projectile,
    thrower: Option<PlayerId>,
    origin: [f64; 3],
    position: [f64; 3],
    velocity: [f64; 3],
    age: u32,
    stuck: Option<Stuck>,
}

#[derive(Debug)]
pub(crate) struct Projectiles {
    flying: BTreeMap<u64, Flying>,
    stuck_by_block: BTreeMap<[i32; 3], Vec<u64>>,
    gone: Vec<u64>,
    bursts: Vec<(u64, Flying)>,
    next_id: u64,
}

enum Flight {
    Going,
    Struck(Struck),
    Lost,
}

impl Projectiles {
    pub(crate) fn new() -> Self {
        Self {
            flying: BTreeMap::new(),
            stuck_by_block: BTreeMap::new(),
            gone: Vec::new(),
            bursts: Vec::new(),
            next_id: FIRST_PROJECTILE_ID,
        }
    }

    pub(crate) fn launch(
        &mut self,
        projectile: Projectile,
        thrower: Option<PlayerId>,
        position: [f32; 3],
        velocity: [f32; 3],
    ) -> Option<u64> {
        let mut numbers = position.iter().chain(&velocity);
        let speed = velocity.map(|axis| axis * axis).iter().sum::<f32>().sqrt();
        if self.flying.len() >= MAX_PROJECTILES
            || !numbers.all(|number| number.is_finite())
            || !speed.is_finite()
        {
            return None;
        }
        let slowed = if speed > MAX_PROJECTILE_SPEED {
            MAX_PROJECTILE_SPEED / speed
        } else {
            1.0
        };
        let id = self.next_id;
        self.next_id += 1;
        self.flying.insert(
            id,
            Flying {
                projectile,
                thrower,
                origin: position.map(f64::from),
                position: position.map(f64::from),
                velocity: velocity.map(|axis| f64::from(axis * slowed)),
                age: 0,
                stuck: None,
            },
        );
        Some(id)
    }

    pub(crate) fn remove(&mut self, id: u64) -> bool {
        let Some(flying) = self.flying.remove(&id) else {
            return false;
        };
        if let Some(stuck) = flying.stuck {
            untrack_stuck(&mut self.stuck_by_block, stuck.block, id);
        }
        self.gone.push(id);
        true
    }

    pub(crate) fn release_at(&mut self, block: [i32; 3]) {
        if self.stuck_by_block.is_empty() {
            return;
        }
        let Some(ids) = self.stuck_by_block.remove(&block) else {
            return;
        };
        for id in ids {
            if self.flying.remove(&id).is_some() {
                self.gone.push(id);
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.flying.is_empty() && self.gone.is_empty() && self.bursts.is_empty()
    }

    pub(crate) fn all(&self) -> &BTreeMap<u64, Flying> {
        &self.flying
    }

    pub(crate) fn take_gone(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.gone)
    }

    pub(crate) fn take_bursts(&mut self) -> Vec<(u64, Flying)> {
        std::mem::take(&mut self.bursts)
    }

    pub(crate) fn tick<'a>(
        &mut self,
        terrain: Terrain<'_>,
        targets: &[Target],
        hidden_from: impl Fn(PlayerId) -> Option<&'a BTreeSet<PlayerId>>,
    ) -> Vec<Impact> {
        let mut impacts = Vec::new();
        let (gone, bursts, stuck_by_block) =
            (&mut self.gone, &mut self.bursts, &mut self.stuck_by_block);
        self.flying.retain(|id, flying| {
            let was_stuck = flying.stuck.map(|stuck| stuck.block);
            let hidden = flying.thrower.and_then(&hidden_from);
            let is_seen = |target: &Target| hidden.is_none_or(|ids| !ids.contains(&target.id));
            let flight = flying.pass_tick(terrain, targets, &is_seen);
            let is_rocket = flying.projectile.firework.is_some();
            if is_rocket && !matches!(flight, Flight::Going) {
                bursts.push((*id, flying.clone()));
            } else if let Flight::Struck(struck) = flight {
                impacts.push(Impact {
                    id: *id,
                    kind: flying.projectile.kind.clone(),
                    thrower: flying.thrower,
                    struck,
                    position: to_wire(flying.position),
                    velocity: to_wire(flying.velocity),
                    item: flying.projectile.item.take(),
                });
            }
            let keeps_going = matches!(flight, Flight::Going)
                || (flying.stuck.is_some() && matches!(flight, Flight::Struck(_)));
            if keeps_going {
                if was_stuck.is_none()
                    && let Some(stuck) = flying.stuck
                {
                    stuck_by_block.entry(stuck.block).or_default().push(*id);
                }
            } else {
                if let Some(block) = was_stuck {
                    untrack_stuck(stuck_by_block, block, *id);
                }
                gone.push(*id);
            }
            keeps_going
        });
        impacts
    }
}

fn untrack_stuck(stuck_by_block: &mut BTreeMap<[i32; 3], Vec<u64>>, block: [i32; 3], id: u64) {
    if let Some(ids) = stuck_by_block.get_mut(&block) {
        ids.retain(|other| *other != id);
        if ids.is_empty() {
            stuck_by_block.remove(&block);
        }
    }
}

impl Flying {
    pub(crate) fn burst(&self, id: u64) -> Vec<GamePacket> {
        let firework = self.projectile.firework.iter();
        let sounds = firework.flat_map(Firework::sounds);
        let sounds = sounds.map(|name| Sound::new(name).volume(ROCKET_VOLUME).at(self.position()));
        let burst = GamePacket::ActorEvent(ActorEvent {
            runtime_id: id,
            event: ACTOR_EVENT_FIREWORK,
            data: 0,
        });
        [burst].into_iter().chain(sounds).collect()
    }
}

impl Moving for Flying {
    fn position(&self) -> [f32; 3] {
        to_wire(self.position)
    }

    fn appearance(&self, id: u64) -> GamePacket {
        let mut metadata = ActorMetadata::default();
        if let Some(firework) = &self.projectile.firework {
            let content = MetadataValue::Compound(firework.to_nbt());
            metadata.0.insert(METADATA_FIREWORK, content);
        } else {
            metadata.set_flag(ACTOR_FLAG_HAS_COLLISION);
            if self.stuck.is_none() && self.projectile.gravity != 0.0 {
                metadata.set_flag(ACTOR_FLAG_HAS_GRAVITY);
            }
        }
        if let Some(variant) = self.projectile.variant {
            metadata
                .0
                .insert(METADATA_VARIANT, MetadataValue::Int(variant));
        }
        let sides = [METADATA_WIDTH, METADATA_HEIGHT];
        metadata
            .0
            .extend(sides.map(|side| (side, MetadataValue::Float(SIZE))));
        let velocity = if self.stuck.is_some() {
            [0.0; 3]
        } else {
            to_wire(self.velocity)
        };
        GamePacket::AddActor(Box::new(AddActor {
            runtime_id: id,
            kind: self.projectile.kind.clone(),
            position: if self.is_new() {
                to_wire(self.origin)
            } else {
                self.position()
            },
            velocity,
            rotation: self.rotation(),
            metadata,
        }))
    }

    fn is_new(&self) -> bool {
        self.age <= 1 && self.stuck.is_none_or(|stuck| stuck.just_landed)
    }

    fn movement(&self, id: u64) -> Option<GamePacket> {
        if self.stuck.is_some_and(|stuck| !stuck.just_landed) {
            return None;
        }
        Some(GamePacket::MoveActorAbsolute(MoveActorAbsolute {
            runtime_id: id,
            flags: if self.stuck.is_some() {
                MOVE_FLAG_ON_GROUND
            } else {
                0
            },
            position: self.position(),
            rotation: self.rotation(),
        }))
    }
}

impl Flying {
    fn rotation(&self) -> [f32; 3] {
        let [x, y, z] = to_wire(self.velocity);
        let yaw = x.atan2(z).to_degrees();
        [y.atan2(x.hypot(z)).to_degrees(), yaw, yaw]
    }

    fn pass_tick(
        &mut self,
        terrain: Terrain<'_>,
        targets: &[Target],
        is_seen: &impl Fn(&Target) -> bool,
    ) -> Flight {
        if let Some(stuck) = &mut self.stuck {
            stuck.just_landed = false;
            if terrain.world.block(stuck.block).is_none() {
                return Flight::Lost;
            }
            stuck.ticks_left = stuck.ticks_left.saturating_sub(1);
            return if stuck.ticks_left == 0 {
                Flight::Lost
            } else {
                Flight::Going
            };
        }
        self.age += 1;
        let firework = self.projectile.firework.as_ref();
        if self.age > firework.map_or(PROJECTILE_LIFE_TICKS, Firework::flight) {
            return Flight::Lost;
        }
        let kept = 1.0 - f64::from(self.projectile.drag);
        self.velocity = self.velocity.map(|axis| axis * kept);
        self.velocity[1] -= f64::from(self.projectile.gravity);
        let fastest = f64::from(MAX_PROJECTILE_SPEED);
        self.velocity = self.velocity.map(|axis| axis.clamp(-fastest, fastest));
        let longest = self
            .velocity
            .iter()
            .fold(0.0, |most: f64, axis| most.max(axis.abs()));
        let mut parts = 1.0;
        while parts < longest {
            parts += 1.0;
        }
        let step = self.velocity.map(|axis| axis / parts);
        let mut part = 0.0;
        while part < parts {
            part += 1.0;
            match self.advance(step, terrain, targets, is_seen) {
                Flight::Going => {}
                Flight::Struck(Struck::Block { position, face })
                    if self.projectile.stays > 0 && self.projectile.firework.is_none() =>
                {
                    self.stuck = Some(Stuck {
                        block: position,
                        ticks_left: self.projectile.stays,
                        just_landed: true,
                    });
                    return Flight::Struck(Struck::Block { position, face });
                }
                ended => return ended,
            }
        }
        Flight::Going
    }

    fn advance(
        &mut self,
        step: [f64; 3],
        terrain: Terrain<'_>,
        targets: &[Target],
        is_seen: &impl Fn(&Target) -> bool,
    ) -> Flight {
        let start = self.position;
        let end: [f64; 3] = std::array::from_fn(|axis| start[axis] + step[axis]);
        if terrain.world.block(block_at(end)).is_none() {
            return Flight::Lost;
        }
        let is_near_thrower = self.age <= TICKS_PAST_THROWER;
        let thrower = self.thrower.filter(|_| is_near_thrower);
        let players = targets
            .iter()
            .filter(|_| self.projectile.firework.is_none())
            .filter(|target| Some(target.id) != thrower && is_seen(target))
            .filter_map(|target| {
                let (part, _) = entry(target.body.grown(PLAYER_MARGIN), start, step)?;
                Some((part, Struck::Player(target.id)))
            });
        let first = players
            .chain(first_solid(terrain, start, step))
            .min_by(|(left, _), (right, _)| left.total_cmp(right));
        let Some((part, struck)) = first else {
            self.position = end;
            return Flight::Going;
        };
        self.position = std::array::from_fn(|axis| start[axis] + step[axis] * part);
        Flight::Struck(struck)
    }
}

#[allow(clippy::cast_possible_truncation)]
pub(crate) fn first_aimed_at(
    terrain: Terrain<'_>,
    targets: &[Target],
    eyes: [f32; 3],
    ahead: [f32; 3],
    distance: f32,
) -> Option<Aim> {
    let mut start = eyes.map(f64::from);
    let ahead = ahead.map(f64::from);
    let most = if distance > 0.0 {
        f64::from(distance.min(MAX_AIM_DISTANCE))
    } else {
        0.0
    };
    let mut walked = 0.0;
    while walked < most {
        terrain.world.block(block_at(start))?;
        let length = (most - walked).min(1.0);
        let step = ahead.map(|axis| axis * length);
        let players = targets.iter().filter_map(|target| {
            let (part, _) = entry(target.body, start, step)?;
            Some((part, Struck::Player(target.id)))
        });
        let first = players
            .chain(first_solid(terrain, start, step))
            .min_by(|(left, _), (right, _)| left.total_cmp(right));
        if let Some((part, struck)) = first {
            let position = std::array::from_fn(|axis| start[axis] + step[axis] * part);
            return Some(Aim {
                struck,
                position: to_wire(position),
                distance: (walked + length * part) as f32,
            });
        }
        start = std::array::from_fn(|axis| start[axis] + step[axis]);
        walked += length;
    }
    None
}

pub(crate) fn first_solid(
    terrain: Terrain<'_>,
    start: [f64; 3],
    step: [f64; 3],
) -> Option<(f64, Struck)> {
    let end: [f64; 3] = std::array::from_fn(|axis| start[axis] + step[axis]);
    let path = Body {
        low: std::array::from_fn(|axis| start[axis].min(end[axis])),
        high: std::array::from_fn(|axis| start[axis].max(end[axis])),
    };
    let solids = terrain.solids(path).into_iter();
    solids
        .filter_map(|(position, body)| {
            let (part, face) = entry(body, start, step)?;
            Some((part, Struck::Block { position, face }))
        })
        .min_by(|(left, _), (right, _)| left.total_cmp(right))
}

fn entry(body: Body, start: [f64; 3], step: [f64; 3]) -> Option<(f64, u8)> {
    let (mut enters, mut leaves, mut face) = (0.0_f64, 1.0_f64, 1);
    for (axis, faces) in [(0, [4, 5]), (1, [0, 1]), (2, [2, 3])] {
        if step[axis] == 0.0 {
            if start[axis] < body.low[axis] || start[axis] > body.high[axis] {
                return None;
            }
            continue;
        }
        let low = (body.low[axis] - start[axis]) / step[axis];
        let high = (body.high[axis] - start[axis]) / step[axis];
        if low.min(high) > enters {
            enters = low.min(high);
            face = if low < high { faces[0] } else { faces[1] };
        }
        leaves = leaves.min(low.max(high));
    }
    (enters <= leaves && leaves > 0.0).then_some((enters, face))
}
