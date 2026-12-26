use std::collections::BTreeSet;

use xo_contract::{
    BlockValue as ContractBlockValue, CustomBlockData, CustomItemData, Event,
    Feature as ContractFeature, Happening, Order, PACK, Question, Reply, Verdict,
};
use xo_player::{
    CustomBlock, CustomItem, Feature, MAX_CUSTOM_BLOCKS, MAX_CUSTOM_ITEMS, MAX_PACK_BYTES, Pack,
    Setup, SetupError, read_pack,
};

use crate::plugin::PluginError;
use crate::sandbox::{Sandbox, Server};

const WASM_HEADER: [u8; 8] = *b"\0asm\x01\0\0\0";
const CUSTOM_SECTION_ID: u8 = 0;
const MAX_BLOCK_PROPERTIES: usize = 16;
const MAX_PROPERTY_VALUES: usize = 16;
const MAX_BLOCK_LOOKS: usize = 256;
const MAX_ID_DISPLAY_BYTES: usize = 64;
const MAX_TEXT_FIELD_BYTES: usize = 256;

#[derive(Clone)]
pub(crate) struct PluginSetup {
    features: BTreeSet<ContractFeature>,
    items: Vec<CustomItemData>,
    blocks: Vec<CustomBlockData>,
    pack: Option<Pack>,
}

impl PluginSetup {
    pub(crate) fn with_pack(pack: Option<Pack>) -> Self {
        Self {
            features: BTreeSet::new(),
            items: Vec::new(),
            blocks: Vec::new(),
            pack,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.features.is_empty()
            && self.items.is_empty()
            && self.blocks.is_empty()
            && self.pack.is_none()
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        self.features == other.features
            && self.items == other.items
            && self.blocks == other.blocks
            && self.pack.as_ref().map(Pack::sha256) == other.pack.as_ref().map(Pack::sha256)
    }
}

struct Preparing<'a> {
    plugin: &'a str,
    setup: Setup,
    features: BTreeSet<ContractFeature>,
    items: Vec<CustomItemData>,
    blocks: Vec<CustomBlockData>,
    ignored_other: bool,
    error: Option<PluginError>,
}

impl<'a> Preparing<'a> {
    fn new(plugin: &'a str) -> Self {
        Self {
            plugin,
            setup: Setup::default(),
            features: BTreeSet::new(),
            items: Vec::new(),
            blocks: Vec::new(),
            ignored_other: false,
            error: None,
        }
    }

    fn fail(&mut self, item: &str, reason: impl Into<String>) {
        if self.error.is_none() {
            self.error = Some(PluginError::InvalidContent {
                plugin: self.plugin.to_owned(),
                item: shown_id(item),
                reason: reason.into(),
            });
        }
    }

    fn add_item(&mut self, item: CustomItemData) {
        if self.error.is_some() {
            return;
        }
        if self.items.len() >= MAX_CUSTOM_ITEMS {
            self.fail(
                &item.id,
                format!("no more than {MAX_CUSTOM_ITEMS} items can be added"),
            );
            return;
        }
        if let Err(reason) = build_item(&item)
            .and_then(|built| self.setup.item(built).map_err(|err| err.to_string()))
        {
            self.fail(&item.id, reason);
            return;
        }
        self.items.push(item);
    }

    fn add_block(&mut self, block: CustomBlockData) {
        if self.error.is_some() {
            return;
        }
        if self.blocks.len() >= MAX_CUSTOM_BLOCKS {
            self.fail(
                &block.id,
                format!("no more than {MAX_CUSTOM_BLOCKS} blocks can be added"),
            );
            return;
        }
        if let Err(reason) = build_block(&block)
            .and_then(|built| self.setup.block(built).map_err(|err| err.to_string()))
        {
            self.fail(&block.id, reason);
            return;
        }
        self.blocks.push(block);
    }
}

impl Server for Preparing<'_> {
    fn obey(&mut self, order: Order) {
        match order {
            Order::TurnOff(feature) => {
                self.features.insert(feature);
            }
            Order::AddItem(item) => self.add_item(item),
            Order::AddBlock(block) => self.add_block(block),
            _ => {
                if !self.ignored_other {
                    self.ignored_other = true;
                    tracing::warn!(
                        plugin = self.plugin,
                        "an order was left out because only setup orders work in `prepare`"
                    );
                }
            }
        }
    }

    fn answer(&mut self, _: &Question) -> Reply {
        Reply::Nothing
    }
}

