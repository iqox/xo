use xo_player::{Control, EditError, MAX_FILLED_BLOCKS, WorldError, Zone};

use crate::check::Ledger;
use crate::shelf::Shelf;

const MAX_PENDING_FILLS: usize = 1_024;
const MAX_PENDING_BLOCKS: u64 = 2 * MAX_FILLED_BLOCKS;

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
    let kept = level.keep_loaded(zone, move |shelf, level| {
        shelf.finish_fill(level, &name, start, zone);
    });
    match kept {
        Ok(()) => {
            ledger.pending_fills.insert(key, vec![block]);
        }
        Err(error) => ledger.unknowns.note_edit(plugin, error),
    }
}
