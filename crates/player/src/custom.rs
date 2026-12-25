use std::collections::BTreeMap;
use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_protocol::{
    CreativeContent, CreativeGroup, CreativeItem, ItemEntry, ItemStack, SpawnCatalog,
};

use crate::setup::SetupError;

pub const MAX_CUSTOM_ITEMS: usize = 1_024;
const MAX_NAME_BYTES: usize = 64;
const MAX_DISPLAY_NAME_BYTES: usize = 256;
const MAX_STACK: u8 = 64;
const FIRST_CUSTOM_ID: i16 = 1_000;
const DATA_DRIVEN: i32 = 1;
const ITEMS_TAB: u8 = 4;
const GAME_NAMESPACE: &str = "minecraft";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CustomItem {
    id: String,
    name: String,
    icon: String,
    max_stack: u8,
}

impl CustomItem {
    #[must_use]
    pub fn new(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            name: id.to_owned(),
            icon: path_of(id).to_owned(),
            max_stack: MAX_STACK,
        }
    }

    #[must_use]
    pub fn name(mut self, name: &str) -> Self {
        name.clone_into(&mut self.name);
        self
    }

    #[must_use]
    pub fn icon(mut self, icon: &str) -> Self {
        icon.clone_into(&mut self.icon);
        self
    }

    #[must_use]
    pub fn max_stack(mut self, max_stack: u8) -> Self {
        self.max_stack = max_stack;
        self
    }

    fn check(&self) -> Result<(), SetupError> {
        check_id(&self.id)?;
        check_text(&self.id, "name", &self.name, MAX_DISPLAY_NAME_BYTES)?;
        check_text(&self.id, "icon", &self.icon, MAX_NAME_BYTES)?;
        if !(1..=MAX_STACK).contains(&self.max_stack) {
            return Err(format!("{} must stack from 1 to {MAX_STACK}", self.id).into());
        }
        Ok(())
    }

    fn entry(&self, runtime_id: i16) -> ItemEntry {
        let icon = compound([("textures", compound([("default", text(&self.icon))]))]);
        let properties = compound([
            ("minecraft:icon", icon),
            ("creative_category", NbtTag::Int(ITEMS_TAB.into())),
            ("creative_group", text("")),
            ("max_stack_size", NbtTag::Int(self.max_stack.into())),
        ]);
        let components = compound([
            ("item_properties", properties),
            (
                "minecraft:display_name",
                compound([("value", text(&self.name))]),
            ),
        ]);
        ItemEntry {
            name: self.id.clone(),
            runtime_id,
            component_based: true,
            version: DATA_DRIVEN,
            data: compound([("components", components)]),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct CustomContent {
    items: BTreeMap<String, CustomItem>,
}

impl CustomContent {
    pub(crate) fn add_item(&mut self, item: CustomItem) -> Result<(), SetupError> {
        item.check()?;
        self.check_new(&item.id)?;
        if self.items.len() == MAX_CUSTOM_ITEMS {
            return Err(format!("no more than {MAX_CUSTOM_ITEMS} items can be added").into());
        }
        self.items.insert(item.id.clone(), item);
        Ok(())
    }

    fn check_new(&self, id: &str) -> Result<(), SetupError> {
        if self.items.contains_key(id) {
            return Err(format!("{id} was already added").into());
        }
        Ok(())
    }

    pub(crate) fn complete(&self, catalog: &mut SpawnCatalog) -> Result<(), SetupError> {
        if self.items.is_empty() {
            return Ok(());
        }
        let highest = catalog.items.iter().map(|item| item.runtime_id).max();
        let first = highest.map_or(FIRST_CUSTOM_ID, |id| {
            id.saturating_add(1).max(FIRST_CUSTOM_ID)
        });
        let mut entries = Vec::with_capacity(self.items.len());
        let mut made = Vec::with_capacity(self.items.len());
        for (item, runtime_id) in self.items.values().zip(first..=i16::MAX) {
            entries.push(item.entry(runtime_id));
            made.push(created(runtime_id, 0));
            Arc::make_mut(&mut catalog.stack_sizes).set(runtime_id.into(), item.max_stack);
        }
        if entries.len() < self.items.len() {
            return Err("there are no numbers left for more items".into());
        }
        show_in_creative(Arc::make_mut(&mut catalog.creative), ITEMS_TAB, made)?;
        catalog.items = catalog.items.iter().cloned().chain(entries).collect();
        Ok(())
    }
}

fn created(runtime_id: i16, block_runtime_id: i32) -> ItemStack {
    ItemStack {
        network_id: runtime_id.into(),
        count: 1,
        block_runtime_id,
        ..ItemStack::empty()
    }
}

fn show_in_creative(
    creative: &mut CreativeContent,
    category: u8,
    items: Vec<ItemStack>,
) -> Result<(), SetupError> {
    let group_index = u32::try_from(creative.groups.len())?;
    let last = creative.items.last().map_or(0, |item| item.network_id);
    creative.groups.push(CreativeGroup {
        category,
        name: String::new(),
        icon: ItemStack::empty(),
    });
    let numbered = items.into_iter().zip(last.saturating_add(1)..);
    creative
        .items
        .extend(numbered.map(|(item, network_id)| CreativeItem {
            network_id,
            item,
            group_index,
        }));
    Ok(())
}

fn path_of(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, path)| path)
}

fn check_id(id: &str) -> Result<(), SetupError> {
    let is_word = |word: &str| {
        !word.is_empty()
            && word
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_'))
    };
    let is_valid = id.len() <= MAX_NAME_BYTES
        && id.split_once(':').is_some_and(|(namespace, path)| {
            namespace != GAME_NAMESPACE && is_word(namespace) && is_word(path)
        });
    if is_valid {
        Ok(())
    } else {
        Err(format!(
            "`{id}` is not a valid name: use `yours:name`, with small letters, numbers and `_`"
        )
        .into())
    }
}

fn check_text(id: &str, what: &str, text: &str, max_bytes: usize) -> Result<(), SetupError> {
    if text.is_empty() || text.len() > max_bytes || text.chars().any(char::is_control) {
        return Err(format!("the {what} of {id} must have 1 to {max_bytes} bytes").into());
    }
    Ok(())
}

fn text(text: &str) -> NbtTag {
    NbtTag::String(text.to_owned())
}

fn compound<const N: usize>(fields: [(&str, NbtTag); N]) -> NbtTag {
    let fields = fields.into_iter();
    NbtTag::Compound(fields.map(|(name, tag)| (name.to_owned(), tag)).collect())
}
