use std::collections::BTreeMap;

use xo_nbt::NbtTag;
use xo_protocol::{BlockDrop, BlockEntry, BlockMining, BlockState, DropCase, DropCount, ItemStack};

use crate::custom::{
    MAX_DISPLAY_NAME_BYTES, MAX_NAME_BYTES, check_id, check_text, compound, path_of, text,
};
use crate::setup::SetupError;

const MAX_PROPERTIES: usize = 16;
const MAX_PROPERTY_VALUES: usize = 16;
const MAX_LOOKS: usize = 256;
const MAX_LIGHT: u8 = 15;
const MAX_SECONDS_TO_BREAK: f32 = 3_600.0;
const SECONDS_PER_HARDNESS: f32 = 1.5;
const FIRST_BLOCK_NUMBER: i32 = 10_000;
const MOLANG_VERSION: i32 = 13;
const PARTICLES: i32 = 48;
const FACE_DIMMING_AND_FULL_BLOCK: i8 = 5;
const OPAQUE: i8 = 15;

pub const MAX_BLOCK_STATES: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockValue {
    Flag(bool),
    Number(i32),
}

impl From<bool> for BlockValue {
    fn from(value: bool) -> Self {
        Self::Flag(value)
    }
}

impl From<i32> for BlockValue {
    fn from(value: i32) -> Self {
        Self::Number(value)
    }
}

impl BlockValue {
    fn tag(self) -> NbtTag {
        match self {
            Self::Flag(value) => NbtTag::Byte(value.into()),
            Self::Number(value) => NbtTag::Int(value),
        }
    }

