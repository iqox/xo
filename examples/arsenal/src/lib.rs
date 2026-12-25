#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use xo_server::api::{
    Access, Call, Caller, Cause, Click, Command, Control, Effect, Feature, Impact, ItemStack,
    Level, Module, PlayerId, Projectile, Reply, Setup, SetupError, Sound, Struck, seconds,
};

const KIT: [(&str, u16); 9] = [
    ("snowball", 16),
    ("ender_pearl", 16),
    ("bow", 1),
    ("fire_charge", 16),
    ("golden_apple", 8),
    ("arrow", 64),
    ("white_wool", 64),
    ("stone_sword", 1),
    ("bread", 16),
];
const THROWN: [&str; 3] = ["snowball", "ender_pearl", "fire_charge"];
const THROW_SPEED: f32 = 1.5;
const ARROW_SPEED: f32 = 3.0;
const FULL_DRAW_TICKS: f32 = 20.0;
const WEAKEST_SHOT: f32 = 0.1;
const DAMAGE_PER_SPEED: f32 = 2.0;
const PEARL_TICKS: u32 = 60;
const FIREBALL_POWER: f32 = 2.0;
const SNOWBALL_PUSH: f32 = 0.35;
const RISE: f32 = 0.4;

#[derive(Default)]
pub struct Arsenal;

#[must_use]
pub fn module() -> Arsenal {
    Arsenal
}

impl Module for Arsenal {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.turn_off(Feature::Projectiles);
        Ok(())
    }

    fn commands(&self) -> Vec<Command> {
        vec![Command {
            name: "arsenal",
            aliases: &[],
            description: "Gives snowballs, pearls, fireballs, and a bow",
            access: Access::Player,
            overloads: vec![vec![]],
        }]
    }

    fn run(
        &mut self,
        level: &mut Control<'_, Self>,
        caller: Caller,
        _: &Call,
    ) -> Result<Vec<Reply>, Reply> {
        let Caller::Player(id) = caller else {
            return Err(Reply::failed("Only players can carry items"));
        };
        let kit = KIT.map(|(name, count)| level.item(name, count));
        if let Some(mut player) = level.player(id) {
            for (slot, item) in kit.into_iter().enumerate() {
                player.set_item(slot, item);
            }
            player.set_food(19);
        }
        Ok(Vec::new())
    }

    fn clicked(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: Click) {
        let Some(name) = THROWN.into_iter().find(|name| holds(level, id, name)) else {
            return;
        };
        let Some(mut player) = level.player(id) else {
            return;
        };
        if player.is_cooling_down(name) || !player.take_item(name, 1) {
            return;
        }
        let projectile = match name {
            "fire_charge" => Projectile::new("fireball").with_gravity(0.0).with_drag(0.0),
            name => Projectile::new(name),
        };
        player.throw(projectile, THROW_SPEED);
        player.play_sound(&Sound::new("random.bow"));
        if name == "ender_pearl" {
            player.cool_down(name, PEARL_TICKS);
        }
    }

    fn released(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &ItemStack, ticks: u8) {
        if !holds(level, id, "bow") {
            return;
        }
        let drawn = f32::from(ticks) / FULL_DRAW_TICKS;
        let force = ((drawn * drawn + drawn * 2.0) / 3.0).min(1.0);
        if let Some(mut player) = level.player(id)
            && force >= WEAKEST_SHOT
            && player.take_item("arrow", 1)
        {
            player.throw(Projectile::arrow(), force * ARROW_SPEED);
            player.play_sound(&Sound::new("random.bow"));
        }
    }

    fn consumed(&mut self, level: &mut Control<'_, Self>, id: PlayerId, stack: &ItemStack) {
        let apple = level.item("golden_apple", 1);
        if apple.is_some_and(|apple| apple.network_id == stack.network_id)
            && let Some(mut player) = level.player(id)
        {
            player.add_effect(Effect::Regeneration, 2, seconds(5));
            player.add_effect(Effect::Absorption, 1, seconds(120));
        }
    }

    fn projectile_hit(&mut self, level: &mut Control<'_, Self>, impact: &Impact) {
        match impact.kind.as_str() {
            "minecraft:ender_pearl" => arrive(level, impact),
            "minecraft:fireball" => burst(level, impact),
            kind => strike(level, impact, kind == "minecraft:arrow"),
        }
    }
}

fn holds(level: &Control<'_, Arsenal>, id: PlayerId, name: &str) -> bool {
    let shared: &Level = level;
    let player = shared.player(id);
    let held = player.and_then(|player| player.inventory().held());
    let item = level.item(name, 1);
    held.zip(item)
        .is_some_and(|(held, item)| held.network_id == item.network_id)
}

fn arrive(level: &mut Control<'_, Arsenal>, impact: &Impact) {
    let [x, y, z] = impact.position;
    let place = match impact.struck {
        Struck::Block { face: 0, .. } => [x, y - 1.8, z],
        Struck::Block { face: 2, .. } => [x, y, z - 0.35],
        Struck::Block { face: 3, .. } => [x, y, z + 0.35],
        Struck::Block { face: 4, .. } => [x - 0.35, y, z],
        Struck::Block { face: 5, .. } => [x + 0.35, y, z],
        Struck::Block { .. } | Struck::Player(_) => [x, y, z],
    };
    if let Some(mut player) = impact.thrower.and_then(|id| level.player(id)) {
        player.teleport(place);
        player.play_sound(&Sound::new("mob.endermen.portal"));
    }
}

fn burst(level: &mut Control<'_, Arsenal>, impact: &Impact) {
    let blast = level.explode(impact.position, FIREBALL_POWER, |_, name| {
        name.ends_with("_wool")
    });
    let cause = Cause::Explosion(impact.thrower);
    for hit in blast.into_iter().flat_map(|blast| blast.reached) {
        if let Some(mut player) = level.player(hit.id) {
            player.hurt(hit.damage / 4.0, cause).push([
                hit.push[0] * 2.0,
                RISE + hit.push[1].max(0.0),
                hit.push[2] * 2.0,
            ]);
        }
    }
}

fn strike(level: &mut Control<'_, Arsenal>, impact: &Impact, is_arrow: bool) {
    let Struck::Player(id) = impact.struck else {
        return;
    };
    let [x, y, z] = impact.velocity;
    let speed = x.hypot(y).hypot(z);
    let across = x.hypot(z).max(f32::EPSILON);
    let damage = if is_arrow {
        (speed * DAMAGE_PER_SPEED).ceil()
    } else {
        0.0
    };
    let cause = Cause::Projectile(impact.thrower);
    if let Some(mut player) = level.player(id) {
        if damage > 0.0 {
            player.hurt(damage, cause);
        }
        player.push([x / across * SNOWBALL_PUSH, RISE, z / across * SNOWBALL_PUSH]);
    }
}
