use std::collections::BTreeMap;
use std::sync::Arc;

use xo_protocol::{
    ABILITY_ALL, ABILITY_LAYER_BASE, ACTOR_FLAG_ALWAYS_SHOW_NAME, ACTOR_FLAG_BREATHING,
    ACTOR_FLAG_IMMOBILE, ACTOR_FLAG_SHOW_NAME, AbilityLayer, ActorMetadata, AddActor, AddItemActor,
    AddPlayer, GameMode, GamePacket, HeldItemUpdate, ItemInstance, ItemStack,
    METADATA_ALWAYS_SHOW_NAME, METADATA_CLOUD_DURATION, METADATA_CLOUD_PARTICLE,
    METADATA_CLOUD_RADIUS, METADATA_CLOUD_RADIUS_ON_PICKUP, METADATA_CLOUD_RADIUS_PER_TICK,
    METADATA_CLOUD_WAITING, METADATA_EFFECT_COLOUR, METADATA_HEIGHT, METADATA_NAME, METADATA_SCALE,
    METADATA_VARIANT, METADATA_WIDTH, MetadataValue, MobArmourEquipment, MoveActorAbsolute,
    PLAYER_EYE_HEIGHT, PlayerList, PlayerListEntry, SetActorData, Skin, UpdateAbilities,
};

use crate::dropped_item::DROPPED_ITEM_SIZE;
use crate::inventory::ARMOUR_SLOTS;
use crate::level::PlayerId;
use crate::particle::{POTION, argb};
use crate::session::{PLAYER_HALF_WIDTH, PLAYER_HEIGHT};

pub const FIRST_DISPLAY_ID: u64 = 1 << 42;
pub const MAX_DISPLAYS: usize = 1_024;
pub const MAX_DISPLAY_TEXT_BYTES: usize = 4_096;
pub const MAX_DISPLAY_SCALE: f32 = 16.0;

const KIND: &str = "minecraft:falling_block";
const CLOUD_KIND: &str = "minecraft:area_effect_cloud";
const CLOUD_HEIGHT: f32 = 0.5;
const TEXT_SCALE: f32 = 0.01;
const BLOCK_SIZE: f32 = 0.98;
const CHARACTER_UUID: [u8; 8] = *b"xo\0\0\0\0\x80\x01";
const SMALLEST_TURN: f32 = 1.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Touch {
    Click,
    Hit,
}

#[derive(Clone, Debug, PartialEq)]
enum Look {
    Text,
    Item(Box<ItemStack>),
    Block(u32),
    Character(Arc<Skin>, Option<Box<ItemStack>>),
    Cloud([u8; 3]),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    look: Look,
    position: [f32; 3],
    text: String,
    scale: f32,
    rotation: [f32; 2],
    watched_distance: f32,
    viewer: Option<PlayerId>,
    armour: [Option<ItemStack>; ARMOUR_SLOTS],
}

