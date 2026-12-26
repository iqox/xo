use std::sync::{Arc, LazyLock};

use xo_contract::{BotData, BotSkin, Steering as ContractSteering};
use xo_player::{Control, PlayerId, Puppet, Skin, Steering};

use crate::check::{Ledger, MAX_NAME_BYTES, MAX_SCREEN_TEXT_BYTES, is_valid_world_pos};
use crate::shelf::Shelf;

const SKIN_SIDE: u32 = 64;
const SKIN_BYTES: usize = 64 * 64 * 4;
static DEFAULT_SKIN: LazyLock<Arc<Skin>> = LazyLock::new(Arc::default);

pub(crate) struct CachedSkin {
    pixels: Vec<u8>,
    slim: bool,
    skin: Arc<Skin>,
}

pub(crate) fn spawn(
    level: &mut Control<'_, Shelf>,
    ledger: &mut Ledger,
    plugin: &str,
    data: BotData,
) -> Option<PlayerId> {
    if data.name.is_empty()
        || data.name.len() > MAX_NAME_BYTES
        || !data.yaw.is_finite()
        || data
            .name_tag
            .as_ref()
            .is_some_and(|tag| tag.len() > MAX_SCREEN_TEXT_BYTES)
        || data.position.is_some_and(|pos| !is_valid_world_pos(pos))
    {
        return None;
    }
    let skin = resolve_skin(ledger, plugin, data.skin);
    let mut puppet = Puppet::new(data.name, skin)
        .facing(data.yaw)
        .delay(u64::from(data.delay));
    if let Some(tag) = data.name_tag {
        puppet = puppet.name_tag(tag);
    }
    if let Some(position) = data.position {
        puppet = puppet.at(position);
    }
    let id = level.add_puppet(puppet).ok()?;
    ledger.bots.insert(id);
    Some(id)
}

pub(crate) fn steer(
    level: &mut Control<'_, Shelf>,
    ledger: &Ledger,
    id: PlayerId,
    steering: ContractSteering,
) {
    if !ledger.bots.contains(&id) {
        return;
    }
    let numbers = [
        steering.forward,
        steering.sideways,
        steering.pitch,
        steering.yaw,
    ];
    if !numbers.iter().all(|value| value.is_finite()) {
        return;
    }
    level.steer(
        id,
        Steering {
            forward: steering.forward,
            sideways: steering.sideways,
            jump: steering.jump,
            sprint: steering.sprint,
            sneak: steering.sneak,
            pitch: steering.pitch,
            yaw: steering.yaw,
        },
    );
}

pub(crate) fn swing(level: &mut Control<'_, Shelf>, ledger: &Ledger, id: PlayerId) {
    if ledger.bots.contains(&id) {
        level.click(id);
    }
}

pub(crate) fn remove(level: &mut Control<'_, Shelf>, ledger: &mut Ledger, id: PlayerId) {
    if ledger.bots.remove(&id) {
        level.remove_puppet(id);
    }
}

fn resolve_skin(ledger: &mut Ledger, plugin: &str, skin: BotSkin) -> Arc<Skin> {
    match skin {
        BotSkin::Default => Arc::clone(&DEFAULT_SKIN),
        BotSkin::Invalid => {
            ledger.unknowns.note_skin(plugin);
            Arc::clone(&DEFAULT_SKIN)
        }
        BotSkin::Pixels { pixels, slim } => {
            if pixels.len() != SKIN_BYTES {
                ledger.unknowns.note_skin(plugin);
                return Arc::clone(&DEFAULT_SKIN);
            }
            if let Some(cached) = &ledger.last_skin
                && cached.slim == slim
                && cached.pixels == pixels
            {
                return Arc::clone(&cached.skin);
            }
            match Skin::from_pixels(SKIN_SIDE, SKIN_SIDE, pixels.clone(), slim) {
                Ok(built) => {
                    let built = Arc::new(built);
                    ledger.last_skin = Some(CachedSkin {
                        pixels,
                        slim,
                        skin: Arc::clone(&built),
                    });
                    built
                }
                Err(_) => {
                    ledger.unknowns.note_skin(plugin);
                    Arc::clone(&DEFAULT_SKIN)
                }
            }
        }
    }
}
