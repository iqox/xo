use std::collections::BTreeMap;

use xo_protocol::{
    ACTOR_FLAG_IMMOBILE, ActorMetadata, AddActor, GamePacket, METADATA_ALWAYS_SHOW_NAME,
    METADATA_HEIGHT, METADATA_NAME, METADATA_SCALE, METADATA_VARIANT, METADATA_WIDTH,
    MetadataValue, SetActorData,
};

pub const FIRST_FLOATING_TEXT_ID: u64 = 1 << 42;
pub const MAX_FLOATING_TEXTS: usize = 1_024;
pub const MAX_FLOATING_TEXT_BYTES: usize = 4_096;

const KIND: &str = "minecraft:falling_block";
const SCALE: f32 = 0.01;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TextChange {
    Added(u64),
    Rewritten(u64),
    Removed(u64),
}

#[derive(Clone, Debug)]
pub(crate) struct FloatingText {
    position: [f32; 3],
    text: String,
}

#[derive(Debug)]
pub(crate) struct FloatingTexts {
    shown: BTreeMap<u64, FloatingText>,
    changes: Vec<TextChange>,
    next_id: u64,
}

impl FloatingTexts {
    pub(crate) fn new() -> Self {
        Self {
            shown: BTreeMap::new(),
            changes: Vec::new(),
            next_id: FIRST_FLOATING_TEXT_ID,
        }
    }

    pub(crate) fn add(&mut self, position: [f32; 3], text: String) -> Option<u64> {
        if self.shown.len() >= MAX_FLOATING_TEXTS
            || text.len() > MAX_FLOATING_TEXT_BYTES
            || !position.iter().all(|axis| axis.is_finite())
        {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.shown.insert(id, FloatingText { position, text });
        self.changes.push(TextChange::Added(id));
        Some(id)
    }

    pub(crate) fn rewrite(&mut self, id: u64, text: String) -> bool {
        if text.len() > MAX_FLOATING_TEXT_BYTES {
            return false;
        }
        let Some(shown) = self.shown.get_mut(&id) else {
            return false;
        };
        let change = TextChange::Rewritten(id);
        if shown.text != text {
            shown.text = text;
            if !self.changes.contains(&change) {
                self.changes.push(change);
            }
        }
        true
    }

    pub(crate) fn remove(&mut self, id: u64) -> bool {
        let is_shown = self.shown.remove(&id).is_some();
        if is_shown {
            self.changes.push(TextChange::Removed(id));
        }
        is_shown
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (u64, &FloatingText)> {
        self.shown.iter().map(|(id, text)| (*id, text))
    }

    pub(crate) fn get(&self, id: u64) -> Option<&FloatingText> {
        self.shown.get(&id)
    }

    pub(crate) fn take_changes(&mut self) -> Vec<TextChange> {
        std::mem::take(&mut self.changes)
    }
}

impl FloatingText {
    pub(crate) fn position(&self) -> [f32; 3] {
        self.position
    }

    pub(crate) fn appearance(&self, id: u64, air: u32) -> GamePacket {
        let mut metadata = ActorMetadata::default();
        metadata.set_flag(ACTOR_FLAG_IMMOBILE);
        metadata.0.extend([
            (METADATA_VARIANT, MetadataValue::Int(air.cast_signed())),
            (METADATA_NAME, self.name()),
            (METADATA_SCALE, MetadataValue::Float(SCALE)),
            (METADATA_WIDTH, MetadataValue::Float(0.0)),
            (METADATA_HEIGHT, MetadataValue::Float(0.0)),
            (METADATA_ALWAYS_SHOW_NAME, MetadataValue::Byte(1)),
        ]);
        GamePacket::AddActor(Box::new(AddActor {
            runtime_id: id,
            kind: KIND.to_owned(),
            position: self.position,
            velocity: [0.0; 3],
            rotation: [0.0; 3],
            metadata,
        }))
    }

    pub(crate) fn update(&self, id: u64) -> GamePacket {
        GamePacket::SetActorData(SetActorData {
            runtime_id: id,
            metadata: ActorMetadata([(METADATA_NAME, self.name())].into()),
            tick: 0,
        })
    }

    fn name(&self) -> MetadataValue {
        MetadataValue::String(self.text.clone())
    }
}
