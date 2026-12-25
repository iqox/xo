use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use bytes::BytesMut;
use xo_binary::Writer;
use xo_nbt::NbtTag;
use xo_protocol::{
    ACTOR_EVENT_HURT, ANIMATE_SWING_ARM, ActorEvent, Animate, GameMode, GamePacket, ItemStack, Skin,
};
use xo_world::{Column, World, WorldError, column_position};

use super::control::{Control, EditError, MAX_FILLED_BLOCKS};
use super::{Level, Member, PlayerId};
use crate::container::{new_block_data, partner};
use crate::display::Display;
use crate::module::Module;
use crate::replay::{
    MAX_REPLAY_BYTES, MAX_REPLAY_SPEED, MAX_REPLAY_TICKS, MAX_REPLAYS, Pose, Replay, ReplayError,
    ReplayEvent, is_recordable,
};
use crate::replay_skin::write_skin;
use crate::zone::Zone;

const PLAIN_SKIN_SIDE: u32 = 64;
const PLAIN_SKIN_COLOUR: [u8; 4] = [150, 150, 150, 255];
const PLAIN_SKIN_PIXELS: usize = 64 * 64;

static PLAIN_SKIN: LazyLock<Arc<Skin>> = LazyLock::new(|| {
    let pixels = PLAIN_SKIN_COLOUR.repeat(PLAIN_SKIN_PIXELS);
    let skin = Skin::from_pixels(PLAIN_SKIN_SIDE, PLAIN_SKIN_SIDE, pixels, false);
    Arc::new(skin.unwrap_or_default())
});

const VISIBLE_FIELDS: [&str; 3] = ["ench", "Trim", "customColor"];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct RecordingId(u64);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct PlaybackId(u64);

#[derive(Debug, Default)]
pub(crate) struct Replays {
    recordings: BTreeMap<RecordingId, Recording>,
    playbacks: BTreeMap<PlaybackId, Playback>,
    last_id: u64,
    gestures: Vec<(u64, GamePacket)>,
}

#[derive(Debug)]
struct Recording {
    replay: Replay,
    is_running: bool,
    size: usize,
    max_bytes: usize,
    max_ticks: u32,
    cast: BTreeMap<PlayerId, (u32, Pose)>,
    entered: u32,
    hurt: BTreeSet<PlayerId>,
    touched: BTreeSet<[i32; 3]>,
    first: BTreeMap<[i32; 2], Column>,
    latest: BTreeMap<[i32; 3], u32>,
}

#[derive(Debug)]
struct Playback {
    replay: Arc<Replay>,
    speed: f32,
    is_waiting: bool,
    time: f64,
    next_event: usize,
    entered: u32,
    cast: BTreeMap<u32, Actor>,
    shown: BTreeMap<u32, u64>,
    originals: BTreeMap<[i32; 3], Original>,
}

#[derive(Debug)]
struct Actor {
    name: String,
    skin: Arc<Skin>,
    pose: Pose,
}

#[derive(Debug, PartialEq)]
struct Original {
    block: u32,
    covered: Option<u32>,
    data: Option<Arc<NbtTag>>,
}

#[derive(Default)]
struct Scene {
    actors: BTreeSet<u32>,
    gestures: Vec<(u32, bool)>,
    blocks: BTreeMap<[i32; 3], u32>,
}

impl Replays {
    pub(crate) fn note_block(&mut self, position: [i32; 3]) {
        for recording in self.recordings.values_mut() {
            if recording.is_running && recording.replay.zone.contains(position) {
                recording.touched.insert(position);
            }
        }
    }

    pub(crate) fn note_hurt(&mut self, id: PlayerId) {
        for recording in self.recordings.values_mut() {
            if recording.is_running {
                recording.hurt.insert(id);
            }
        }
    }

    pub(crate) fn take_gestures(&mut self) -> Vec<(u64, GamePacket)> {
        std::mem::take(&mut self.gestures)
    }

    pub(crate) fn columns(&self) -> impl Iterator<Item = [i32; 2]> {
        let recordings = self.recordings.values();
        let recorded = recordings.flat_map(|recording| recording.first.keys().copied());
        let playbacks = self.playbacks.values();
        let played = playbacks.flat_map(|playback| playback.originals.keys().copied());
        recorded.chain(played.map(column_position))
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }
}

