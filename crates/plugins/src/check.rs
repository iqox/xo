use std::collections::{BTreeMap, BTreeSet};

use xo_contract::{ItemData, Mode};
use xo_player::{
    Control, EditError, Enchantment, GameMode, ItemStack, MAX_FILLED_BLOCKS, Owner, PlayerId,
    WorldError, enchantment_name, enchantment_named,
};

use crate::bots::CachedSkin;
use crate::combat::{MAX_EXPLOSIONS, MAX_THROWN_PROJECTILES};
use crate::shelf::Shelf;

pub(crate) const MAX_TEXT_BYTES: usize = 4_096;
pub(crate) const MAX_SCREEN_TEXT_BYTES: usize = 256;
pub(crate) const MAX_NAME_BYTES: usize = 128;
pub(crate) const MAX_ENCHANTMENTS: usize = Enchantment::ALL.len();
pub(crate) const MAX_STACK_COUNT: u16 = 64;
pub(crate) const FARTHEST_BLOCK: i32 = 30_000_000;
const LOWEST_Y: f32 = -64.0;
const HIGHEST_Y: f32 = 4_096.0;
const MAX_LOGGED_UNKNOWNS: usize = 64;
const MAX_CLOSED_MENUS: usize = 64;
const MAX_FAILED_DATA: usize = 1_024;
pub(crate) const NAMESPACE: &str = "minecraft:";

#[derive(Default)]
pub(crate) struct Unknowns(BTreeSet<(&'static str, String)>);

pub(crate) struct Ledger {
    pub(crate) timers: BTreeSet<(u64, u32)>,
    pub(crate) unknowns: Unknowns,
    pub(crate) blocks_left: u64,
    pub(crate) projectiles_left: u32,
    pub(crate) explosions_left: u32,
    pub(crate) open_menus: BTreeMap<PlayerId, u32>,
    pub(crate) closed_menus: Vec<(PlayerId, u32)>,
    pub(crate) pending_fills: BTreeMap<([i32; 3], [i32; 3]), Vec<u32>>,
    pub(crate) departing: Option<(PlayerId, Owner)>,
    pub(crate) waiting_data: usize,
    pub(crate) failed_data: Vec<u32>,
    pub(crate) bots: BTreeSet<PlayerId>,
    pub(crate) last_skin: Option<CachedSkin>,
}

impl Ledger {
    pub(crate) fn new() -> Self {
        Self {
            timers: BTreeSet::new(),
            unknowns: Unknowns::default(),
            blocks_left: MAX_FILLED_BLOCKS,
            projectiles_left: MAX_THROWN_PROJECTILES,
            explosions_left: MAX_EXPLOSIONS,
            open_menus: BTreeMap::new(),
            closed_menus: Vec::new(),
            pending_fills: BTreeMap::new(),
            departing: None,
            waiting_data: 0,
            failed_data: Vec::new(),
            bots: BTreeSet::new(),
            last_skin: None,
        }
    }

    pub(crate) fn note_closed(&mut self, player: PlayerId, menu: u32) {
        if self.closed_menus.len() < MAX_CLOSED_MENUS {
            self.closed_menus.push((player, menu));
        }
    }

    pub(crate) fn note_failed_data(&mut self, request: u32) {
        if self.failed_data.len() < MAX_FAILED_DATA {
            self.failed_data.push(request);
        }
    }

    pub(crate) fn clear_state(&mut self) {
        self.timers.clear();
        self.open_menus.clear();
        self.closed_menus.clear();
        self.pending_fills.clear();
        self.waiting_data = 0;
        self.failed_data.clear();
        self.last_skin = None;
    }
}

impl Unknowns {
    pub(crate) fn note(&mut self, plugin: &str, kind: &'static str, name: &str) {
        if self.0.len() >= MAX_LOGGED_UNKNOWNS {
            return;
        }
        let shown: String = name.chars().take(MAX_NAME_BYTES).collect();
        let key = (kind, shown);
        if self.0.contains(&key) {
            return;
        }
        tracing::warn!(plugin, "unknown {kind} `{}`", key.1.escape_debug());
        self.0.insert(key);
    }

    pub(crate) fn note_refusal(&mut self, plugin: &str, reason: &str) {
        if self.0.len() < MAX_LOGGED_UNKNOWNS && self.0.insert(("data", reason.to_owned())) {
            tracing::warn!(plugin, "saved data: {reason}");
        }
    }

    pub(crate) fn note_limit(&mut self, plugin: &str, kind: &'static str, limit: u32) {
        if self.0.len() < MAX_LOGGED_UNKNOWNS && self.0.insert(("limit", kind.to_owned())) {
            tracing::warn!(
                plugin,
                "a plugin did more than {limit} {kind} in one tick, one was left out"
            );
        }
    }

    pub(crate) fn note_outside_prepare(&mut self, plugin: &str) {
        if self.0.len() < MAX_LOGGED_UNKNOWNS && self.0.insert(("setup", String::new())) {
            tracing::warn!(plugin, "setup orders only work in `prepare`");
        }
    }

    pub(crate) fn note_skin(&mut self, plugin: &str) {
        if self.0.len() < MAX_LOGGED_UNKNOWNS && self.0.insert(("skin", String::new())) {
            tracing::warn!(
                plugin,
                "a bot skin must be 64 by 64 RGBA pixels (16384 bytes)"
            );
        }
    }

    pub(crate) fn note_edit(&mut self, plugin: &str, error: EditError) {
        if self.0.len() >= MAX_LOGGED_UNKNOWNS {
            return;
        }
        let kind = match error {
            EditError::World(WorldError::OutOfBounds(_)) => "out_of_bounds",
            EditError::World(WorldError::Protected(_)) => "protected",
            EditError::World(WorldError::NotLoaded(_)) => "not_loaded",
            EditError::UnknownBlock(_) => "unknown_block",
            EditError::TooManyBlocks(_) => "too_many_blocks",
            EditError::TooManyColumns => "too_many_columns",
            EditError::TooManyChanges(_) => "too_many_changes",
        };
        if self.0.insert(("edit", kind.to_owned())) {
            tracing::warn!(plugin, "{error}");
        }
    }
}

#[allow(clippy::cast_precision_loss)]
pub(crate) fn is_valid_world_pos([x, y, z]: [f32; 3]) -> bool {
    let farthest = FARTHEST_BLOCK as f32;
    x.is_finite()
        && y.is_finite()
        && z.is_finite()
        && x.abs() <= farthest
        && z.abs() <= farthest
        && (LOWEST_Y..=HIGHEST_Y).contains(&y)
}

pub(crate) fn is_valid_block_pos(position: [i32; 3]) -> bool {
    let range = -FARTHEST_BLOCK..=FARTHEST_BLOCK;
    range.contains(&position[0]) && range.contains(&position[2])
}

pub(crate) fn is_valid_sound(name: &str) -> bool {
    let is_word = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_'))
    };
    name.len() <= MAX_NAME_BYTES && name.split('.').all(is_word)
}

pub(crate) fn is_valid_entity(name: &str) -> bool {
    let is_part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_'))
    };
    if name.len() > MAX_NAME_BYTES {
        return false;
    }
    match name.split_once(':') {
        Some((space, short)) => is_part(space) && is_part(short),
        None => is_part(name),
    }
}

