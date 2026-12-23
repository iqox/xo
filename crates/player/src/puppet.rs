use std::collections::VecDeque;
use std::sync::Arc;

use thiserror::Error;
use xo_protocol::Skin;

use crate::dropped_item::{Body, Terrain, to_wire};

pub const MAX_PUPPETS: usize = 100;
pub const MAX_PUPPET_DELAY: u64 = 20;
pub const FIRST_PUPPET_ID: u64 = 1 << 40;

const HALF_WIDTH: f64 = 0.3;
const PICK_MARGIN: f64 = 0.1;
const GRAVITY: f64 = 0.08;
const SLOW_GRAVITY: f64 = 0.01;
const VERTICAL_DRAG: f64 = 0.98;
const AIR_DRAG: f64 = 0.91;
const USUAL_GRIP: f64 = 0.546;
const KEY_FORCE: f64 = 0.98;
const AIR_FORCE: f64 = 0.02;
const SPRINT_FACTOR: f64 = 1.3;
const SNEAK_FACTOR: f64 = 0.3;
const JUMP_SPEED: f64 = 0.42;
const JUMP_SPEED_PER_LEVEL: f64 = 0.1;
const SPRINT_JUMP_PUSH: f64 = 0.2;
const STEP_HEIGHT: f64 = 0.6;
const MAX_SPEED: f64 = 8.0;
const MAX_DRIFT: f32 = 0.01;

#[derive(Clone, Debug)]
pub struct Puppet {
    pub(crate) name: String,
    pub(crate) name_tag: Option<String>,
    pub(crate) skin: Arc<Skin>,
    pub(crate) position: Option<[f32; 3]>,
    pub(crate) yaw: f32,
    pub(crate) delay: u64,
}

impl Puppet {
    #[must_use]
    pub fn new(name: impl Into<String>, skin: impl Into<Arc<Skin>>) -> Self {
        Self {
            name: name.into(),
            name_tag: None,
            skin: skin.into(),
            position: None,
            yaw: 0.0,
            delay: 0,
        }
    }

    #[must_use]
    pub fn at(self, position: [f32; 3]) -> Self {
        Self {
            position: Some(position),
            ..self
        }
    }

    #[must_use]
    pub fn name_tag(self, text: impl Into<String>) -> Self {
        Self {
            name_tag: Some(text.into()),
            ..self
        }
    }

    #[must_use]
    pub fn facing(self, yaw: f32) -> Self {
        Self { yaw, ..self }
    }