impl Recording {
    fn observe(&mut self, members: &BTreeMap<PlayerId, Member>, world: &World) -> bool {
        let zone = self.replay.zone;
        let known_skins = self.replay.skins.len();
        let seen: BTreeMap<PlayerId, (&Member, Pose)> = members
            .iter()
            .filter_map(|(id, member)| Some((*id, (member, pose_in(zone, member)?))))
            .collect();
        let mut events = Vec::new();
        self.cast.retain(|id, (actor, _)| {
            let stays = seen.contains_key(id);
            events.extend((!stays).then_some(ReplayEvent::Leave(*actor)));
            stays
        });
        for (id, (member, pose)) in seen {
            let actor = if let Some((actor, last)) = self.cast.get_mut(&id) {
                note_changes(*actor, last, &pose, &mut events);
                *last = pose;
                *actor
            } else {
                let skin = self.fitting(&member.profile.skin);
                events.push(ReplayEvent::Enter {
                    name: member.profile.name.clone(),
                    skin: skin_index(&mut self.replay.skins, skin),
                    pose: Box::new(pose.clone()),
                });
                let actor = self.entered;
                self.entered += 1;
                self.cast.insert(id, (actor, pose));
                actor
            };
            events.extend(member.swung.then_some(ReplayEvent::Swing(actor)));
            let is_hurt = self.hurt.contains(&id);
            events.extend(is_hurt.then_some(ReplayEvent::Hurt(actor)));
        }
        self.hurt.clear();
        for position in std::mem::take(&mut self.touched) {
            let first = self.first.get(&column_position(position));
            let first = first.map(|column| column.block(position));
            let before = self.latest.get(&position).copied().or(first);
            let (Some(before), Some(after)) = (before, world.block(position)) else {
                continue;
            };
            if before != after {
                self.latest.insert(position, after);
                events.push(ReplayEvent::Block {
                    position,
                    before,
                    after,
                });
            }
        }
        self.keep(events, known_skins)
    }

    fn fitting(&self, skin: &Arc<Skin>) -> Arc<Skin> {
        let mut bytes = BytesMut::new();
        let written = write_skin(&mut Writer::new(&mut bytes), skin);
        if written.is_ok() && self.size + bytes.len() <= self.max_bytes {
            return Arc::clone(skin);
        }
        Arc::clone(&PLAIN_SKIN)
    }

    fn keep(&mut self, events: Vec<ReplayEvent>, known_skins: usize) -> bool {
        let replay = &mut self.replay;
        let now = replay.ticks;
        let events: Vec<_> = events.into_iter().map(|event| (now, event)).collect();
        let last = replay.events.last().map_or(0, |(tick, _)| *tick);
        let mut bytes = BytesMut::new();
        let written = replay.write_events(&mut Writer::new(&mut bytes), &events, last, known_skins);
        if written.is_err()
            || self.size + bytes.len() > self.max_bytes
            || !replay.has_room(events.len())
        {
            replay.skins.truncate(known_skins);
            return false;
        }
        self.size += bytes.len();
        replay.events.extend(events);
        replay.ticks += 1;
        replay.ticks < self.max_ticks
    }
}

impl Playback {
    fn advance(&mut self) -> Scene {
        let mut scene = Scene::default();
        while let Some((tick, event)) = self.replay.events.get(self.next_event)
            && f64::from(*tick) <= self.time
        {
            self.next_event += 1;
            match event {
                ReplayEvent::Enter { name, skin, pose } => {
                    if let Some(skin) = self.replay.skins.get(*skin) {
                        let actor = Actor {
                            name: name.clone(),
                            skin: Arc::clone(skin),
                            pose: Pose::clone(pose),
                        };
                        self.cast.insert(self.entered, actor);
                    }
                    scene.actors.insert(self.entered);
                    self.entered += 1;
                }
                ReplayEvent::Block {
                    position, after, ..
                } => {
                    scene.blocks.insert(*position, *after);
                }
                ReplayEvent::Swing(id) => scene.gestures.push((*id, false)),
                ReplayEvent::Hurt(id) => scene.gestures.push((*id, true)),
                ReplayEvent::Leave(id) => {
                    self.cast.remove(id);
                    scene.actors.insert(*id);
                }
                ReplayEvent::Move(id, _)
                | ReplayEvent::Turn(id, _)
                | ReplayEvent::Hold(id, _)
                | ReplayEvent::Wear(id, ..) => {
                    if let Some(actor) = self.cast.get_mut(id) {
                        actor.pose.change(event);
                        scene.actors.insert(*id);
                    }
                }
            }
        }
        scene
    }