pub(crate) fn resolve_item(
    level: &Control<'_, Shelf>,
    plugin: &str,
    unknowns: &mut Unknowns,
    name: &str,
) -> Option<ItemStack> {
    let item = (name.len() <= MAX_NAME_BYTES)
        .then(|| level.item(name, 1))
        .flatten();
    if item.is_none() {
        unknowns.note(plugin, "item", name);
    }
    item
}

pub(crate) fn resolve_block(
    level: &Control<'_, Shelf>,
    plugin: &str,
    unknowns: &mut Unknowns,
    name: &str,
) -> Option<u32> {
    let block = (name.len() <= MAX_NAME_BYTES)
        .then(|| level.block(name))
        .flatten();
    if block.is_none() {
        unknowns.note(plugin, "block", name);
    }
    block
}

pub(crate) fn build_item(
    level: &Control<'_, Shelf>,
    plugin: &str,
    unknowns: &mut Unknowns,
    item: &ItemData,
    max_count: i32,
) -> Option<ItemStack> {
    if item.count == 0
        || i32::from(item.count) > max_count
        || item.enchantments.len() > MAX_ENCHANTMENTS
        || item
            .display_name
            .as_ref()
            .is_some_and(|name| name.len() > MAX_SCREEN_TEXT_BYTES)
    {
        return None;
    }
    let Some(mut stack) = (item.name.len() <= MAX_NAME_BYTES)
        .then(|| level.item(&item.name, item.count))
        .flatten()
    else {
        unknowns.note(plugin, "item", &item.name);
        return None;
    };
    if let Some(name) = &item.display_name {
        stack = stack.named(name);
    }
    if item.unbreakable {
        stack = stack.unbreakable();
    }
    for (name, level) in &item.enchantments {
        let short = name.strip_prefix(NAMESPACE).unwrap_or(name);
        let enchantment = (name.len() <= MAX_NAME_BYTES)
            .then(|| enchantment_named(short))
            .flatten();
        match enchantment {
            Some(enchantment) if *level > 0 => {
                stack = stack.enchanted(enchantment, *level);
            }
            Some(_) => {}
            None => unknowns.note(plugin, "enchantment", name),
        }
    }
    Some(stack)
}

pub(crate) fn item_data(stack: &ItemStack, name: Option<&str>) -> Option<ItemData> {
    let name = name?.to_owned();
    let display_name = stack.custom_name().map(str::to_owned);
    let unbreakable = stack.is_unbreakable();
    let enchantments = stack
        .enchantments()
        .into_iter()
        .filter_map(|(enchantment, level)| Some((enchantment_name(enchantment)?.to_owned(), level)))
        .collect();
    Some(ItemData {
        name,
        count: stack.count,
        display_name,
        unbreakable,
        enchantments,
    })
}

pub(crate) const fn game_mode(mode: Mode) -> GameMode {
    match mode {
        Mode::Survival => GameMode::Survival,
        Mode::Creative => GameMode::Creative,
        Mode::Adventure => GameMode::Adventure,
        Mode::Spectator => GameMode::Spectator,
    }
}

pub(crate) const fn contract_mode(mode: GameMode) -> Mode {
    match mode {
        GameMode::Survival => Mode::Survival,
        GameMode::Creative => Mode::Creative,
        GameMode::Adventure => Mode::Adventure,
        GameMode::Spectator => Mode::Spectator,
    }
}