    #[must_use]
    pub fn delay(self, ticks: u64) -> Self {
        Self {
            delay: ticks.min(MAX_PUPPET_DELAY),
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum PuppetError {
    #[error("a puppet needs a name")]
    NoName,
    #[error("the place of the puppet is outside the world")]
    Misplaced,
    #[error("the level already has {MAX_PUPPETS} puppets")]
    TooMany,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Steering {
    pub forward: f32,
    pub sideways: f32,
    pub jump: bool,
    pub sprint: bool,
    pub sneak: bool,
    pub pitch: f32,
    pub yaw: f32,
}

impl Steering {
    fn bounded(self) -> Self {
        let finite = |value: f32| if value.is_finite() { value } else { 0.0 };
        Self {
            forward: finite(self.forward).clamp(-1.0, 1.0),
            sideways: finite(self.sideways).clamp(-1.0, 1.0),
            pitch: finite(self.pitch).clamp(-90.0, 90.0),
            yaw: finite(self.yaw) % 360.0,
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Orders {
    pub(crate) steering: Steering,
    pub(crate) clicks: bool,
}

#[derive(Debug)]
pub(crate) struct Strings {
    pub(crate) walker: Walker,
    pub(crate) delay: u64,
    latest: Orders,
    pushes: VecDeque<(u64, [f32; 3])>,
}

impl Strings {
    pub(crate) fn new(puppet: &Puppet, position: [f32; 3]) -> Self {
        let steering = Steering {
            yaw: puppet.yaw,
            ..Steering::default()
        };
        Self {
            walker: Walker::at(position),
            delay: puppet.delay,
            latest: Orders {
                steering: steering.bounded(),
                clicks: false,
            },
            pushes: VecDeque::new(),
        }
    }

    pub(crate) fn steer(&mut self, steering: Steering) {
        self.latest.steering = steering.bounded();
    }

    pub(crate) fn click(&mut self) {
        self.latest.clicks = true;
    }

    pub(crate) fn push(&mut self, now: u64, velocity: [f32; 3]) {
        self.pushes.push_back((now + self.delay, velocity));
    }

    pub(crate) fn take_orders(&mut self) -> Orders {
        let orders = self.latest;
        self.latest.clicks = false;
        orders
    }

    pub(crate) fn take_push(&mut self, now: u64) -> Option<[f32; 3]> {
        let mut last = None;
        while let Some((_, velocity)) = self.pushes.pop_front_if(|(due, _)| *due < now) {
            last = Some(velocity);
        }
        last
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Gait {
    pub(crate) steering: Steering,
    pub(crate) speed: f32,
    pub(crate) jump_level: f32,
    pub(crate) falls_slowly: bool,
    pub(crate) height: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Walker {
    position: [f64; 3],
    velocity: [f64; 3],
    is_grounded: bool,
}

impl Walker {
    pub(crate) fn at(position: [f32; 3]) -> Self {
        Self {
            position: position.map(f64::from),
            velocity: [0.0; 3],
            is_grounded: false,
        }
    }

    pub(crate) fn position(&self) -> [f32; 3] {
        to_wire(self.position)
    }

    pub(crate) fn follow(&mut self, position: [f32; 3]) {
        let mut axes = self.position().into_iter().zip(position);
        if axes.any(|(own, real)| (own - real).abs() > MAX_DRIFT) {
            *self = Self::at(position);
        }
    }

    pub(crate) fn push(&mut self, velocity: [f32; 3]) {
        self.velocity = velocity.map(|axis| f64::from(axis).clamp(-MAX_SPEED, MAX_SPEED));
    }

    pub(crate) fn stop(&mut self) {
        self.velocity = [0.0; 3];
    }

    fn body(&self, height: f64) -> Body {
        let [x, y, z] = self.position;
        Body {
            low: [x - HALF_WIDTH, y, z - HALF_WIDTH],
            high: [x + HALF_WIDTH, y + height, z + HALF_WIDTH],
        }
    }

    pub(crate) fn has_room(&self, terrain: &Terrain<'_>, height: f32) -> bool {
        !terrain.overlaps(self.body(f64::from(height)))
    }

    pub(crate) fn advance(&mut self, terrain: &Terrain<'_>, gait: Gait) -> bool {
        let Gait { steering, .. } = gait;
        let (sin, cos) = f64::from(steering.yaw).to_radians().sin_cos();
        let has_jumped = steering.jump && self.is_grounded;
        if has_jumped {
            self.velocity[1] = JUMP_SPEED + JUMP_SPEED_PER_LEVEL * f64::from(gait.jump_level);
            if steering.sprint {
                self.velocity[0] -= sin * SPRINT_JUMP_PUSH;
                self.velocity[2] += cos * SPRINT_JUMP_PUSH;
            }
        }
        let pace = if steering.sprint { SPRINT_FACTOR } else { 1.0 };
        let (grip, force) = if self.is_grounded {
            let grip = AIR_DRAG * terrain.slipperiness_under(self.position);
            let force = f64::from(gait.speed) * pace * (USUAL_GRIP / grip).powi(3);
            (grip, force)
        } else {
            (AIR_DRAG, AIR_FORCE * pace)
        };
        let effort = if steering.sneak { SNEAK_FACTOR } else { 1.0 } * KEY_FORCE;
        let [forward, sideways] =
            [steering.forward, steering.sideways].map(|key| f64::from(key) * effort);
        let force = force / forward.hypot(sideways).max(1.0);
        self.velocity[0] += (sideways * cos - forward * sin) * force;
        self.velocity[2] += (forward * cos + sideways * sin) * force;
        self.move_through(terrain, f64::from(gait.height));
        let gravity = if gait.falls_slowly && self.velocity[1] <= 0.0 {
            SLOW_GRAVITY
        } else {
            GRAVITY
        };
        self.velocity[0] *= grip;
        self.velocity[2] *= grip;
        self.velocity[1] = (self.velocity[1] - gravity) * VERTICAL_DRAG;
        has_jumped
    }

    fn move_through(&mut self, terrain: &Terrain<'_>, height: f64) {
        let wanted = self.velocity.map(|axis| axis.clamp(-MAX_SPEED, MAX_SPEED));
        let body = self.body(height);
        let mut step = terrain.clip(body, wanted);
        let lands = |step: [f64; 3]| wanted[1] < 0.0 && step[1] > wanted[1];
        let is_blocked = |step: [f64; 3]| step[0] != wanted[0] || step[2] != wanted[2];
        let has_landed = lands(step);
        if is_blocked(step) && (has_landed || self.is_grounded && wanted[1] <= 0.0) {
            let climbed = climb(terrain, body, wanted);
            if climbed[0].hypot(climbed[2]) > step[0].hypot(step[2]) {
                step = climbed;
            }
        }
        for axis in 0..3 {
            self.position[axis] += step[axis];
            if axis != 1 && step[axis] != wanted[axis] {
                self.velocity[axis] = 0.0;
            }
        }
        if has_landed || wanted[1] > 0.0 && step[1] < wanted[1] {
            self.velocity[1] = 0.0;
        }
        self.is_grounded = has_landed;
    }
}

fn climb(terrain: &Terrain<'_>, body: Body, [x, fall, z]: [f64; 3]) -> [f64; 3] {
    let up = terrain.clip(body, [0.0, STEP_HEIGHT, 0.0]);
    let raised = body.moved(up);
    let across = terrain.clip(raised, [x, 0.0, z]);
    let down = terrain.clip(raised.moved(across), [0.0, fall.min(0.0) - up[1], 0.0]);
    [across[0], up[1] + down[1], across[2]]
}

pub(crate) struct Sight {
    from: [f64; 3],
    line: [f64; 3],
}

impl Sight {
    pub(crate) fn new(eye: [f32; 3], [pitch, yaw]: [f32; 2], reach: f32) -> Self {
        let (up, flat) = f64::from(pitch).to_radians().sin_cos();
        let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
        let reach = f64::from(reach);
        Self {
            from: eye.map(f64::from),
            line: [-sin * flat * reach, -up * reach, cos * flat * reach],
        }
    }

    pub(crate) fn distance_to(&self, [x, y, z]: [f32; 3], height: f32) -> Option<f64> {
        let [x, y, z] = [x, y, z].map(f64::from);
        let half = HALF_WIDTH + PICK_MARGIN;
        self.enters(&Body {
            low: [x - half, y - PICK_MARGIN, z - half],
            high: [x + half, y + f64::from(height) + PICK_MARGIN, z + half],
        })
    }

    pub(crate) fn is_blocked(&self, terrain: &Terrain<'_>, distance: f64) -> bool {
        let to: [f64; 3] = std::array::from_fn(|axis| self.from[axis] + self.line[axis]);
        let area = Body {
            low: std::array::from_fn(|axis| self.from[axis].min(to[axis])),
            high: std::array::from_fn(|axis| self.from[axis].max(to[axis])),
        };
        let mut bodies = terrain.bodies(area).into_iter();
        bodies.any(|body| self.enters(&body).is_some_and(|found| found < distance))
    }

    fn enters(&self, body: &Body) -> Option<f64> {
        let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
        for axis in 0..3 {
            let (from, line) = (self.from[axis], self.line[axis]);
            let (low, high) = (body.low[axis] - from, body.high[axis] - from);
            if line.abs() < f64::EPSILON {
                if low > 0.0 || high < 0.0 {
                    return None;
                }
                continue;
            }
            let (one, other) = (low / line, high / line);
            enter = enter.max(one.min(other));
            leave = leave.min(one.max(other));
        }
        (enter <= leave).then_some(enter)
    }
}