    fn jump(&mut self, tick: u32) -> Scene {
        self.is_waiting = true;
        self.time = f64::from(tick);
        self.next_event = 0;
        self.entered = 0;
        self.cast.clear();
        let mut blocks = self.replay.first_blocks();
        let mut scene = self.advance();
        blocks.append(&mut scene.blocks);
        scene.actors.extend(self.shown.keys());
        Scene {
            blocks,
            gestures: Vec::new(),
            ..scene
        }
    }
}

impl Pose {
    fn change(&mut self, event: &ReplayEvent) {
        match event {
            ReplayEvent::Move(_, position) => self.position = *position,
            ReplayEvent::Turn(_, rotation) => self.rotation = *rotation,
            ReplayEvent::Hold(_, item) => self.held.clone_from(item),
            ReplayEvent::Wear(_, slot, item) => {
                if let Some(piece) = self.armour.get_mut(usize::from(*slot)) {
                    piece.clone_from(item);
                }
            }
            _ => {}
        }
    }
}

impl Actor {
    fn display(&self) -> Display {
        let character = Display::character(Arc::clone(&self.skin))
            .labelled(&self.name)
            .at(self.pose.position)
            .turned(self.pose.rotation)
            .wearing(self.pose.armour.clone());
        match &self.pose.held {
            Some(held) => character.holding(held.clone()),
            None => character,
        }
    }
}

impl<M: Module> Control<'_, M> {
    pub fn start_recording(
        &mut self,
        zone: Zone,
        max_ticks: u64,
        max_bytes: usize,
    ) -> Result<RecordingId, ReplayError> {
        self.level.start_recording(zone, max_ticks, max_bytes)
    }

    pub fn stop_recording(&mut self, id: RecordingId) -> Option<Replay> {
        let recording = self.level.replays.recordings.remove(&id)?;
        Some(recording.replay)
    }

    pub fn play_replay(
        &mut self,
        replay: impl Into<Arc<Replay>>,
    ) -> Result<PlaybackId, ReplayError> {
        self.level.play_replay(replay.into())
    }

    pub fn set_replay_speed(&mut self, id: PlaybackId, speed: f32) -> bool {
        let playback = self.level.replays.playbacks.get_mut(&id);
        let playback = playback.filter(|_| (0.0..=MAX_REPLAY_SPEED).contains(&speed));
        playback.map(|playback| playback.speed = speed).is_some()
    }

    pub fn jump_replay(&mut self, id: PlaybackId, tick: u32) -> bool {
        self.level.jump_replay(id, tick)
    }

    pub fn stop_replay(&mut self, id: PlaybackId) -> bool {
        let playback = self.level.replays.playbacks.remove(&id);
        playback
            .map(|playback| self.level.end_replay(playback))
            .is_some()
    }
}

impl Level {
    #[must_use]
    pub fn is_recording(&self, id: RecordingId) -> bool {
        let recording = self.replays.recordings.get(&id);
        recording.is_some_and(|recording| recording.is_running)
    }

    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn replay_tick(&self, id: PlaybackId) -> Option<u32> {
        let playback = self.replays.playbacks.get(&id)?;
        Some(playback.time as u32)
    }

    fn start_recording(
        &mut self,
        zone: Zone,
        max_ticks: u64,
        max_bytes: usize,
    ) -> Result<RecordingId, ReplayError> {
        if self.closed {
            return Err(ReplayError::Closed);
        }
        if self.replays.recordings.len() >= MAX_REPLAYS {
            return Err(ReplayError::TooMany);
        }
        if !is_recordable(zone) {
            return Err(ReplayError::Invalid("zone"));
        }
        let replay = Replay::empty(zone);
        let mut header = BytesMut::new();
        replay.write_header(&mut Writer::new(&mut header))?;
        let size = header.len();
        let max_ticks = u32::try_from(max_ticks).unwrap_or(u32::MAX);
        if !(1..=MAX_REPLAY_TICKS).contains(&max_ticks)
            || !(size..=MAX_REPLAY_BYTES).contains(&max_bytes)
        {
            return Err(ReplayError::Invalid("limits"));
        }
        let columns = zone.columns().map(|position| {
            let column = self.world.column(position);
            let column = column.ok_or(WorldError::NotLoaded(position))?;
            Ok((position, column.clone()))
        });
        let first = columns
            .collect::<Result<BTreeMap<_, _>, WorldError>>()
            .map_err(EditError::from)?;
        let recording = Recording {
            replay,
            is_running: true,
            size,
            max_bytes,
            max_ticks,
            cast: BTreeMap::new(),
            entered: 0,
            hurt: BTreeSet::new(),
            touched: BTreeSet::new(),
            first,
            latest: BTreeMap::new(),
        };
        let id = RecordingId(self.replays.next_id());
        self.replays.recordings.insert(id, recording);
        Ok(id)
    }

