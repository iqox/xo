use std::collections::VecDeque;

use xo_protocol::{
    CameraFade, CameraFieldOfView, CameraInstruction, CameraPreset, CameraSet, CameraShake, Easing,
    GamePacket, INPUT_LOCK_BACKWARD, INPUT_LOCK_CAMERA, INPUT_LOCK_DISMOUNT, INPUT_LOCK_FORWARD,
    INPUT_LOCK_JUMP, INPUT_LOCK_LATERAL_MOVEMENT, INPUT_LOCK_LEFT, INPUT_LOCK_MOUNT,
    INPUT_LOCK_MOVEMENT, INPUT_LOCK_RIGHT, INPUT_LOCK_SNEAK, ShakeKind,
};

use crate::level::{PlayerId, TICKS_PER_SECOND};

pub const MAX_SCENE_STEPS: usize = 256;
pub const MAX_TRAVEL_VIEWS: usize = 64;
pub const LONGEST_SCENE_STEP_TICKS: u64 = 12_000;

const LONGEST_FADE_TICKS: u64 = 200;
const NARROWEST_VIEW: f32 = 30.0;
const WIDEST_VIEW: f32 = 110.0;
const STRONGEST_SHAKE: f32 = 4.0;
const FARTHEST: f32 = 30_000_000.0;
const FREE_CAMERA: u32 = 0;
const STEP_SECONDS: f32 = 0.1;

const PRESETS: [CameraPreset; 4] = [
    CameraPreset {
        name: "minecraft:free",
        position: Some([0.0; 3]),
        rotation: Some([0.0; 2]),
    },
    preset("minecraft:first_person"),
    preset("minecraft:third_person"),
    preset("minecraft:third_person_front"),
];

const fn preset(name: &'static str) -> CameraPreset {
    CameraPreset {
        name,
        position: None,
        rotation: None,
    }
}