pub(crate) fn extract_pack(
    plugin: &str,
    code: &[u8],
) -> Result<(Option<Pack>, usize), PluginError> {
    let Some(mut rest) = code.strip_prefix(&WASM_HEADER) else {
        return Ok((None, 0));
    };
    let mut found = None;
    while !rest.is_empty() {
        let Some((&section_id, after_id)) = rest.split_first() else {
            return Ok((None, 0));
        };
        let Some((size, after_size)) = read_u32(after_id) else {
            return Ok((None, 0));
        };
        let Ok(size) = usize::try_from(size) else {
            return Ok((None, 0));
        };
        let Some((payload, next)) = after_size.split_at_checked(size) else {
            return Ok((None, 0));
        };
        rest = next;
        if section_id != CUSTOM_SECTION_ID {
            continue;
        }
        let Some((name_len, after_name_len)) = read_u32(payload) else {
            return Ok((None, 0));
        };
        let Ok(name_len) = usize::try_from(name_len) else {
            return Ok((None, 0));
        };
        let Some((name_bytes, data)) = after_name_len.split_at_checked(name_len) else {
            return Ok((None, 0));
        };
        let Ok(name) = std::str::from_utf8(name_bytes) else {
            return Ok((None, 0));
        };
        if name != PACK {
            continue;
        }
        if found.is_some() {
            return Err(PluginError::InvalidPack {
                plugin: plugin.to_owned(),
                reason: "it has more than one resource pack".to_owned(),
            });
        }
        if data.len() > MAX_PACK_BYTES {
            return Err(PluginError::InvalidPack {
                plugin: plugin.to_owned(),
                reason: format!("it has more than {MAX_PACK_BYTES} bytes"),
            });
        }
        let pack = read_pack(data).map_err(|reason| PluginError::InvalidPack {
            plugin: plugin.to_owned(),
            reason,
        })?;
        found = Some((pack, data.len()));
    }
    Ok(match found {
        Some((pack, len)) => (Some(pack), len),
        None => (None, 0),
    })
}

pub(crate) fn run_prepare(
    sandbox: &mut Sandbox,
    plugin: &str,
    export: &str,
    pack: Option<Pack>,
) -> Result<PluginSetup, PluginError> {
    sandbox.rest()?;
    let entry = sandbox.entry(export)?;
    let mut preparing = Preparing::new(plugin);
    match sandbox.call(entry, &Happening::Event(Event::Prepare), &mut preparing)? {
        Verdict::Allow | Verdict::AllowWithoutDrops => {}
        Verdict::Deny(reason) if !reason.is_empty() => return Err(PluginError::Stopped(reason)),
        Verdict::Deny(_) => {}
        _ => return Err(PluginError::UnknownMessage),
    }
    if let Some(error) = preparing.error {
        return Err(error);
    }
    Ok(PluginSetup {
        features: preparing.features,
        items: preparing.items,
        blocks: preparing.blocks,
        pack,
    })
}

pub(crate) fn prepare_in(plugins: &[crate::Plugin], setup: &mut Setup) -> Result<(), SetupError> {
    for plugin in plugins {
        let content = plugin.setup();
        let name = plugin.name();
        for feature in &content.features {
            setup.turn_off(player_feature(*feature));
        }
        if let Some(pack) = &content.pack {
            setup.add_pack(pack.clone());
            setup.require_packs();
        }
        for item in &content.items {
            build_item(item)
                .and_then(|built| setup.item(built).map_err(|err| err.to_string()))
                .map_err(|reason| PluginError::InvalidContent {
                    plugin: name.to_owned(),
                    item: shown_id(&item.id),
                    reason,
                })?;
        }
        for block in &content.blocks {
            build_block(block)
                .and_then(|built| setup.block(built).map_err(|err| err.to_string()))
                .map_err(|reason| PluginError::InvalidContent {
                    plugin: name.to_owned(),
                    item: shown_id(&block.id),
                    reason,
                })?;
        }
    }
    Ok(())
}

pub(crate) fn check_reload(
    initial: &[crate::Plugin],
    next: &[crate::Plugin],
) -> Result<(), PluginError> {
    for plugin in next {
        let previous = initial.iter().find(|old| old.name() == plugin.name());
        match previous {
            Some(old) if !plugin.same_setup(old) => {
                return Err(PluginError::NeedsRestart(plugin.name().to_owned()));
            }
            None if plugin.has_setup() => {
                return Err(PluginError::NeedsRestart(plugin.name().to_owned()));
            }
            _ => {}
        }
    }
    Ok(())
}