    fn play_replay(&mut self, replay: Arc<Replay>) -> Result<PlaybackId, ReplayError> {
        if self.closed {
            return Err(ReplayError::Closed);
        }
        if self.replays.playbacks.len() >= MAX_REPLAYS {
            return Err(ReplayError::TooMany);
        }
        let first_blocks = replay.first_blocks();
        self.check_replay(&replay, &first_blocks)?;
        let mut originals = BTreeMap::new();
        for position in first_blocks.keys() {
            let chest = partner(&self.catalog.blocks, &self.world, *position);
            for position in [Some(*position), chest].into_iter().flatten() {
                originals.extend(self.original(position).map(|original| (position, original)));
            }
        }
        let mut playbacks = self.replays.playbacks.values();
        let is_used = |position| playbacks.any(|other| other.originals.contains_key(position));
        if originals.keys().any(is_used) {
            return Err(ReplayError::Occupied);
        }
        let mut playback = Playback {
            replay,
            speed: 1.0,
            is_waiting: true,
            time: 0.0,
            next_event: 0,
            entered: 0,
            cast: BTreeMap::new(),
            shown: BTreeMap::new(),
            originals,
        };
        let scene = playback.jump(0);
        self.show_scene(&mut playback, scene);
        let id = PlaybackId(self.replays.next_id());
        self.replays.playbacks.insert(id, playback);
        Ok(id)
    }

    fn check_replay(
        &self,
        replay: &Replay,
        first_blocks: &BTreeMap<[i32; 3], u32>,
    ) -> Result<(), ReplayError> {
        let count = first_blocks.len() as u64;
        if count > MAX_FILLED_BLOCKS {
            return Err(EditError::TooManyBlocks(count).into());
        }
        let columns: BTreeSet<[i32; 2]> =
            first_blocks.keys().copied().map(column_position).collect();
        for column in columns {
            if !self.world.is_loaded(column) {
                return Err(EditError::from(WorldError::NotLoaded(column)).into());
            }
            if !self.world.is_editable(column) {
                return Err(EditError::from(WorldError::Protected(column)).into());
            }
        }
        let mut blocks = replay.blocks();
        let items = self.catalog.items.iter();
        let known: BTreeSet<i32> = items.map(|item| i32::from(item.runtime_id)).collect();
        for item in replay.items() {
            if !known.contains(&item.network_id) {
                return Err(ReplayError::UnknownItem(item.network_id));
            }
            if item.block_runtime_id != 0 {
                blocks.insert(item.block_runtime_id.cast_unsigned());
            }
        }
        let is_unknown = |block: &u32| self.catalog.blocks.state(*block).is_none();
        match blocks.into_iter().find(is_unknown) {
            Some(block) => Err(EditError::UnknownBlock(block).into()),
            None => Ok(()),
        }
    }

    fn jump_replay(&mut self, id: PlaybackId, tick: u32) -> bool {
        let Some(mut playback) = self.replays.playbacks.remove(&id) else {
            return false;
        };
        let is_inside = tick < playback.replay.ticks;
        if is_inside {
            let scene = playback.jump(tick);
            self.show_scene(&mut playback, scene);
        }
        self.replays.playbacks.insert(id, playback);
        is_inside
    }

    pub(super) fn tick_replays(&mut self) {
        for (id, mut playback) in std::mem::take(&mut self.replays.playbacks) {
            if !std::mem::take(&mut playback.is_waiting) {
                playback.time += f64::from(playback.speed);
            }
            if playback.time >= f64::from(playback.replay.ticks) {
                self.end_replay(playback);
            } else {
                let scene = playback.advance();
                self.show_scene(&mut playback, scene);
                self.replays.playbacks.insert(id, playback);
            }
        }
        for recording in self.replays.recordings.values_mut() {
            if recording.is_running && !recording.observe(&self.members, &self.world) {
                recording.is_running = false;
                recording.first.clear();
            }
        }
    }

    pub(super) fn end_replays(&mut self) {
        for playback in std::mem::take(&mut self.replays.playbacks).into_values() {
            self.end_replay(playback);
        }
        self.replays.recordings.clear();
        self.replays.gestures.clear();
    }

    pub(super) fn show_gestures(&mut self, views: &mut BTreeMap<PlayerId, Vec<GamePacket>>) {
        for (display, packet) in self.replays.take_gestures() {
            for (id, member) in &self.members {
                if member.visible_things.contains(&display) {
                    views.entry(*id).or_default().push(packet.clone());
                }
            }
        }
    }