impl Display {
    fn new(look: Look) -> Self {
        Self {
            look,
            position: [0.0; 3],
            text: String::new(),
            scale: 1.0,
            rotation: [0.0; 2],
            watched_distance: 0.0,
            viewer: None,
            armour: [const { None }; ARMOUR_SLOTS],
        }
    }

    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self::new(Look::Text).labelled(text)
    }

    #[must_use]
    pub fn item(item: ItemStack) -> Self {
        Self::new(Look::Item(Box::new(item)))
    }

    #[must_use]
    pub fn block(block: u32) -> Self {
        Self::new(Look::Block(block))
    }

    #[must_use]
    pub fn character(skin: impl Into<Arc<Skin>>) -> Self {
        Self::new(Look::Character(skin.into(), None))
    }

    #[must_use]
    pub fn cloud(colour: [u8; 3]) -> Self {
        Self::new(Look::Cloud(colour))
    }

    #[must_use]
    pub fn holding(mut self, item: ItemStack) -> Self {
        if let Look::Character(_, held) = &mut self.look {
            *held = Some(Box::new(item));
        }
        self
    }

    #[must_use]
    pub fn facing(self, yaw: f32) -> Self {
        Self {
            rotation: [0.0, yaw],
            ..self
        }
    }

    pub(crate) fn turned(self, rotation: [f32; 2]) -> Self {
        Self { rotation, ..self }
    }

    pub(crate) fn wearing(self, armour: [Option<ItemStack>; ARMOUR_SLOTS]) -> Self {
        Self { armour, ..self }
    }

    #[must_use]
    pub fn watching(self, distance: f32) -> Self {
        Self {
            watched_distance: distance,
            ..self
        }
    }

    #[must_use]
    pub fn at(self, position: [f32; 3]) -> Self {
        Self { position, ..self }
    }

    #[must_use]
    pub fn labelled(self, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..self
        }
    }

    #[must_use]
    pub fn scaled(self, scale: f32) -> Self {
        Self { scale, ..self }
    }

    #[must_use]
    pub fn only_for(self, viewer: PlayerId) -> Self {
        Self {
            viewer: Some(viewer),
            ..self
        }
    }

    #[must_use]
    pub fn position(&self) -> [f32; 3] {
        self.position
    }

    pub(crate) fn is_for(&self, id: PlayerId) -> bool {
        self.viewer.is_none_or(|viewer| viewer == id)
    }

    pub(crate) fn viewer(&self) -> Option<PlayerId> {
        self.viewer
    }

    pub(crate) fn shown_block(&self) -> Option<u32> {
        match self.look {
            Look::Block(block) => Some(block),
            Look::Text | Look::Item(_) | Look::Character(..) | Look::Cloud(_) => None,
        }
    }

    fn is_valid(&self) -> bool {
        self.position.iter().all(|axis| axis.is_finite())
            && self.text.len() <= MAX_DISPLAY_TEXT_BYTES
            && self.rotation.iter().all(|angle| angle.is_finite())
            && self.watched_distance.is_finite()
            && self.scale > 0.0
            && self.scale <= MAX_DISPLAY_SCALE
            && match &self.look {
                Look::Item(item) | Look::Character(_, Some(item)) => item.count > 0,
                Look::Text | Look::Block(_) | Look::Character(_, None) | Look::Cloud(_) => true,
            }
    }

    pub(crate) fn distance_from(&self, point: [f32; 3]) -> f32 {
        let [x, y, z] = self.position;
        let side = PLAYER_HALF_WIDTH * self.scale;
        let low = [x - side, y, z - side];
        let high = [x + side, y + PLAYER_HEIGHT * self.scale, z + side];
        let gaps: [f32; 3] =
            std::array::from_fn(|axis| point[axis] - point[axis].max(low[axis]).min(high[axis]));
        gaps.map(|gap| gap * gap).iter().sum::<f32>().sqrt()
    }

    fn gaze(&self, players: &[(PlayerId, [f32; 3])]) -> Option<[f32; 2]> {
        if self.watched_distance <= 0.0 {
            return None;
        }
        let [x, y, z] = self.position;
        let seen = players.iter().filter(|(id, _)| self.is_for(*id));
        let (distance, [to_x, to_y, to_z]) = seen
            .map(|(_, eyes)| (self.distance_from(*eyes), *eyes))
            .min_by(|(one, _), (other, _)| one.total_cmp(other))?;
        if distance > self.watched_distance {
            return None;
        }
        let up = to_y - (y + PLAYER_EYE_HEIGHT * self.scale);
        let [east, south] = [to_x - x, to_z - z];
        Some([
            -up.atan2(east.hypot(south)).to_degrees(),
            -east.atan2(south).to_degrees(),
        ])
    }

    pub(crate) fn appearance(&self, id: u64, air: u32, shield_runtime_id: i32) -> Vec<GamePacket> {
        if let Look::Character(skin, held) = &self.look {
            return self.introduce(id, skin, in_hand(held.as_deref()), shield_runtime_id);
        }
        vec![self.spawn(id, air, shield_runtime_id)]
    }

    fn introduce(
        &self,
        id: u64,
        skin: &Arc<Skin>,
        held: ItemInstance,
        shield_runtime_id: i32,
    ) -> Vec<GamePacket> {
        let mut uuid = [0; 16];
        uuid[..8].copy_from_slice(&CHARACTER_UUID);
        uuid[8..].copy_from_slice(&id.to_be_bytes());
        let unique_id = id.cast_signed();
        let mut metadata = ActorMetadata::default();
        for flag in [
            ACTOR_FLAG_IMMOBILE,
            ACTOR_FLAG_BREATHING,
            ACTOR_FLAG_SHOW_NAME,
            ACTOR_FLAG_ALWAYS_SHOW_NAME,
        ] {
            metadata.set_flag(flag);
        }
        metadata.0.extend(self.label());
        metadata.0.extend([
            (METADATA_SCALE, MetadataValue::Float(self.scale)),
            (
                METADATA_WIDTH,
                MetadataValue::Float(PLAYER_HALF_WIDTH * 2.0 * self.scale),
            ),
            (
                METADATA_HEIGHT,
                MetadataValue::Float(PLAYER_HEIGHT * self.scale),
            ),
        ]);
        let [pitch, yaw] = self.rotation;
        let entry = PlayerListEntry {
            uuid,
            unique_id,
            name: self.text.clone(),
            xuid: String::new(),
            play_fab_id: String::new(),
            skin: Arc::clone(skin),
        };
        let character = AddPlayer {
            uuid,
            name: self.text.clone(),
            runtime_id: id,
            position: self.position,
            pitch,
            yaw,
            head_yaw: yaw,
            held,
            shield_runtime_id,
            game_mode: GameMode::Survival,
            metadata,
            abilities: UpdateAbilities {
                unique_id,
                player_permissions: 0,
                command_permissions: 0,
                layers: vec![AbilityLayer {
                    kind: ABILITY_LAYER_BASE,
                    abilities: ABILITY_ALL,
                    values: 0,
                    fly_speed: 0.0,
                    vertical_fly_speed: 0.0,
                    walk_speed: 0.0,
                }],
            },
        };
        let mut packets = vec![
            GamePacket::PlayerList(PlayerList::Add(vec![entry])),
            GamePacket::AddPlayer(Box::new(character)),
            GamePacket::PlayerList(PlayerList::Remove(vec![uuid])),
        ];
        if self.armour.iter().any(Option::is_some) {
            packets.push(self.dress(id, shield_runtime_id));
        }
        packets
    }

    pub(crate) fn arm(&self, id: u64, shield_runtime_id: i32) -> Option<GamePacket> {
        let Look::Character(_, held) = &self.look else {
            return None;
        };
        Some(GamePacket::HeldItemUpdate(Box::new(HeldItemUpdate {
            runtime_id: id,
            item: in_hand(held.as_deref()),
            shield_runtime_id,
            hotbar_slot: 0,
            window: 0,
        })))
    }

    fn has_other_body(&self, other: &Self) -> bool {
        let is_same_look = match (&self.look, &other.look) {
            (Look::Character(skin, _), Look::Character(other, _)) => skin == other,
            (look, other) => look == other,
        };
        let same_scale = matches!(self.look, Look::Cloud(_)) || self.scale == other.scale;
        !is_same_look || !same_scale || self.viewer != other.viewer
    }

    pub(crate) fn dress(&self, id: u64, shield_runtime_id: i32) -> GamePacket {
        let armour = self.armour.each_ref().map(|piece| {
            let worn = |stack: &ItemStack| ItemInstance {
                stack: stack.clone(),
                stack_id: 0,
            };
            piece.as_ref().map_or_else(ItemInstance::empty, worn)
        });
        GamePacket::MobArmourEquipment(Box::new(MobArmourEquipment {
            runtime_id: id,
            armour,
            shield_runtime_id,
        }))
    }

    fn spawn(&self, id: u64, air: u32, shield_runtime_id: i32) -> GamePacket {
        let (width, height, block) = match &self.look {
            Look::Character(..) | Look::Text => (0.0, 0.0, air),
            Look::Item(_) => (DROPPED_ITEM_SIZE, DROPPED_ITEM_SIZE, air),
            Look::Block(block) => (BLOCK_SIZE * self.scale, BLOCK_SIZE * self.scale, *block),
            Look::Cloud(_) => (self.scale * 2.0, CLOUD_HEIGHT, air),
        };
        let mut metadata = ActorMetadata::default();
        metadata.set_flag(ACTOR_FLAG_IMMOBILE);
        metadata.0.extend([
            (METADATA_WIDTH, MetadataValue::Float(width)),
            (METADATA_HEIGHT, MetadataValue::Float(height)),
        ]);
        if !self.text.is_empty() {
            metadata.0.extend(self.label());
        }
        if let Look::Item(item) = &self.look {
            return GamePacket::AddItemActor(Box::new(AddItemActor {
                runtime_id: id,
                item: ItemInstance {
                    stack: (**item).clone(),
                    stack_id: 0,
                },
                shield_runtime_id,
                position: self.position,
                velocity: [0.0; 3],
                metadata,
            }));
        }
        if let Look::Cloud(colour) = self.look {
            metadata.0.extend([
                (METADATA_EFFECT_COLOUR, MetadataValue::Int(argb(colour))),
                (METADATA_CLOUD_RADIUS, MetadataValue::Float(self.scale)),
                (METADATA_CLOUD_WAITING, MetadataValue::Int(0)),
                (METADATA_CLOUD_PARTICLE, MetadataValue::Int(POTION)),
                (METADATA_CLOUD_DURATION, MetadataValue::Int(i32::MAX)),
                (METADATA_CLOUD_RADIUS_PER_TICK, MetadataValue::Float(0.0)),
                (METADATA_CLOUD_RADIUS_ON_PICKUP, MetadataValue::Float(0.0)),
            ]);
            return GamePacket::AddActor(Box::new(AddActor {
                runtime_id: id,
                kind: CLOUD_KIND.to_owned(),
                position: self.position,
                velocity: [0.0; 3],
                rotation: [0.0; 3],
                metadata,
            }));
        }
        let scale = match self.look {
            Look::Text => TEXT_SCALE,
            _ => self.scale,
        };
        metadata.0.extend([
            (METADATA_VARIANT, MetadataValue::Int(block.cast_signed())),
            (METADATA_SCALE, MetadataValue::Float(scale)),
        ]);
        GamePacket::AddActor(Box::new(AddActor {
            runtime_id: id,
            kind: KIND.to_owned(),
            position: self.centre(),
            velocity: [0.0; 3],
            rotation: [0.0; 3],
            metadata,
        }))
    }

    pub(crate) fn movement(&self, id: u64) -> GamePacket {
        let [pitch, yaw] = self.rotation;
        GamePacket::MoveActorAbsolute(MoveActorAbsolute {
            runtime_id: id,
            flags: 0,
            position: self.centre(),
            rotation: [pitch, yaw, yaw],
        })
    }

    pub(crate) fn relabel(&self, id: u64) -> GamePacket {
        GamePacket::SetActorData(SetActorData {
            runtime_id: id,
            metadata: ActorMetadata(self.label().into()),
            tick: 0,
        })
    }

    pub(crate) fn resize(&self, id: u64) -> GamePacket {
        GamePacket::SetActorData(SetActorData {
            runtime_id: id,
            metadata: ActorMetadata(BTreeMap::from([
                (METADATA_CLOUD_RADIUS, MetadataValue::Float(self.scale)),
                (METADATA_WIDTH, MetadataValue::Float(self.scale * 2.0)),
            ])),
            tick: 0,
        })
    }

    fn centre(&self) -> [f32; 3] {
        let [x, y, z] = self.position;
        let above = match self.look {
            Look::Text | Look::Cloud(_) => 0.0,
            Look::Item(_) => DROPPED_ITEM_SIZE / 2.0,
            Look::Block(_) => BLOCK_SIZE * self.scale / 2.0,
            Look::Character(..) => PLAYER_EYE_HEIGHT,
        };
        [x, y + above, z]
    }

    fn label(&self) -> [(u32, MetadataValue); 2] {
        let is_shown = u8::from(!self.text.is_empty());
        [
            (METADATA_NAME, MetadataValue::String(self.text.clone())),
            (METADATA_ALWAYS_SHOW_NAME, MetadataValue::Byte(is_shown)),
        ]
    }
}