    fn condition(self, property: &str) -> String {
        match self {
            Self::Flag(true) => format!("query.block_state('{property}')"),
            Self::Flag(false) => format!("!query.block_state('{property}')"),
            Self::Number(value) => format!("query.block_state('{property}') == {value}"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockLook {
    light: Option<u8>,
    texture: Option<String>,
}

impl BlockLook {
    #[must_use]
    pub fn light(mut self, light: u8) -> Self {
        self.light = Some(light);
        self
    }

    #[must_use]
    pub fn texture(mut self, texture: &str) -> Self {
        self.texture = Some(texture.to_owned());
        self
    }

    fn components(&self) -> BTreeMap<String, NbtTag> {
        let mut components = BTreeMap::new();
        if let Some(light) = self.light {
            components.insert(
                "minecraft:light_emission".to_owned(),
                compound([("emission", NbtTag::Byte(light.min(MAX_LIGHT).cast_signed()))]),
            );
        }
        if let Some(texture) = &self.texture {
            let material = compound([
                ("ambient_occlusion", NbtTag::Float(1.0)),
                ("packed_bools", NbtTag::Byte(FACE_DIMMING_AND_FULL_BLOCK)),
                ("render_method", text("opaque")),
                ("texture", text(texture)),
                ("tint_method", text("none")),
            ]);
            let materials = compound([
                ("mappings", compound([])),
                ("materials", compound([("*", material)])),
            ]);
            let particles = compound([
                ("particle_count", NbtTag::Int(PARTICLES)),
                ("texture", text(texture)),
                ("tint_method", text("none")),
            ]);
            components.insert("minecraft:material_instances".to_owned(), materials);
            components.insert("minecraft:destruction_particles".to_owned(), particles);
        }
        components
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CustomBlock {
    pub(crate) id: String,
    name: String,
    look: BlockLook,
    seconds_to_break: f32,
    properties: Vec<(String, Vec<BlockValue>)>,
    looks: Vec<(String, BlockValue, BlockLook)>,
}

impl CustomBlock {
    #[must_use]
    pub fn new(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            name: id.to_owned(),
            look: BlockLook::default().texture(path_of(id)),
            seconds_to_break: SECONDS_PER_HARDNESS,
            properties: Vec::new(),
            looks: Vec::new(),
        }
    }

    #[must_use]
    pub fn name(mut self, name: &str) -> Self {
        name.clone_into(&mut self.name);
        self
    }

    #[must_use]
    pub fn texture(mut self, texture: &str) -> Self {
        self.look = self.look.texture(texture);
        self
    }

    #[must_use]
    pub fn light(mut self, light: u8) -> Self {
        self.look = self.look.light(light);
        self
    }

    #[must_use]
    pub fn seconds_to_break(mut self, seconds: f32) -> Self {
        self.seconds_to_break = seconds;
        self
    }

    #[must_use]
    pub fn property<V: Into<BlockValue>>(
        mut self,
        name: &str,
        values: impl IntoIterator<Item = V>,
    ) -> Self {
        let values = values.into_iter().take(MAX_PROPERTY_VALUES + 1);
        let values = values.map(Into::into).collect();
        self.properties.push((name.to_owned(), values));
        self
    }

    #[must_use]
    pub fn when(
        mut self,
        name: &str,
        value: impl Into<BlockValue>,
        look: impl FnOnce(BlockLook) -> BlockLook,
    ) -> Self {
        let look = look(BlockLook::default());
        self.looks.push((name.to_owned(), value.into(), look));
        self
    }

    pub(crate) fn check(&self) -> Result<(), SetupError> {
        let id = &self.id;
        check_id(id)?;
        check_text(id, "name", &self.name, MAX_DISPLAY_NAME_BYTES)?;
        if !(0.0..=MAX_SECONDS_TO_BREAK).contains(&self.seconds_to_break) {
            return Err(format!("{id} must take 0 to {MAX_SECONDS_TO_BREAK} seconds").into());
        }
        if self.properties.len() > MAX_PROPERTIES || self.looks.len() > MAX_LOOKS {
            return Err(format!("{id} has too many properties or looks").into());
        }
        for (index, (name, values)) in self.properties.iter().enumerate() {
            check_id(name)?;
            let is_repeated = self.properties[..index]
                .iter()
                .any(|known| known.0 == *name);
            let is_mixed = |value: &BlockValue| {
                std::mem::discriminant(value) != std::mem::discriminant(&values[0])
            };
            let has_repeated = (1..values.len()).any(|at| values[..at].contains(&values[at]));
            if values.is_empty()
                || values.len() > MAX_PROPERTY_VALUES
                || is_repeated
                || has_repeated
                || values.iter().any(is_mixed)
            {
                return Err(format!(
                    "the property {name} of {id} must appear once, with 1 to {MAX_PROPERTY_VALUES} different values of one kind"
                )
                .into());
            }
        }
        if self.state_count() > MAX_BLOCK_STATES {
            return Err(format!("{id} has more than {MAX_BLOCK_STATES} states").into());
        }
        for (name, value, _) in &self.looks {
            let mut known = self.properties.iter();
            if !known.any(|(property, values)| property == name && values.contains(value)) {
                return Err(format!("{id} has no {name} with that value").into());
            }
        }
        for look in self.looks.iter().map(|look| &look.2).chain([&self.look]) {
            if look.light.is_some_and(|light| light > MAX_LIGHT) {
                return Err(format!("the light of {id} goes from 0 to {MAX_LIGHT}").into());
            }
            if let Some(texture) = &look.texture {
                check_text(id, "texture", texture, MAX_NAME_BYTES)?;
            }
        }
        Ok(())
    }

    pub(crate) fn state_count(&self) -> usize {
        let counts = self.properties.iter().map(|(_, values)| values.len());
        counts.fold(1, usize::saturating_mul)
    }

    pub(crate) fn states(&self) -> Vec<BlockState> {
        let mut states = vec![BTreeMap::new()];
        for (name, values) in &self.properties {
            states = states
                .iter()
                .flat_map(|known| {
                    values.iter().map(move |value| {
                        let mut state = known.clone();
                        state.insert(name.clone(), value.tag());
                        state
                    })
                })
                .collect();
        }
        let named = states.into_iter().map(|states| BlockState {
            name: self.id.clone(),
            states,
        });
        named.collect()
    }

    pub(crate) fn mining(&self) -> BlockMining {
        let hardness = self.seconds_to_break / SECONDS_PER_HARDNESS;
        BlockMining {
            hardness,
            resistance: hardness,
            needs_tool: false,
            tool: None,
            speeds: Vec::new(),
        }
    }

    pub(crate) fn drops(item: ItemStack) -> Vec<DropCase> {
        vec![DropCase {
            conditions: Vec::new(),
            drops: vec![BlockDrop {
                item,
                count: DropCount::Between { min: 1, max: 1 },
                chances: Vec::new(),
            }],
        }]
    }

    pub(crate) fn entry(&self, number: i32) -> BlockEntry {
        let geometry = compound([
            ("bone_visibility", compound([])),
            ("culling", text("")),
            ("culling_layer", text("minecraft:culling_layer.undefined")),
            ("culling_shape", text("")),
            ("identifier", text("minecraft:geometry.full_block")),
            ("ignoreGeometryForIsSolid", NbtTag::Byte(0)),
            ("isV1Fullblock", NbtTag::Byte(0)),
            ("needsLegacyTopRotation", NbtTag::Byte(0)),
            ("useBlockTypeLightAbsorption", NbtTag::Byte(0)),
            ("uv_lock", NbtTag::Byte(0)),
        ]);
        let mut components = self.look.components();
        let shared = [
            ("minecraft:geometry", geometry),
            (
                "minecraft:light_dampening",
                compound([("lightLevel", NbtTag::Byte(OPAQUE))]),
            ),
            (
                "minecraft:destructible_by_mining",
                compound([("value", NbtTag::Float(self.seconds_to_break))]),
            ),
            (
                "minecraft:display_name",
                compound([("value", text(&self.name))]),
            ),
        ];
        let shared = shared.map(|(name, component)| (name.to_owned(), component));
        components.extend(shared);
        if !self.looks.is_empty() {
            components.insert(
                "minecraft:on_player_placing".to_owned(),
                compound([("triggerType", text("placement_trigger"))]),
            );
        }
        let category = compound([
            ("category", text("construction")),
            ("group", text("")),
            ("is_hidden_in_commands", NbtTag::Byte(0)),
        ]);
        let properties = self.properties.iter().map(|(name, values)| {
            let values = values.iter().map(|value| value.tag()).collect();
            compound([("name", text(name)), ("enum", NbtTag::List(values))])
        });
        let permutations = self.looks.iter().map(|(name, value, look)| {
            compound([
                ("condition", text(&value.condition(name))),
                ("components", NbtTag::Compound(look.components())),
            ])
        });
        BlockEntry {
            name: self.id.clone(),
            data: compound([
                ("components", NbtTag::Compound(components)),
                ("menu_category", category),
                ("molangVersion", NbtTag::Int(MOLANG_VERSION)),
                ("permutations", NbtTag::List(permutations.collect())),
                ("properties", NbtTag::List(properties.collect())),
                (
                    "vanilla_block_data",
                    compound([(
                        "block_id",
                        NbtTag::Int(FIRST_BLOCK_NUMBER.saturating_add(number)),
                    )]),
                ),
            ]),
        }
    }
}
