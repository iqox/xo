use xo_contract::{BlockLookData, CustomBlockData, CustomItemData, Order};
pub use xo_contract::{BlockValue, Feature};

use crate::wire::order;

const MAX_STACK: u8 = 64;
const SECONDS_PER_HARDNESS: f32 = 1.5;
const MAX_PROPERTY_VALUES: usize = 16;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CustomItem(CustomItemData);

impl CustomItem {
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        let icon = path_of(&id).to_owned();
        Self(CustomItemData {
            name: id.clone(),
            id,
            icon,
            max_stack: MAX_STACK,
        })
    }

    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.0.name = name.into();
        self
    }

    #[must_use]
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.0.icon = icon.into();
        self
    }

    #[must_use]
    pub fn max_stack(mut self, max_stack: u8) -> Self {
        self.0.max_stack = max_stack;
        self
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Look(BlockLookData);

impl Look {
    #[must_use]
    pub fn light(mut self, light: u8) -> Self {
        self.0.light = Some(light);
        self
    }

    #[must_use]
    pub fn texture(mut self, texture: impl Into<String>) -> Self {
        self.0.texture = Some(texture.into());
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CustomBlock(CustomBlockData);

impl CustomBlock {
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        let look = Look::default().texture(path_of(&id)).0;
        Self(CustomBlockData {
            name: id.clone(),
            id,
            look,
            seconds_to_break: SECONDS_PER_HARDNESS,
            properties: Vec::new(),
            looks: Vec::new(),
        })
    }

    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.0.name = name.into();
        self
    }

    #[must_use]
    pub fn texture(mut self, texture: impl Into<String>) -> Self {
        self.0.look.texture = Some(texture.into());
        self
    }

    #[must_use]
    pub fn light(mut self, light: u8) -> Self {
        self.0.look.light = Some(light);
        self
    }

    #[must_use]
    pub fn seconds_to_break(mut self, seconds: f32) -> Self {
        self.0.seconds_to_break = seconds;
        self
    }

    #[must_use]
    pub fn property<V: Into<BlockValue>>(
        mut self,
        name: impl Into<String>,
        values: impl IntoIterator<Item = V>,
    ) -> Self {
        let values = values
            .into_iter()
            .take(MAX_PROPERTY_VALUES + 1)
            .map(|value| value.into())
            .collect();
        self.0.properties.push((name.into(), values));
        self
    }

    #[must_use]
    pub fn when(
        mut self,
        name: impl Into<String>,
        value: impl Into<BlockValue>,
        look: impl FnOnce(Look) -> Look,
    ) -> Self {
        let look = look(Look::default()).0;
        self.0.looks.push((name.into(), value.into(), look));
        self
    }
}

pub fn turn_off(feature: Feature) {
    order(Order::TurnOff(feature));
}

pub fn add_item(item: CustomItem) {
    order(Order::AddItem(item.0));
}

pub fn add_block(block: CustomBlock) {
    order(Order::AddBlock(block.0));
}

fn path_of(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, path)| path)
}

#[macro_export]
macro_rules! resource_pack {
    ($path:literal) => {
        const _: () = {
            #[used]
            #[unsafe(link_section = "xo1:pack")]
            static PACK: [u8; ::core::include_bytes!($path).len()] = *::core::include_bytes!($path);
        };
    };
}
