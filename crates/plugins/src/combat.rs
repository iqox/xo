use xo_contract::{CombatRules, ItemData, ProjectileData};
use xo_player::{
    ARMOUR_SLOTS, Cause, Combat, Control, Effect, MAX_BLAST_POWER, MAX_PROJECTILE_SPEED, PlayerId,
    Projectile,
};

use crate::check::{
    FARTHEST_BLOCK, Ledger, MAX_NAME_BYTES, MAX_STACK_COUNT, NAMESPACE, build_item, is_valid_entity,
};
use crate::shelf::Shelf;

pub(crate) const MAX_THROWN_PROJECTILES: u32 = 64;
pub(crate) const MAX_EXPLOSIONS: u32 = 8;
const MAX_PUSH: f32 = 10.0;
const MAX_COMBAT_DELAY: u32 = 72_000;
const MAX_REACH: f32 = 128.0;
const MAX_SAFE_FALL: f32 = 4_096.0;
const MAX_HARM_PER_BLOCK: f32 = 1_024.0;
const LOWEST_EXPLODE: f32 = -64.0;
const HIGHEST_EXPLODE: f32 = 4_096.0;

pub(crate) fn set_armour(
    level: &mut Control<'_, Shelf>,
    ledger: &mut Ledger,
    plugin: &str,
    id: PlayerId,
    piece: u8,
    item: Option<ItemData>,
) {
    let piece = usize::from(piece);
    if piece >= ARMOUR_SLOTS || level.player(id).is_none() {
        return;
    }
    let stack = match item {
        Some(item) => {
            let Some(stack) = build_item(
                level,
                plugin,
                &mut ledger.unknowns,
                &item,
                i32::from(MAX_STACK_COUNT),
            ) else {
                return;
            };
            Some(stack)
        }
        None => None,
    };
    if let Some(mut player) = level.player(id) {
        player.set_armour(piece, stack);
    }
}

pub(crate) fn add_effect(
    level: &mut Control<'_, Shelf>,
    ledger: &mut Ledger,
    plugin: &str,
    id: PlayerId,
    name: &str,
    amplifier: u8,
    ticks: u32,
) {
    if level.player(id).is_none() {
        return;
    }
    let short = name.strip_prefix(NAMESPACE).unwrap_or(name);
    let effect = (name.len() <= MAX_NAME_BYTES)
        .then(|| Effect::named(short))
        .flatten();
    let Some(effect) = effect else {
        ledger.unknowns.note(plugin, "effect", name);
        return;
    };
    if let Some(mut player) = level.player(id) {
        player.add_effect(effect, amplifier, u64::from(ticks));
    }
}

pub(crate) fn hurt(level: &mut Control<'_, Shelf>, id: PlayerId, amount: f32) {
    if amount.is_finite()
        && amount > 0.0
        && let Some(mut player) = level.player(id)
    {
        player.hurt(amount, Cause::Other(""));
    }
}

pub(crate) fn push(level: &mut Control<'_, Shelf>, id: PlayerId, velocity: [f32; 3]) {
    if velocity
        .iter()
        .all(|axis| axis.is_finite() && axis.abs() <= MAX_PUSH)
        && let Some(mut player) = level.player(id)
    {
        player.push(velocity);
    }
}

pub(crate) fn throw(
    level: &mut Control<'_, Shelf>,
    ledger: &mut Ledger,
    plugin: &str,
    id: PlayerId,
    data: ProjectileData,
    speed: f32,
) {
    if level.player(id).is_none()
        || !speed.is_finite()
        || !(0.0..=MAX_PROJECTILE_SPEED).contains(&speed)
        || !data.gravity.is_finite()
        || !(-1.0..=1.0).contains(&data.gravity)
        || !data.drag.is_finite()
        || !(0.0..=1.0).contains(&data.drag)
    {
        return;
    }
    if !is_valid_entity(&data.kind) {
        ledger.unknowns.note(plugin, "projectile", &data.kind);
        return;
    }
    let Some(left) = ledger.projectiles_left.checked_sub(1) else {
        ledger
            .unknowns
            .note_limit(plugin, "projectiles", MAX_THROWN_PROJECTILES);
        return;
    };
    ledger.projectiles_left = left;
    let projectile = Projectile::new(&data.kind)
        .with_gravity(data.gravity)
        .with_drag(data.drag);
    if let Some(mut player) = level.player(id) {
        player.throw(projectile, speed);
    }
}

pub(crate) fn explode(
    level: &mut Control<'_, Shelf>,
    ledger: &mut Ledger,
    plugin: &str,
    position: [f32; 3],
    power: f32,
) {
    if !is_explode_pos(position) || !power.is_finite() || power <= 0.0 || power > MAX_BLAST_POWER {
        return;
    }
    let Some(left) = ledger.explosions_left.checked_sub(1) else {
        ledger
            .unknowns
            .note_limit(plugin, "explosions", MAX_EXPLOSIONS);
        return;
    };
    ledger.explosions_left = left;
    let Some(blast) = level.explode(position, power, |_, _| true) else {
        return;
    };
    let cause = Cause::Explosion(None);
    for hit in blast.reached {
        if let Some(mut player) = level.player(hit.id) {
            let damage = player
                .session()
                .map_or(hit.damage, |session| session.resist(hit.damage, cause));
            player.hurt(damage, cause).push(hit.push);
        }
    }
}

#[allow(clippy::cast_precision_loss)]
fn is_explode_pos([x, y, z]: [f32; 3]) -> bool {
    let farthest = FARTHEST_BLOCK as f32;
    x.is_finite()
        && y.is_finite()
        && z.is_finite()
        && x.abs() <= farthest
        && z.abs() <= farthest
        && (LOWEST_EXPLODE..=HIGHEST_EXPLODE).contains(&y)
}

pub(crate) fn set_combat(level: &mut Control<'_, Shelf>, rules: Option<CombatRules>) {
    let Some(rules) = rules else {
        level.set_combat(None);
        return;
    };
    if !is_valid_combat(&rules) {
        return;
    }
    let mut combat = Combat::default();
    if let Some(ticks) = rules.delay {
        combat = combat.delay(u64::from(ticks));
    }
    if let Some([horizontal, vertical]) = rules.push {
        combat = combat.push(horizontal, vertical);
    }
    if let Some(blocks) = rules.reach {
        combat = combat.reach(blocks);
    }
    if let Some(has_fall_damage) = rules.has_fall_damage {
        combat = combat.fall_damage(has_fall_damage);
    }
    if let Some([safe_blocks, harm_per_block]) = rules.falls {
        combat = combat.falls(safe_blocks, harm_per_block);
    }
    if let Some(keeps_items) = rules.keeps_items {
        combat = combat.keep_items(keeps_items);
    }
    if let Some(respawns_at_once) = rules.respawns_at_once {
        combat = combat.instant_respawn(respawns_at_once);
    }
    level.set_combat(combat);
}

fn is_valid_combat(rules: &CombatRules) -> bool {
    let is_within = |value: f32, most: f32| (0.0..=most).contains(&value);
    rules.delay.is_none_or(|ticks| ticks <= MAX_COMBAT_DELAY)
        && rules
            .push
            .is_none_or(|push| push.iter().all(|axis| is_within(*axis, MAX_PUSH)))
        && rules
            .reach
            .is_none_or(|blocks| is_within(blocks, MAX_REACH))
        && rules.falls.is_none_or(|[safe_blocks, harm_per_block]| {
            is_within(safe_blocks, MAX_SAFE_FALL) && is_within(harm_per_block, MAX_HARM_PER_BLOCK)
        })
}