fn in_hand(held: Option<&ItemStack>) -> ItemInstance {
    held.map_or_else(ItemInstance::empty, |stack| ItemInstance {
        stack: stack.clone(),
        stack_id: 0,
    })
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DisplayChange {
    pub(crate) is_new: bool,
    pub(crate) has_moved: bool,
    pub(crate) is_relabelled: bool,
    pub(crate) is_resized: bool,
    pub(crate) is_dressed: bool,
    pub(crate) is_armed: bool,
}

#[derive(Debug)]
pub(crate) struct Displays {
    shown: BTreeMap<u64, Display>,
    changes: BTreeMap<u64, DisplayChange>,
    next_id: u64,
}

impl Displays {
    pub(crate) fn new() -> Self {
        Self {
            shown: BTreeMap::new(),
            changes: BTreeMap::new(),
            next_id: FIRST_DISPLAY_ID,
        }
    }

    pub(crate) fn add(&mut self, display: Display) -> Option<u64> {
        if self.shown.len() >= MAX_DISPLAYS || !display.is_valid() {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.shown.insert(id, display);
        self.changes.entry(id).or_default().is_new = true;
        Some(id)
    }

    pub(crate) fn change(&mut self, id: u64, next: Display) -> bool {
        let Some(shown) = self.shown.get_mut(&id).filter(|_| next.is_valid()) else {
            return false;
        };
        if *shown != next {
            let change = self.changes.entry(id).or_default();
            change.has_moved |= (shown.position, shown.rotation) != (next.position, next.rotation);
            change.is_relabelled |= shown.text != next.text;
            change.is_resized |= matches!(shown.look, Look::Cloud(_)) && shown.scale != next.scale;
            change.is_dressed |= shown.armour != next.armour;
            change.is_armed |= shown.look != next.look;
            change.is_new |= shown.has_other_body(&next);
            *shown = next;
        }
        true
    }

    pub(crate) fn has_watchers(&self) -> bool {
        let mut shown = self.shown.values();
        shown.any(|display| display.watched_distance > 0.0)
    }

    pub(crate) fn watch(&mut self, players: &[(PlayerId, [f32; 3])]) {
        for (id, display) in &mut self.shown {
            let Some(gaze) = display.gaze(players) else {
                continue;
            };
            let mut angles = gaze.iter().zip(&display.rotation);
            if angles.any(|(new, old)| (new - old).abs() > SMALLEST_TURN) {
                display.rotation = gaze;
                self.changes.entry(*id).or_default().has_moved = true;
            }
        }
    }

    pub(crate) fn remove(&mut self, id: u64) -> bool {
        let is_shown = self.shown.remove(&id).is_some();
        if is_shown {
            self.changes.entry(id).or_default();
        }
        is_shown
    }

    pub(crate) fn forget_viewer(&mut self, viewer: PlayerId) {
        self.shown
            .retain(|_, display| display.viewer != Some(viewer));
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (u64, &Display)> {
        self.shown.iter().map(|(id, display)| (*id, display))
    }

    pub(crate) fn get(&self, id: u64) -> Option<&Display> {
        self.shown.get(&id)
    }

    pub(crate) fn take_changes(&mut self) -> BTreeMap<u64, DisplayChange> {
        std::mem::take(&mut self.changes)
    }
}