    fn show_scene(&mut self, playback: &mut Playback, scene: Scene) {
        for (position, block) in scene.blocks {
            if self.world.block(position) != Some(block) {
                let state = self.catalog.blocks.state(block);
                let data = state.and_then(|state| new_block_data(&state.name));
                let _ = self.put_block(position, block, data);
            }
        }
        for id in scene.actors {
            let shown = playback.shown.get(&id).copied();
            match (playback.cast.get(&id), shown) {
                (Some(actor), Some(display)) => {
                    self.displays.change(display, actor.display());
                }
                (Some(actor), None) => {
                    let display = self.displays.add(actor.display());
                    playback.shown.extend(display.map(|display| (id, display)));
                }
                (None, Some(display)) => {
                    self.displays.remove(display);
                    playback.shown.remove(&id);
                }
                (None, None) => {}
            }
        }
        for (id, is_hurt) in scene.gestures {
            if let Some(&runtime_id) = playback.shown.get(&id) {
                let packet = gesture(runtime_id, is_hurt);
                self.replays.gestures.push((runtime_id, packet));
            }
        }
    }

    fn end_replay(&mut self, playback: Playback) {
        for display in playback.shown.into_values() {
            self.displays.remove(display);
        }
        for (position, original) in playback.originals {
            if self.original(position).as_ref() == Some(&original) {
                continue;
            }
            let data = original.data.as_deref().cloned();
            let _ = self.put_block(position, original.block, data);
            if let Some(covered) = original.covered {
                let _ = self.world.set_second_layer(position, covered);
            }
        }
    }

    fn original(&self, position: [i32; 3]) -> Option<Original> {
        let covered = self.world.second_layer(position);
        Some(Original {
            block: self.world.block(position)?,
            covered: covered.filter(|covered| *covered != self.world.air()),
            data: self.world.block_data(position).cloned(),
        })
    }
}

fn pose_in(zone: Zone, member: &Member) -> Option<Pose> {
    let session = member.session().filter(|session| session.is_alive())?;
    let position = session.position();
    if session.game_mode() == GameMode::Spectator || !zone.contains_point(position) {
        return None;
    }
    let [pitch, yaw, _] = session.rotation();
    let inventory = session.inventory();
    Some(Pose {
        position,
        rotation: [pitch, yaw],
        held: inventory.held().and_then(visible_item),
        armour: std::array::from_fn(|slot| visible_item(&inventory.armour()[slot].stack)),
    })
}

fn visible_item(stack: &ItemStack) -> Option<ItemStack> {
    if stack.network_id == 0 || stack.count == 0 {
        return None;
    }
    let fields = VISIBLE_FIELDS.iter().filter_map(|field| {
        let value = stack.nbt.as_deref()?.get(field)?;
        Some(((*field).to_owned(), value.clone()))
    });
    let fields: BTreeMap<String, NbtTag> = fields.collect();
    Some(ItemStack {
        network_id: stack.network_id,
        count: 1,
        metadata: stack.metadata,
        block_runtime_id: stack.block_runtime_id,
        nbt: (!fields.is_empty()).then(|| Arc::new(NbtTag::Compound(fields))),
    })
}

fn note_changes(actor: u32, last: &Pose, pose: &Pose, events: &mut Vec<ReplayEvent>) {
    if last.position != pose.position {
        events.push(ReplayEvent::Move(actor, pose.position));
    }
    if last.rotation != pose.rotation {
        events.push(ReplayEvent::Turn(actor, pose.rotation));
    }
    if last.held != pose.held {
        events.push(ReplayEvent::Hold(actor, pose.held.clone()));
    }
    for ((slot, old), new) in (0..).zip(&last.armour).zip(&pose.armour) {
        if old != new {
            events.push(ReplayEvent::Wear(actor, slot, new.clone()));
        }
    }
}

fn skin_index(skins: &mut Vec<Arc<Skin>>, skin: Arc<Skin>) -> usize {
    let mut known = skins.iter();
    known
        .position(|known| Arc::ptr_eq(known, &skin) || *known == skin)
        .unwrap_or_else(|| {
            skins.push(skin);
            skins.len() - 1
        })
}

fn gesture(runtime_id: u64, is_hurt: bool) -> GamePacket {
    if is_hurt {
        GamePacket::ActorEvent(ActorEvent {
            runtime_id,
            event: ACTOR_EVENT_HURT,
            data: 0,
        })
    } else {
        GamePacket::Animate(Animate {
            action: ANIMATE_SWING_ARM,
            runtime_id,
            data: 0,
        })
    }
}