fn build_item(item: &CustomItemData) -> Result<CustomItem, String> {
    if item.id.len() > MAX_ID_DISPLAY_BYTES
        || item.name.len() > MAX_TEXT_FIELD_BYTES
        || item.icon.len() > MAX_ID_DISPLAY_BYTES
    {
        return Err("its item name, display name, or icon is too long".to_owned());
    }
    Ok(CustomItem::new(&item.id)
        .name(&item.name)
        .icon(&item.icon)
        .max_stack(item.max_stack))
}

fn build_block(block: &CustomBlockData) -> Result<CustomBlock, String> {
    if block.id.len() > MAX_ID_DISPLAY_BYTES || block.name.len() > MAX_TEXT_FIELD_BYTES {
        return Err("its block name or display name is too long".to_owned());
    }
    if block.properties.len() > MAX_BLOCK_PROPERTIES || block.looks.len() > MAX_BLOCK_LOOKS {
        return Err(format!(
            "{} has too many properties or looks",
            shown_id(&block.id)
        ));
    }
    if let Some(texture) = &block.look.texture
        && texture.len() > MAX_ID_DISPLAY_BYTES
    {
        return Err(format!(
            "the texture of {} is too long",
            shown_id(&block.id)
        ));
    }
    let mut built = CustomBlock::new(&block.id)
        .name(&block.name)
        .seconds_to_break(block.seconds_to_break);
    if let Some(texture) = &block.look.texture {
        built = built.texture(texture);
    }
    if let Some(light) = block.look.light {
        built = built.light(light);
    }
    for (name, values) in &block.properties {
        if name.len() > MAX_ID_DISPLAY_BYTES || values.len() > MAX_PROPERTY_VALUES {
            return Err(format!(
                "the property {} of {} is not valid",
                shown_id(name),
                shown_id(&block.id)
            ));
        }
        let converted: Vec<xo_player::BlockValue> = values
            .iter()
            .map(player_block_value)
            .collect::<Result<_, _>>()?;
        built = built.property(name, converted);
    }
    for (name, value, look) in &block.looks {
        if name.len() > MAX_ID_DISPLAY_BYTES
            || look
                .texture
                .as_ref()
                .is_some_and(|texture| texture.len() > MAX_ID_DISPLAY_BYTES)
        {
            return Err(format!("{} has an invalid look", shown_id(&block.id)));
        }
        let value = player_block_value(value)?;
        built = built.when(name, value, |mut target| {
            if let Some(texture) = &look.texture {
                target = target.texture(texture);
            }
            if let Some(light) = look.light {
                target = target.light(light);
            }
            target
        });
    }
    Ok(built)
}

fn player_block_value(value: &ContractBlockValue) -> Result<xo_player::BlockValue, String> {
    match value {
        ContractBlockValue::Flag(flag) => Ok(xo_player::BlockValue::Flag(*flag)),
        ContractBlockValue::Number(number) => Ok(xo_player::BlockValue::Number(*number)),
        ContractBlockValue::Text(_) => {
            Err("property values must be true/false or whole numbers".to_owned())
        }
    }
}

const fn player_feature(feature: ContractFeature) -> Feature {
    match feature {
        ContractFeature::Combat => Feature::Combat,
        ContractFeature::Projectiles => Feature::Projectiles,
        ContractFeature::Hunger => Feature::Hunger,
        ContractFeature::Hazards => Feature::Hazards,
        ContractFeature::Meals => Feature::Meals,
        ContractFeature::Experience => Feature::Experience,
        ContractFeature::Crafting => Feature::Crafting,
        ContractFeature::Furnaces => Feature::Furnaces,
        ContractFeature::Enchanting => Feature::Enchanting,
        ContractFeature::Anvils => Feature::Anvils,
        ContractFeature::Liquids => Feature::Liquids,
        ContractFeature::Gravity => Feature::Gravity,
        ContractFeature::Plants => Feature::Plants,
        ContractFeature::Beds => Feature::Beds,
        ContractFeature::Frames => Feature::Frames,
        ContractFeature::Paintings => Feature::Paintings,
    }
}

fn shown_id(id: &str) -> String {
    id.chars().take(MAX_ID_DISPLAY_BYTES).collect()
}

fn read_u32(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let mut value = 0_u32;
    let mut shift = 0_u32;
    for (index, &byte) in bytes.iter().enumerate() {
        if index >= 5 {
            return None;
        }
        let low = u32::from(byte & 0x7f);
        if index == 4 && (byte & 0x80 != 0 || low > 0x0f) {
            return None;
        }
        value |= low << shift;
        if byte & 0x80 == 0 {
            return Some((value, &bytes[index + 1..]));
        }
        shift += 7;
    }
    None
}