pub(crate) fn camera_presets() -> GamePacket {
    GamePacket::CameraPresets(&PRESETS)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraView {
    position: [f32; 3],
    pitch: f32,
    yaw: f32,
}

impl CameraView {
    #[must_use]
    pub const fn at(position: [f32; 3]) -> Self {
        Self {
            position,
            pitch: 0.0,
            yaw: 0.0,
        }
    }

    #[must_use]
    pub fn turned(self, pitch: f32, yaw: f32) -> Self {
        Self { pitch, yaw, ..self }
    }

    #[must_use]
    pub fn looking_at(self, point: [f32; 3]) -> Self {
        let [x, y, z] = std::array::from_fn(|axis| point[axis] - self.position[axis]);
        Self {
            pitch: -y.atan2(x.hypot(z)).to_degrees(),
            yaw: (-x).atan2(z).to_degrees(),
            ..self
        }
    }

    #[must_use]
    pub const fn position(&self) -> [f32; 3] {
        self.position
    }

    #[must_use]
    pub const fn rotation(&self) -> [f32; 2] {
        [self.pitch, self.yaw]
    }

    fn is_valid(&self) -> bool {
        let is_near = |axis: &f32| axis.abs() <= FARTHEST;
        self.position.iter().all(is_near) && self.pitch.abs() <= 90.0 && self.yaw.is_finite()
    }

    fn after(self, yaw: f32) -> Self {
        Self {
            yaw: yaw + (self.yaw - yaw + 180.0).rem_euclid(360.0) - 180.0,
            ..self
        }
    }

    fn values(&self) -> [f32; 5] {
        let [x, y, z] = self.position;
        [x, y, z, self.pitch, self.yaw]
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Perspective {
    FirstPerson,
    ThirdPerson,
    ThirdPersonFront,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputLock {
    Camera,
    Movement,
    Walking,
    Sneaking,
    Jumping,
    Mounting,
    Dismounting,
    Forward,
    Backward,
    Left,
    Right,
}

impl InputLock {
    const fn bit(self) -> u32 {
        match self {
            Self::Camera => INPUT_LOCK_CAMERA,
            Self::Movement => INPUT_LOCK_MOVEMENT,
            Self::Walking => INPUT_LOCK_LATERAL_MOVEMENT,
            Self::Sneaking => INPUT_LOCK_SNEAK,
            Self::Jumping => INPUT_LOCK_JUMP,
            Self::Mounting => INPUT_LOCK_MOUNT,
            Self::Dismounting => INPUT_LOCK_DISMOUNT,
            Self::Forward => INPUT_LOCK_FORWARD,
            Self::Backward => INPUT_LOCK_BACKWARD,
            Self::Left => INPUT_LOCK_LEFT,
            Self::Right => INPUT_LOCK_RIGHT,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fade {
    colour: [u8; 3],
    ticks: [u64; 3],
}

impl Fade {
    #[must_use]
    pub const fn to(colour: [u8; 3]) -> Self {
        Self {
            colour,
            ticks: [20; 3],
        }
    }

    #[must_use]
    pub const fn black() -> Self {
        Self::to([0; 3])
    }

    #[must_use]
    pub fn times(self, darken: u64, stay: u64, clear: u64) -> Self {
        Self {
            ticks: [darken, stay, clear].map(|ticks| ticks.min(LONGEST_FADE_TICKS)),
            ..self
        }
    }

    pub(crate) fn packet(&self) -> GamePacket {
        instruct(CameraInstruction {
            fade: Some(CameraFade {
                times: Some(self.ticks.map(in_seconds)),
                colour: Some(self.colour.map(|part| f32::from(part) / 255.0)),
            }),
            ..CameraInstruction::default()
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Step {
    Cut(CameraView),
    Glide(CameraView, u64, Easing),
    Travel(Vec<CameraView>, u64),
    Follow(PlayerId, [f32; 3]),
    Watch(PlayerId),
    Perspective(Perspective),
    Fade(Fade),
    Zoom(f32, u64, Easing),
    Shake(ShakeKind, f32, u64),
    Wait(u64),
    Stay,
}

impl Step {
    fn ticks(&self) -> Option<u64> {
        match self {
            Self::Glide(_, ticks, _) | Self::Travel(_, ticks) | Self::Wait(ticks) => Some(*ticks),
            Self::Stay => None,
            _ => Some(0),
        }
    }

    fn is_valid(&self) -> bool {
        let has_valid_views = match self {
            Self::Cut(view) | Self::Glide(view, ..) => view.is_valid(),
            Self::Travel(views, _) => {
                (2..=MAX_TRAVEL_VIEWS).contains(&views.len())
                    && views.iter().all(CameraView::is_valid)
            }
            Self::Follow(_, offset) => offset.iter().all(|axis| axis.is_finite()),
            Self::Zoom(degrees, ..) => degrees.is_finite(),
            Self::Shake(_, intensity, _) => intensity.is_finite(),
            _ => true,
        };
        has_valid_views && self.ticks().unwrap_or(0) <= LONGEST_SCENE_STEP_TICKS
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    steps: VecDeque<Step>,
    is_locked: bool,
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            steps: VecDeque::new(),
            is_locked: true,
        }
    }

    fn then(mut self, step: Step) -> Self {
        self.steps.push_back(step);
        self
    }

    #[must_use]
    pub fn unlocked(self) -> Self {
        Self {
            is_locked: false,
            ..self
        }
    }

    #[must_use]
    pub fn cut(self, view: CameraView) -> Self {
        self.then(Step::Cut(view))
    }

    #[must_use]
    pub fn glide(self, view: CameraView, ticks: u64, easing: Easing) -> Self {
        self.then(Step::Glide(view, ticks, easing))
    }

    #[must_use]
    pub fn travel(self, views: impl IntoIterator<Item = CameraView>, ticks: u64) -> Self {
        let views = views.into_iter().take(MAX_TRAVEL_VIEWS + 1).collect();
        self.then(Step::Travel(views, ticks))
    }

    #[must_use]
    pub fn follow(self, id: PlayerId, offset: [f32; 3]) -> Self {
        self.then(Step::Follow(id, offset))
    }

    #[must_use]
    pub fn watch(self, id: PlayerId) -> Self {
        self.then(Step::Watch(id))
    }

    #[must_use]
    pub fn perspective(self, perspective: Perspective) -> Self {
        self.then(Step::Perspective(perspective))
    }

    #[must_use]
    pub fn fade(self, fade: Fade) -> Self {
        self.then(Step::Fade(fade))
    }

    #[must_use]
    pub fn zoom(self, degrees: f32, ticks: u64, easing: Easing) -> Self {
        self.then(Step::Zoom(degrees, ticks, easing))
    }

    #[must_use]
    pub fn shake(self, kind: ShakeKind, intensity: f32, ticks: u64) -> Self {
        self.then(Step::Shake(kind, intensity, ticks))
    }

    #[must_use]
    pub fn wait(self, ticks: u64) -> Self {
        self.then(Step::Wait(ticks))
    }

    #[must_use]
    pub fn stay(self) -> Self {
        self.then(Step::Stay)
    }

    pub(crate) fn is_valid(&self) -> bool {
        (1..=MAX_SCENE_STEPS).contains(&self.steps.len()) && self.steps.iter().all(Step::is_valid)
    }
}

#[derive(Clone, Debug, Default)]
enum Showing {
    #[default]
    Still,
    Travelling {
        views: Vec<CameraView>,
        since: u64,
        ticks: u64,
    },
    Following(PlayerId, [f32; 3]),
    Watching(PlayerId),
}

#[derive(Debug)]
struct Playing {
    steps: VecDeque<Step>,
    ends: Option<u64>,
    showing: Showing,
    is_locked: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Camera {
    playing: Option<Playing>,
    sent: Option<CameraView>,
    is_away: bool,
    is_zoomed: bool,
    shakes_until: u64,
    locks: u32,
    sent_locks: u32,
}

impl Camera {
    pub(crate) const fn is_used(&self) -> bool {
        self.is_playing() || self.is_zoomed || self.locks != 0 || self.shakes_until != 0
    }

    pub(crate) const fn is_playing(&self) -> bool {
        self.playing.is_some()
    }

    pub(crate) fn watched(&self) -> Option<PlayerId> {
        match self.playing.as_ref()?.showing {
            Showing::Watching(id) => Some(id),
            _ => None,
        }
    }

    pub(crate) fn target(&self) -> Option<PlayerId> {
        match self.playing.as_ref()?.showing {
            Showing::Watching(id) | Showing::Following(id, _) => Some(id),
            Showing::Still | Showing::Travelling { .. } => None,
        }
    }

    pub(crate) fn play(&mut self, scene: Scene, now: u64) {
        self.playing = Some(Playing {
            steps: scene.steps,
            ends: Some(now),
            showing: Showing::Still,
            is_locked: scene.is_locked,
        });
    }

    pub(crate) fn advance(
        &mut self,
        now: u64,
        eyes_of: impl Fn(PlayerId) -> Option<CameraView>,
        out: &mut Vec<GamePacket>,
    ) -> bool {
        let Some(mut playing) = self.playing.take() else {
            return false;
        };
        while let Some(ends) = playing.ends.filter(|ends| *ends <= now) {
            let Some(step) = playing.steps.pop_front() else {
                self.finish(out);
                return true;
            };
            playing.ends = step.ticks().map(|ticks| ends + ticks);
            self.start(step, ends, &mut playing.showing, out);
        }
        let view = match &playing.showing {
            Showing::Still => None,
            Showing::Travelling {
                views,
                since,
                ticks,
            } => Some(on_path(
                views,
                (now - since) as f32 / (*ticks).max(1) as f32,
            )),
            Showing::Watching(id) | Showing::Following(id, _) => {
                let Some(eyes) = eyes_of(*id) else {
                    self.finish(out);
                    return true;
                };
                Some(match playing.showing {
                    Showing::Following(_, offset) => {
                        let place = std::array::from_fn(|axis| eyes.position[axis] + offset[axis]);
                        CameraView::at(place).looking_at(eyes.position)
                    }
                    _ => eyes,
                })
            }
        };
        if let Some(view) = view.filter(CameraView::is_valid) {
            let ease = self.sent.map(|_| (Easing::Linear, STEP_SECONDS));
            self.show(view, ease, out);
        }
        self.playing = Some(playing);
        self.send_locks(out);
        false
    }

    fn start(&mut self, step: Step, now: u64, showing: &mut Showing, out: &mut Vec<GamePacket>) {
        match step {
            Step::Cut(view) => {
                *showing = Showing::Still;
                self.sent = None;
                self.show(view, None, out);
            }
            Step::Glide(view, ticks, easing) => {
                *showing = Showing::Still;
                self.show(view, Some((easing, in_seconds(ticks))), out);
            }
            Step::Travel(mut views, ticks) => {
                for later in 1..views.len() {
                    views[later] = views[later].after(views[later - 1].yaw);
                }
                self.sent = None;
                *showing = Showing::Travelling {
                    views,
                    since: now,
                    ticks,
                };
            }
            Step::Follow(id, offset) => {
                self.sent = None;
                *showing = Showing::Following(id, offset);
            }
            Step::Watch(id) => {
                self.sent = None;
                *showing = Showing::Watching(id);
            }
            Step::Perspective(perspective) => {
                *showing = Showing::Still;
                self.sent = None;
                self.is_away = true;
                let set = CameraSet {
                    preset: match perspective {
                        Perspective::FirstPerson => 1,
                        Perspective::ThirdPerson => 2,
                        Perspective::ThirdPersonFront => 3,
                    },
                    ..CameraSet::default()
                };
                out.push(set_camera(set));
            }
            Step::Fade(fade) => out.push(fade.packet()),
            Step::Zoom(degrees, ticks, easing) => self.zoom(degrees, ticks, easing, out),
            Step::Shake(kind, intensity, ticks) => self.shake(kind, intensity, ticks, now, out),
            Step::Wait(_) | Step::Stay => {}
        }
    }

    fn show(&mut self, view: CameraView, ease: Option<(Easing, f32)>, out: &mut Vec<GamePacket>) {
        let view = self.sent.map_or(view, |sent| view.after(sent.yaw));
        if self.sent == Some(view) {
            return;
        }
        self.sent = Some(view);
        self.is_away = true;
        out.push(set_camera(CameraSet {
            preset: FREE_CAMERA,
            ease,
            position: Some(view.position),
            rotation: Some(view.rotation()),
            ..CameraSet::default()
        }));
    }

    pub(crate) fn zoom(
        &mut self,
        degrees: f32,
        ticks: u64,
        easing: Easing,
        out: &mut Vec<GamePacket>,
    ) {
        if degrees.is_finite() {
            self.is_zoomed = true;
            out.push(field_of_view(CameraFieldOfView {
                degrees: degrees.clamp(NARROWEST_VIEW, WIDEST_VIEW),
                seconds: in_seconds(ticks.min(LONGEST_SCENE_STEP_TICKS)),
                easing,
                clears: false,
            }));
        }
    }

    pub(crate) fn shake(
        &mut self,
        kind: ShakeKind,
        intensity: f32,
        ticks: u64,
        now: u64,
        out: &mut Vec<GamePacket>,
    ) {
        if intensity.is_finite() {
            let ticks = ticks.min(LONGEST_SCENE_STEP_TICKS);
            self.shakes_until = self.shakes_until.max(now + ticks);
            out.push(GamePacket::CameraShake(CameraShake::Add {
                intensity: intensity.clamp(0.0, STRONGEST_SHAKE),
                seconds: in_seconds(ticks),
                kind,
            }));
        }
    }

    pub(crate) fn forget_shake(&mut self, now: u64) {
        if self.shakes_until <= now {
            self.shakes_until = 0;
        }
    }

    pub(crate) fn lock(&mut self, locks: &[InputLock], out: &mut Vec<GamePacket>) {
        self.locks |= locks.iter().fold(0, |bits, lock| bits | lock.bit());
        self.send_locks(out);
    }

    pub(crate) fn unlock(&mut self, out: &mut Vec<GamePacket>) {
        self.locks = 0;
        self.send_locks(out);
    }

    fn send_locks(&mut self, out: &mut Vec<GamePacket>) {
        let is_locked = self
            .playing
            .as_ref()
            .is_some_and(|playing| playing.is_locked);
        let scene = if is_locked {
            INPUT_LOCK_CAMERA | INPUT_LOCK_MOVEMENT
        } else {
            0
        };
        let locks = self.locks | scene;
        if std::mem::replace(&mut self.sent_locks, locks) != locks {
            out.push(GamePacket::InputLocks(locks));
        }
    }

    fn finish(&mut self, out: &mut Vec<GamePacket>) {
        self.playing = None;
        self.sent = None;
        if std::mem::take(&mut self.is_away) {
            out.push(instruct(CameraInstruction {
                clear: Some(true),
                ..CameraInstruction::default()
            }));
        }
        if std::mem::take(&mut self.is_zoomed) {
            out.push(field_of_view(CameraFieldOfView {
                clears: true,
                ..CameraFieldOfView::default()
            }));
        }
        if std::mem::take(&mut self.shakes_until) != 0 {
            out.push(GamePacket::CameraShake(CameraShake::Stop));
        }
        self.send_locks(out);
    }

    pub(crate) fn release(&mut self, out: &mut Vec<GamePacket>) {
        self.locks = 0;
        self.finish(out);
    }
}

fn in_seconds(ticks: u64) -> f32 {
    ticks as f32 / TICKS_PER_SECOND as f32
}

fn instruct(instruction: CameraInstruction) -> GamePacket {
    GamePacket::CameraInstruction(Box::new(instruction))
}

fn set_camera(set: CameraSet) -> GamePacket {
    instruct(CameraInstruction {
        set: Some(set),
        ..CameraInstruction::default()
    })
}

fn field_of_view(view: CameraFieldOfView) -> GamePacket {
    instruct(CameraInstruction {
        field_of_view: Some(view),
        ..CameraInstruction::default()
    })
}

fn on_path(views: &[CameraView], progress: f32) -> CameraView {
    let progress = progress.clamp(0.0, 1.0);
    let softened = progress * progress * (3.0 - 2.0 * progress);
    let lengths: Vec<f32> = views
        .windows(2)
        .map(|pair| {
            let [from, to] = [pair[0].position, pair[1].position];
            let squares = (0..3).map(|axis| (to[axis] - from[axis]).powi(2));
            squares.sum::<f32>().sqrt().max(0.01)
        })
        .collect();
    let mut left = softened * lengths.iter().sum::<f32>();
    let mut part = 0;
    while part + 1 < lengths.len() && left > lengths[part] {
        left -= lengths[part];
        part += 1;
    }
    let along = (left / lengths[part]).min(1.0);
    let last = views.len() - 1;
    let around = [
        views[part.saturating_sub(1)],
        views[part],
        views[part + 1],
        views[(part + 2).min(last)],
    ]
    .map(|view| view.values());
    let [x, y, z, pitch, yaw] = std::array::from_fn(|index| {
        let [before, from, to, after] = around.map(|values| values[index]);
        curve(before, from, to, after, along)
    });
    CameraView {
        position: [x, y, z],
        pitch: pitch.clamp(-90.0, 90.0),
        yaw,
    }
}

fn curve(before: f32, from: f32, to: f32, after: f32, along: f32) -> f32 {
    let bend = 2.0 * before - 5.0 * from + 4.0 * to - after;
    let twist = 3.0 * (from - to) + after - before;
    from + 0.5 * along * (to - before + along * (bend + along * twist))
}
