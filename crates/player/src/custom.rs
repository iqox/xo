use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_protocol::{
    CreativeContent, CreativeGroup, CreativeItem, ItemEntry, ItemStack, SpawnCatalog, block_hash,
};

use crate::custom_block::CustomBlock;
use crate::setup::SetupError;

pub const MAX_CUSTOM_ITEMS: usize = 1_024;
pub const MAX_CUSTOM_BLOCKS: usize = 1_024;
pub const MAX_CUSTOM_STATES: usize = 16_384;
pub(crate) const MAX_NAME_BYTES: usize = 64;
pub(crate) const MAX_DISPLAY_NAME_BYTES: usize = 256;
const MAX_STACK: u8 = 64;
const FIRST_CUSTOM_ID: i16 = 1_000;
const DATA_DRIVEN: i32 = 1;
const BLOCK_ITEM: i32 = 2;
const BLOCKS_TAB: u8 = 1;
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

#[derive(Clone, Debug, Default)]
pub(crate) struct CustomContent {
    items: BTreeMap<String, CustomItem>,
    blocks: BTreeMap<String, CustomBlock>,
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

    pub(crate) fn add_block(&mut self, block: CustomBlock) -> Result<(), SetupError> {
        block.check()?;
        self.check_new(&block.id)?;
        if self.blocks.len() == MAX_CUSTOM_BLOCKS {
            return Err(format!("no more than {MAX_CUSTOM_BLOCKS} blocks can be added").into());
        }
        let states = self.blocks.values().chain([&block]);
        if states.map(CustomBlock::state_count).sum::<usize>() > MAX_CUSTOM_STATES {
            return Err(format!("the blocks have more than {MAX_CUSTOM_STATES} states").into());
        }
        self.blocks.insert(block.id.clone(), block);
        Ok(())
    }

    fn check_new(&self, id: &str) -> Result<(), SetupError> {
        if self.items.contains_key(id) || self.blocks.contains_key(id) {
            return Err(format!("{id} was already added").into());
        }
        Ok(())
    }

    pub(crate) fn complete(&self, catalog: &mut SpawnCatalog) -> Result<(), SetupError> {
        let ids: BTreeSet<&str> = self
            .items
            .keys()
            .chain(self.blocks.keys())
            .map(String::as_str)
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        let highest = catalog.items.iter().map(|item| item.runtime_id).max();
        let first = highest.map_or(FIRST_CUSTOM_ID, |id| {
            id.saturating_add(1).max(FIRST_CUSTOM_ID)
        });
        let numbers: BTreeMap<&str, i16> = ids.iter().copied().zip(first..=i16::MAX).collect();
        if numbers.len() < ids.len() {
            return Err("there are no numbers left for more items".into());
        }
        let number_of = |id: &str| numbers.get(id).copied().unwrap_or_default();

        let mut entries = Vec::with_capacity(ids.len());
        let mut items = Vec::with_capacity(self.items.len());
        let stack_sizes = Arc::make_mut(&mut catalog.stack_sizes);
        for item in self.items.values() {
            let runtime_id = number_of(&item.id);
            entries.push(item.entry(runtime_id));
            items.push(created(runtime_id, 0));
            stack_sizes.set(runtime_id.into(), item.max_stack);
        }
        let mut blocks = Vec::with_capacity(self.blocks.len());
        let mut described = Vec::with_capacity(self.blocks.len());
        let palette = Arc::make_mut(&mut catalog.blocks);
        let mining = Arc::make_mut(&mut catalog.mining);
        for (block, number) in self.blocks.values().zip(0..) {
            let mut default = None;
            for state in block.states() {
                let hash = block_hash(&state.name, &state.states)?;
                if !palette.insert(hash, state) {
                    return Err(format!("{} has the same number as another block", block.id).into());
                }
                default.get_or_insert(hash);
            }
            let runtime_id = number_of(&block.id);
            let item = created(runtime_id, default.unwrap_or_default().cast_signed());
            mining.set(&block.id, block.mining(), CustomBlock::drops(item.clone()));
            entries.push(block_item(&block.id, runtime_id));
            described.push(block.entry(number));
            blocks.push(item);
        }
        entries.sort_by_key(|entry| entry.runtime_id);
        let creative = Arc::make_mut(&mut catalog.creative);
        show_in_creative(creative, BLOCKS_TAB, blocks)?;
        show_in_creative(creative, ITEMS_TAB, items)?;
        catalog.items = catalog.items.iter().cloned().chain(entries).collect();
        catalog.custom_blocks = described.into();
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
    if items.is_empty() {
        return Ok(());
    }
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

fn block_item(id: &str, runtime_id: i16) -> ItemEntry {
    ItemEntry {
        name: id.to_owned(),
        runtime_id,
        component_based: false,
        version: BLOCK_ITEM,
        data: compound([]),
    }
}

pub(crate) fn path_of(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, path)| path)
}

pub(crate) fn check_id(id: &str) -> Result<(), SetupError> {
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

pub(crate) fn check_text(
    id: &str,
    what: &str,
    text: &str,
    max_bytes: usize,
) -> Result<(), SetupError> {
    if text.is_empty() || text.len() > max_bytes || text.chars().any(char::is_control) {
        return Err(format!("the {what} of {id} must have 1 to {max_bytes} bytes").into());
    }
    Ok(())
}

pub(crate) fn text(text: &str) -> NbtTag {
    NbtTag::String(text.to_owned())
}

pub(crate) fn compound<const N: usize>(fields: [(&str, NbtTag); N]) -> NbtTag {
    let fields = fields.into_iter();
    NbtTag::Compound(fields.map(|(name, tag)| (name.to_owned(), tag)).collect())
}
