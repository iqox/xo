use std::collections::BTreeMap;

use xo_contract::{BlockAt, BlockValue};
use xo_player::{Control, EditError, MAX_FILLED_BLOCKS, PropertyValue, Terrain, WorldError, Zone};

use crate::check::{Ledger, MAX_NAME_BYTES, Unknowns, is_valid_block_pos, resolve_block};
use crate::shelf::Shelf;

const MAX_PENDING_FILLS: usize = 1_024;
const MAX_PENDING_BLOCKS: u64 = 2 * MAX_FILLED_BLOCKS;
const MAX_BLOCK_PROPERTIES: usize = 16;

pub(crate) fn block_at(
    terrain: &Terrain<'_>,
    position: [i32; 3],
    positions: Vec<[i32; 3]>,
) -> BlockAt {
    match terrain.block(position) {
        Some(block) => block_of(terrain, position, block, positions),
        None => BlockAt {
            position,
            name: String::new(),
            positions,
            properties: BTreeMap::new(),
        },
    }
}

pub(crate) fn block_of(
    terrain: &Terrain<'_>,
    position: [i32; 3],
    block: u32,
    positions: Vec<[i32; 3]>,
) -> BlockAt {
    let name = terrain.name_of(block).unwrap_or_default().to_owned();
    let properties = terrain
        .properties(block)
        .into_iter()
        .map(|(name, value)| (name, contract_value(value)))
        .collect();
    BlockAt {
        position,
        name,
        positions,
        properties,
    }
}

pub(crate) fn seen_block(terrain: &Terrain<'_>, position: [i32; 3]) -> Option<BlockAt> {
    let block = is_valid_block_pos(position)
        .then(|| terrain.block(position))
        .flatten()?;
    Some(block_of(terrain, position, block, vec![position]))
}

pub(crate) fn resolve_block_with(
    level: &Control<'_, Shelf>,
    plugin: &str,
    unknowns: &mut Unknowns,
    name: &str,
    properties: &BTreeMap<String, BlockValue>,
) -> Option<u32> {
    if name.len() > MAX_NAME_BYTES || properties.len() > MAX_BLOCK_PROPERTIES {
        return None;
    }
    let mut converted = BTreeMap::new();
    for (key, value) in properties {
        if key.len() > MAX_NAME_BYTES {
            return None;
        }
        if let BlockValue::Text(text) = value
            && text.len() > MAX_NAME_BYTES
        {
            return None;
        }
        converted.insert(key.clone(), property_value(value));
    }
    let base = resolve_block(level, plugin, unknowns, name)?;
    if converted.is_empty() {
        return Some(base);
    }
    let found = level.terrain().with_properties(base, &converted);
    if found.is_none() {
        unknowns.note(plugin, "properties of the block", name);
    }
    found
}

fn contract_value(value: PropertyValue) -> BlockValue {
    match value {
        PropertyValue::Flag(flag) => BlockValue::Flag(flag),
        PropertyValue::Number(number) => BlockValue::Number(number),
        PropertyValue::Text(text) => BlockValue::Text(text),
    }
}

fn property_value(value: &BlockValue) -> PropertyValue {
    match value {
        BlockValue::Flag(flag) => PropertyValue::Flag(*flag),
        BlockValue::Number(number) => PropertyValue::Number(*number),
        BlockValue::Text(text) => PropertyValue::Text(text.clone()),
    }
}

pub(crate) fn fill(
    level: &mut Control<'_, Shelf>,
    ledger: &mut Ledger,
    plugin: &str,
    start: u64,
    zone: Zone,
    block: u32,
) {
    let Some(left) = ledger.blocks_left.checked_sub(zone.volume()) else {
        tracing::warn!(
            plugin,
            "a plugin fills more than {MAX_FILLED_BLOCKS} blocks at once, a box was left out"
        );
        return;
    };
    ledger.blocks_left = left;
    match level.fill(zone, block) {
        Ok(()) => {}
        Err(EditError::World(WorldError::NotLoaded(_))) => {
            queue(level, ledger, plugin, start, zone, block);
        }
        Err(error) => ledger.unknowns.note_edit(plugin, error),
    }
}

pub(crate) fn finish(
    level: &mut Control<'_, Shelf>,
    ledger: &mut Ledger,
    plugin: &str,
    zone: Zone,
) {
    let key = (zone.min(), zone.max());
    let Some(blocks) = ledger.pending_fills.remove(&key) else {
        return;
    };
    for block in blocks {
        if let Err(error) = level.fill(zone, block) {
            ledger.unknowns.note_edit(plugin, error);
        }
    }
}

fn queue(
    level: &mut Control<'_, Shelf>,
    ledger: &mut Ledger,
    plugin: &str,
    start: u64,
    zone: Zone,
    block: u32,
) {
    let pending = ledger.pending_fills.iter().fold(
        (1, zone.volume()),
        |(fills, volume), ((min, max), blocks)| {
            let waiting = Zone::between(*min, *max).volume() * blocks.len() as u64;
            (fills + blocks.len(), volume + waiting)
        },
    );
    if pending.0 > MAX_PENDING_FILLS || pending.1 > MAX_PENDING_BLOCKS {
        tracing::warn!(
            plugin,
            "a plugin has too many boxes waiting for their chunks, one was left out"
        );
        return;
    }
    let key = (zone.min(), zone.max());
    if let Some(blocks) = ledger.pending_fills.get_mut(&key) {
        blocks.push(block);
        return;
    }
    let name = plugin.to_owned();
    let kept = level.once_loaded(zone, move |shelf, level| {
        shelf.finish_fill(level, &name, start, zone);
    });
    match kept {
        Ok(()) => {
            ledger.pending_fills.insert(key, vec![block]);
        }
        Err(error) => ledger.unknowns.note_edit(plugin, error),
    }
}
