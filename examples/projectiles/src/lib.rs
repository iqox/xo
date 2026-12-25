#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use xo_server::api::{
    Cause, Click, Control, Death, Effect, Enchantment, GameMode, INVENTORY_SLOTS, Impact,
    ItemStack, Level, MAX_PROJECTILES, Module, PROJECTILE_LIFE_TICKS, Particle, PlaySession,
    PlayerControl, PlayerId, Projectile, Sound, Struck, seconds,
};

const VANILLA_PEARL_DAMAGE: f32 = 5.0;
const VANILLA_PEARL_COOLDOWN: u32 = 20;
const THROW_SPEED: f32 = 1.5;
const SPLASH_SPEED: f32 = 0.5;
const ARROW_SPEED: f32 = 3.0;
const CROSSBOW_SPEED: f32 = 3.15;
const TRIDENT_SPEED: f32 = 2.5;
const FULL_DRAW_TICKS: f32 = 20.0;
const WEAKEST_SHOT: f32 = 0.1;
const CROSSBOW_CHARGE_TICKS: u8 = 25;
const QUICK_CHARGE_STEP: u8 = 5;
const MIN_CROSSBOW_CHARGE: u8 = 5;
const TRIDENT_DRAW_TICKS: u8 = 10;
const MULTISHOT_SPREAD_DEGREES: f32 = 10.0;
const ARROW_DAMAGE_PER_SPEED: f32 = 2.0;
const CRIT_BONUS_DAMAGE: f32 = 2.0;
const TRIDENT_DAMAGE: f32 = 8.0;
const BASE_ARROW_PUSH: f32 = 0.35;
const PUNCH_PUSH: f32 = 0.5;
const RISE: f32 = 0.4;
const SPLASH_RADIUS: f32 = 4.0;
const TIPPED_DIVISOR: f32 = 8.0;
const EYE_HEIGHT_RATIO: f32 = 0.9;
const PLAYER_HALF_WIDTH: f32 = 0.3;
const POWER_DAMAGE_BASE: f32 = 0.25;
const FLAME_TICKS: u64 = seconds(5);

const WATER_COLOUR: [u8; 3] = [56, 93, 198];
const NIGHT_VISION_COLOUR: [u8; 3] = [31, 31, 161];
const INVISIBILITY_COLOUR: [u8; 3] = [127, 131, 146];
const LEAPING_COLOUR: [u8; 3] = [34, 255, 76];
const FIRE_RESISTANCE_COLOUR: [u8; 3] = [228, 154, 58];
const SWIFTNESS_COLOUR: [u8; 3] = [124, 175, 198];
const SLOWNESS_COLOUR: [u8; 3] = [90, 108, 129];
const WATER_BREATHING_COLOUR: [u8; 3] = [46, 82, 153];
const HEALING_COLOUR: [u8; 3] = [248, 36, 35];
const HARMING_COLOUR: [u8; 3] = [67, 10, 9];
const POISON_COLOUR: [u8; 3] = [78, 147, 49];
const REGENERATION_COLOUR: [u8; 3] = [205, 92, 171];
const STRENGTH_COLOUR: [u8; 3] = [147, 36, 35];
const WEAKNESS_COLOUR: [u8; 3] = [72, 77, 72];
const WITHER_COLOUR: [u8; 3] = [53, 42, 39];
const TURTLE_MASTER_COLOUR: [u8; 3] = [153, 69, 166];
const SLOW_FALLING_COLOUR: [u8; 3] = [255, 239, 209];

#[derive(Default)]
pub struct Shooter {
    token: u64,
    burn_until: u64,
}

#[derive(Clone, Copy, Debug)]
struct ArrowShot {
    power: u8,
    punch: u8,
    flame: bool,
    tipped: Option<u32>,
    is_crit: bool,
}

#[derive(Clone, Debug)]
enum ShotKind {
    Arrow(ArrowShot),
    Trident {
        thrower: Option<PlayerId>,
        item: Option<ItemStack>,
    },
    Pearl,
    SplashPotion(u32),
}

#[derive(Clone, Debug)]
struct Shot {
    kind: ShotKind,
    token: u64,
    launched: u64,
}

#[derive(Clone, Debug)]
pub struct Projectiles {
    pearl_damage: f32,
    pearl_cooldown: u32,
    shots: BTreeMap<u64, Shot>,
    next_token: u64,
}

impl Default for Projectiles {
    fn default() -> Self {
        Self {
            pearl_damage: VANILLA_PEARL_DAMAGE,
            pearl_cooldown: VANILLA_PEARL_COOLDOWN,
            shots: BTreeMap::new(),
            next_token: 0,
        }
    }
}

impl Projectiles {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn pearl_damage(mut self, damage: f32) -> Self {
        if damage.is_finite() {
            self.pearl_damage = damage.max(0.0);
        }
        self
    }

    #[must_use]
    pub fn pearl_cooldown(mut self, ticks: u32) -> Self {
        self.pearl_cooldown = ticks;
        self
    }
}

#[must_use]
pub fn module() -> Projectiles {
    Projectiles::default()
}

impl Module for Projectiles {
    type Player = Shooter;

    fn clicked(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: Click) {
        let Some(name) = held_name(level, id) else {
            return;
        };
        match name.as_str() {
            "minecraft:ender_pearl" => self.throw_pearl(level, id),
            "minecraft:splash_potion" => self.throw_potion(level, id),
            "minecraft:crossbow" => self.fire_crossbow(level, id),
            _ => {}
        }
    }

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        let life = u64::from(PROJECTILE_LIFE_TICKS);
        if !self.shots.is_empty() && level.now().is_multiple_of(life) {
            let now = level.now();
            self.shots
                .retain(|_, shot| now.saturating_sub(shot.launched) <= life);
        }
    }

    fn stopping(&mut self, level: &mut Control<'_, Self>) {
        let shots = std::mem::take(&mut self.shots);
        for (proj_id, shot) in shots {
            if let ShotKind::Trident {
                thrower: Some(id),
                item: Some(item),
            } = shot.kind
                && level.remove_projectile(proj_id)
                && self.is_same_life(level, Some(id), shot.token)
                && let Some(mut player) = level.player(id)
            {
                player.give(item);
            }
        }
    }

    fn released(
        &mut self,
        level: &mut Control<'_, Self>,
        id: PlayerId,
        stack: &ItemStack,
        ticks: u8,
    ) {
        let Some(name) = held_name(level, id) else {
            return;
        };
        if level.item_name(stack) != Some(name.as_str()) {
            return;
        }
        match name.as_str() {
            "minecraft:bow" => self.shoot_bow(level, id, ticks),
            "minecraft:crossbow" => self.charge_crossbow(level, id, ticks),
            "minecraft:trident" => self.throw_trident(level, id, ticks),
            _ => {}
        }
    }

    fn died(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &Death) {
        let next = &mut self.next_token;
        if let Some(shooter) = level.data(id) {
            *next += 1;
            shooter.token = *next;
            shooter.burn_until = 0;
        }
    }

    fn projectile_hit(&mut self, level: &mut Control<'_, Self>, impact: &Impact) {
        let Some(shot) = self.shots.remove(&impact.id) else {
            return;
        };
        match shot.kind {
            ShotKind::Pearl => self.arrive(level, impact, shot.token),
            ShotKind::Trident { .. } => self.land_trident(level, impact, shot.token),
            ShotKind::Arrow(arrow) => strike_arrow(level, impact, arrow),
            ShotKind::SplashPotion(metadata) => splash(level, impact, metadata),
        }
    }
}

impl Projectiles {
    fn token(&mut self, level: &mut Control<'_, Self>, id: PlayerId) -> Option<u64> {
        let next = &mut self.next_token;
        let shooter = level.data(id)?;
        if shooter.token == 0 {
            *next += 1;
            shooter.token = *next;
        }
        Some(shooter.token)
    }

    fn is_same_life(
        &mut self,
        level: &mut Control<'_, Self>,
        thrower: Option<PlayerId>,
        token: u64,
    ) -> bool {
        let Some(id) = thrower else {
            return false;
        };
        let Some(session) = level
            .player(id)
            .and_then(|player| player.session().map(|s| s.is_alive()))
        else {
            return false;
        };
        if !session {
            return false;
        }
        level.data(id).is_some_and(|shooter| shooter.token == token)
    }

    fn record_shot(&mut self, level: &Control<'_, Self>, id: u64, kind: ShotKind, token: u64) {
        let now = level.now();
        let max_flight = u64::from(PROJECTILE_LIFE_TICKS);
        if self.shots.len() >= MAX_PROJECTILES {
            self.shots
                .retain(|_, shot| now.saturating_sub(shot.launched) <= max_flight);
        }
        if self.shots.len() >= MAX_PROJECTILES {
            let oldest = self
                .shots
                .iter()
                .find(|(_, shot)| !matches!(shot.kind, ShotKind::Trident { .. }))
                .or_else(|| self.shots.iter().next())
                .map(|(shot_id, _)| *shot_id);
            if let Some(oldest) = oldest {
                self.shots.remove(&oldest);
            }
        }
        self.shots.insert(
            id,
            Shot {
                kind,
                token,
                launched: now,
            },
        );
    }

    fn throw_pearl(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        let Some(token) = self.token(level, id) else {
            return;
        };
        let is_creative = {
            let shared: &Level = level;
            let Some(session) = shared.player(id) else {
                return;
            };
            if !session.is_alive() || session.game_mode() == GameMode::Spectator {
                return;
            }
            let Some(held) = session.inventory().held() else {
                return;
            };
            if level.item_name(held) != Some("minecraft:ender_pearl") {
                return;
            }
            session.game_mode() == GameMode::Creative
        };
        let Some(mut player) = level.player(id) else {
            return;
        };
        if player.is_cooling_down("ender_pearl") {
            return;
        }
        let Some(proj_id) = player.throw(Projectile::ender_pearl(), THROW_SPEED) else {
            return;
        };
        if !is_creative {
            take_held_one(&mut player);
        }
        player.play_sound(&Sound::new("random.bow"));
        if self.pearl_cooldown > 0 {
            player.cool_down("ender_pearl", self.pearl_cooldown);
        }
        self.record_shot(level, proj_id, ShotKind::Pearl, token);
    }

    fn throw_potion(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        let Some(token) = self.token(level, id) else {
            return;
        };
        let (metadata, is_creative) = {
            let shared: &Level = level;
            let Some(session) = shared.player(id) else {
                return;
            };
            if !session.is_alive() || session.game_mode() == GameMode::Spectator {
                return;
            }
            let Some(held) = session.inventory().held() else {
                return;
            };
            if level.item_name(held) != Some("minecraft:splash_potion") {
                return;
            }
            (held.metadata, session.game_mode() == GameMode::Creative)
        };
        let projectile = Projectile::splash_potion().with_variant(metadata.cast_signed());
        let Some(mut player) = level.player(id) else {
            return;
        };
        let Some(proj_id) = player.throw(projectile, SPLASH_SPEED) else {
            return;
        };
        if !is_creative {
            take_held_one(&mut player);
        }
        player.play_sound(&Sound::new("random.bow"));
        self.record_shot(level, proj_id, ShotKind::SplashPotion(metadata), token);
    }

    fn shoot_bow(&mut self, level: &mut Control<'_, Self>, id: PlayerId, ticks: u8) {
        let drawn = f32::from(ticks) / FULL_DRAW_TICKS;
        let force = ((drawn * drawn + drawn * 2.0) / 3.0).min(1.0);
        if force < WEAKEST_SHOT {
            return;
        }
        let Some(token) = self.token(level, id) else {
            return;
        };
        let (held, ammo, arrow, is_creative) = {
            let shared: &Level = level;
            let Some(session) = shared.player(id) else {
                return;
            };
            if !session.is_alive() || session.game_mode() == GameMode::Spectator {
                return;
            }
            let Some(held) = session.inventory().held().cloned() else {
                return;
            };
            if level.item_name(&held) != Some("minecraft:bow") {
                return;
            }
            let is_creative = session.game_mode() == GameMode::Creative;
            let ammo = find_arrow(shared, session);
            let arrow = match (&ammo, is_creative) {
                (Some(found), _) => found.stack().clone(),
                (None, true) => {
                    let Some(arrow) = shared.item("arrow", 1) else {
                        return;
                    };
                    arrow
                }
                (None, false) => return,
            };
            (held, ammo, arrow, is_creative)
        };
        let is_infinite = held.enchantment_level(Enchantment::Infinity) > 0 && arrow.metadata == 0;
        let power = held.enchantment_level(Enchantment::Power);
        let punch = held.enchantment_level(Enchantment::Punch);
        let flame = held.enchantment_level(Enchantment::Flame) > 0;
        let mut projectile = Projectile::arrow().stays(PROJECTILE_LIFE_TICKS);
        if arrow.metadata > 0 {
            projectile = projectile.with_variant(arrow.metadata.cast_signed());
        }
        let Some(mut player) = level.player(id) else {
            return;
        };
        let Some(proj_id) = player.throw(projectile, force * ARROW_SPEED) else {
            return;
        };
        if !is_creative
            && !is_infinite
            && let Some(ammo) = ammo
        {
            ammo.take_one(&mut player);
        }
        player.play_sound(&Sound::new("random.bow"));
        let kind = ShotKind::Arrow(ArrowShot {
            power,
            punch,
            flame,
            tipped: (arrow.metadata > 0).then_some(arrow.metadata),
            is_crit: ticks >= 20,
        });
        self.record_shot(level, proj_id, kind, token);
    }

    fn charge_crossbow(&mut self, level: &mut Control<'_, Self>, id: PlayerId, ticks: u8) {
        let (held, slot, ammo, arrow, is_creative) = {
            let shared: &Level = level;
            let Some(session) = shared.player(id) else {
                return;
            };
            if !session.is_alive() || session.game_mode() == GameMode::Spectator {
                return;
            }
            let Some(held) = session.inventory().held().cloned() else {
                return;
            };
            if level.item_name(&held) != Some("minecraft:crossbow") || held.charged().is_some() {
                return;
            }
            let quick = held.enchantment_level(Enchantment::QuickCharge);
            let needed = CROSSBOW_CHARGE_TICKS
                .saturating_sub(QUICK_CHARGE_STEP.saturating_mul(quick))
                .max(MIN_CROSSBOW_CHARGE);
            if ticks < needed {
                return;
            }
            let is_creative = session.game_mode() == GameMode::Creative;
            let ammo = find_arrow(shared, session);
            let arrow = match (&ammo, is_creative) {
                (Some(found), _) => found.stack().clone(),
                (None, true) => {
                    let Some(arrow) = shared.item("arrow", 1) else {
                        return;
                    };
                    arrow
                }
                (None, false) => return,
            };
            let slot = usize::from(session.inventory().held_slot());
            (held, slot, ammo, arrow, is_creative)
        };
        let charged = held.charged_with("minecraft:arrow", arrow.metadata);
        if let Some(mut player) = level.player(id) {
            player.set_item(slot, Some(charged));
            if !is_creative && let Some(ammo) = ammo {
                ammo.take_one(&mut player);
            }
            player.play_sound(&Sound::new("crossbow.loading.end"));
        }
    }

    fn fire_crossbow(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        let Some(token) = self.token(level, id) else {
            return;
        };
        let (held, metadata, multishot, slot, eyes, pitch, yaw) = {
            let shared: &Level = level;
            let Some(session) = shared.player(id) else {
                return;
            };
            if !session.is_alive() || session.game_mode() == GameMode::Spectator {
                return;
            }
            let Some(held) = session.inventory().held().cloned() else {
                return;
            };
            if level.item_name(&held) != Some("minecraft:crossbow") {
                return;
            }
            let Some((charged_name, metadata)) = held.charged() else {
                return;
            };
            if charged_name != "minecraft:arrow" {
                return;
            }
            let multishot = held.enchantment_level(Enchantment::Multishot) > 0;
            let slot = usize::from(session.inventory().held_slot());
            let [x, y, z] = session.position();
            let eyes = [x, y + session.pose().height() * EYE_HEIGHT_RATIO, z];
            let [pitch, yaw, _] = session.rotation();
            (held, metadata, multishot, slot, eyes, pitch, yaw)
        };
        let build_arrow = || {
            let arrow = Projectile::arrow().stays(PROJECTILE_LIFE_TICKS);
            if metadata > 0 {
                arrow.with_variant(metadata.cast_signed())
            } else {
                arrow
            }
        };
        let Some(mut player) = level.player(id) else {
            return;
        };
        let Some(center_id) = player.throw(build_arrow(), CROSSBOW_SPEED) else {
            return;
        };
        player.set_item(slot, Some(held.uncharged()));
        player.play_sound(&Sound::new("crossbow.shoot"));
        let kind = ShotKind::Arrow(ArrowShot {
            power: 0,
            punch: 0,
            flame: false,
            tipped: (metadata > 0).then_some(metadata),
            is_crit: false,
        });
        self.record_shot(level, center_id, kind.clone(), token);
        if multishot {
            for delta in [-MULTISHOT_SPREAD_DEGREES, MULTISHOT_SPREAD_DEGREES] {
                let velocity = direction_velocity(pitch, yaw + delta, CROSSBOW_SPEED);
                if let Some(side_id) = level.launch(build_arrow(), Some(id), eyes, velocity) {
                    self.record_shot(level, side_id, kind.clone(), token);
                }
            }
        }
    }

    fn throw_trident(&mut self, level: &mut Control<'_, Self>, id: PlayerId, ticks: u8) {
        if ticks < TRIDENT_DRAW_TICKS {
            return;
        }
        let Some(token) = self.token(level, id) else {
            return;
        };
        let (held, is_creative) = {
            let shared: &Level = level;
            let Some(session) = shared.player(id) else {
                return;
            };
            if !session.is_alive() || session.game_mode() == GameMode::Spectator {
                return;
            }
            let Some(held) = session.inventory().held().cloned() else {
                return;
            };
            if level.item_name(&held) != Some("minecraft:trident") {
                return;
            }
            (held, session.game_mode() == GameMode::Creative)
        };
        let item = (!is_creative).then_some(ItemStack { count: 1, ..held });
        let mut projectile = Projectile::trident();
        if let Some(carried) = item.clone() {
            projectile = projectile.with_item(carried);
        }
        let Some(mut player) = level.player(id) else {
            return;
        };
        let Some(proj_id) = player.throw(projectile, TRIDENT_SPEED) else {
            return;
        };
        if !is_creative {
            take_held_one(&mut player);
        }
        player.play_sound(&Sound::new("item.trident.throw"));
        self.record_shot(
            level,
            proj_id,
            ShotKind::Trident {
                thrower: Some(id),
                item,
            },
            token,
        );
    }

    fn arrive(&mut self, level: &mut Control<'_, Self>, impact: &Impact, token: u64) {
        if !self.is_same_life(level, impact.thrower, token) {
            return;
        }
        let [x, y, z] = impact.position;
        let place = match impact.struck {
            Struck::Block { face: 0, .. } => [x, y - 1.8, z],
            Struck::Block { face: 2, .. } => [x, y, z - 0.35],
            Struck::Block { face: 3, .. } => [x, y, z + 0.35],
            Struck::Block { face: 4, .. } => [x - 0.35, y, z],
            Struck::Block { face: 5, .. } => [x + 0.35, y, z],
            Struck::Block { .. } | Struck::Player(_) => [x, y, z],
        };
        let Some(id) = impact.thrower else {
            return;
        };
        let Some(mut player) = level.player(id) else {
            return;
        };
        if !player.teleport(place) {
            return;
        }
        player.play_sound(&Sound::new("mob.endermen.portal"));
        if self.pearl_damage > 0.0 {
            let damage = player.session().map_or(self.pearl_damage, |session| {
                session.resist(self.pearl_damage, Cause::Fall)
            });
            player.hurt(damage, Cause::Fall);
        }
    }

    fn land_trident(&mut self, level: &mut Control<'_, Self>, impact: &Impact, token: u64) {
        match impact.struck {
            Struck::Player(victim) => {
                if let Some(mut player) = level.player(victim)
                    && player.session().is_some_and(is_targetable)
                {
                    let cause = Cause::Projectile(impact.thrower);
                    let damage = player.session().map_or(TRIDENT_DAMAGE, |session| {
                        session.resist(TRIDENT_DAMAGE, cause)
                    });
                    let [x, _, z] = impact.velocity;
                    let across = x.hypot(z).max(f32::EPSILON);
                    player.hurt_with(damage, cause, impact.item.clone()).push([
                        x / across * BASE_ARROW_PUSH,
                        RISE,
                        z / across * BASE_ARROW_PUSH,
                    ]);
                }
                level.play_sound(&Sound::new("item.trident.hit"), impact.position);
            }
            Struck::Block { .. } => {
                level.play_sound(&Sound::new("item.trident.hit_ground"), impact.position);
            }
        }
        let Some(item) = impact.item.clone() else {
            return;
        };
        if self.is_same_life(level, impact.thrower, token)
            && let Some(id) = impact.thrower
            && let Some(mut player) = level.player(id)
        {
            if player.give(item.clone()) == 0 {
                drop_at_impact(level, impact, item);
            }
        } else {
            drop_at_impact(level, impact, item);
        }
    }
}

fn held_name(level: &Control<'_, Projectiles>, id: PlayerId) -> Option<String> {
    let shared: &Level = level;
    let held = shared.player(id)?.inventory().held()?;
    shared.item_name(held).map(str::to_owned)
}

#[derive(Clone)]
enum AmmoSlot {
    Offhand(ItemStack),
    Inventory(usize, ItemStack),
}

impl AmmoSlot {
    fn stack(&self) -> &ItemStack {
        match self {
            Self::Offhand(stack) | Self::Inventory(_, stack) => stack,
        }
    }

    fn take_one(self, player: &mut PlayerControl<'_>) {
        match self {
            Self::Offhand(mut stack) => {
                stack.count = stack.count.saturating_sub(1);
                let left = (stack.count > 0).then_some(stack);
                player.set_offhand(left);
            }
            Self::Inventory(slot, mut stack) => {
                stack.count = stack.count.saturating_sub(1);
                let left = (stack.count > 0).then_some(stack);
                player.set_item(slot, left);
            }
        }
    }
}

fn find_arrow(level: &Level, session: &PlaySession) -> Option<AmmoSlot> {
    let inventory = session.inventory();
    let offhand = inventory.offhand().stack;
    if offhand.count > 0 && level.item_name(&offhand) == Some("minecraft:arrow") {
        return Some(AmmoSlot::Offhand(offhand));
    }
    for slot in 0..INVENTORY_SLOTS {
        if let Some(stack) = inventory.slot(slot)
            && stack.count > 0
            && level.item_name(stack) == Some("minecraft:arrow")
        {
            return Some(AmmoSlot::Inventory(slot, stack.clone()));
        }
    }
    None
}

fn take_held_one(player: &mut PlayerControl<'_>) {
    let Some(session) = player.session() else {
        return;
    };
    let slot = usize::from(session.inventory().held_slot());
    let Some(mut held) = session.inventory().held().cloned() else {
        return;
    };
    held.count = held.count.saturating_sub(1);
    let left = (held.count > 0).then_some(held);
    player.set_item(slot, left);
}

fn direction_velocity(pitch: f32, yaw: f32, speed: f32) -> [f32; 3] {
    let (pitch, yaw) = (pitch.to_radians(), yaw.to_radians());
    [
        -yaw.sin() * pitch.cos() * speed,
        -pitch.sin() * speed,
        yaw.cos() * pitch.cos() * speed,
    ]
}

fn is_targetable(session: &PlaySession) -> bool {
    session.is_alive()
        && !matches!(
            session.game_mode(),
            GameMode::Creative | GameMode::Spectator
        )
}

fn strike_arrow(level: &mut Control<'_, Projectiles>, impact: &Impact, arrow: ArrowShot) {
    let Struck::Player(victim) = impact.struck else {
        level.play_sound(&Sound::new("random.bowhit"), impact.position);
        return;
    };
    let [x, y, z] = impact.velocity;
    let speed = x.hypot(y).hypot(z);
    let across = x.hypot(z).max(f32::EPSILON);
    let mut base = (speed * ARROW_DAMAGE_PER_SPEED).ceil();
    if arrow.is_crit {
        base += CRIT_BONUS_DAMAGE;
    }
    if arrow.power > 0 {
        base = (base * (1.0 + POWER_DAMAGE_BASE * (f32::from(arrow.power) + 1.0))).ceil();
    }
    let push_speed = BASE_ARROW_PUSH + f32::from(arrow.punch) * PUNCH_PUSH;
    let cause = Cause::Projectile(impact.thrower);
    let Some(mut player) = level.player(victim) else {
        return;
    };
    if !player.session().is_some_and(is_targetable) {
        return;
    }
    let damage = player
        .session()
        .map_or(base, |session| session.resist(base, cause));
    player
        .hurt(damage, cause)
        .push([x / across * push_speed, RISE, z / across * push_speed]);
    if arrow.flame {
        player.set_burning(true);
        let until = level.now().saturating_add(FLAME_TICKS);
        if let Some(shooter) = level.data(victim) {
            shooter.burn_until = shooter.burn_until.max(until);
        }
        level.after(FLAME_TICKS, move |_, level| {
            let now = level.now();
            let done = level
                .data(victim)
                .is_none_or(|shooter| now >= shooter.burn_until);
            if done && let Some(mut player) = level.player(victim) {
                player.set_burning(false);
            }
        });
    }
    if let Some(potion_id) = arrow.tipped.and_then(|meta| meta.checked_sub(1))
        && let Some(mut player) = level.player(victim)
    {
        let spec = potion_spec(potion_id);
        apply_action(
            &mut player,
            impact.thrower,
            spec.action,
            1.0 / TIPPED_DIVISOR,
        );
    }
}

fn drop_at_impact(level: &mut Control<'_, Projectiles>, impact: &Impact, item: ItemStack) {
    let place = match impact.struck {
        Struck::Block { position, face } => adjacent_block(position, face).unwrap_or(position),
        Struck::Player(_) => block_of(impact.position),
    };
    level.drop_item(place, item);
}

fn adjacent_block([x, y, z]: [i32; 3], face: u8) -> Option<[i32; 3]> {
    let offset = match face {
        0 => [0, -1, 0],
        1 => [0, 1, 0],
        2 => [0, 0, -1],
        3 => [0, 0, 1],
        4 => [-1, 0, 0],
        5 => [1, 0, 0],
        _ => return None,
    };
    Some([
        x.checked_add(offset[0])?,
        y.checked_add(offset[1])?,
        z.checked_add(offset[2])?,
    ])
}

#[allow(clippy::cast_possible_truncation)]
fn block_of(position: [f32; 3]) -> [i32; 3] {
    position.map(|axis| axis.floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32)
}

#[derive(Clone, Copy)]
enum PotionAction {
    Effects(&'static [(Effect, u8, u16)]),
    Heal(f32),
    Harm(f32),
}

#[derive(Clone, Copy)]
struct PotionSpec {
    colour: [u8; 3],
    action: Option<PotionAction>,
}

const fn potion_spec(id: u32) -> PotionSpec {
    match id {
        5 => PotionSpec {
            colour: NIGHT_VISION_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::NightVision, 1, 3_600)])),
        },
        6 => PotionSpec {
            colour: NIGHT_VISION_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::NightVision, 1, 9_600)])),
        },
        7 => PotionSpec {
            colour: INVISIBILITY_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Invisibility, 1, 3_600)])),
        },
        8 => PotionSpec {
            colour: INVISIBILITY_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Invisibility, 1, 9_600)])),
        },
        9 => PotionSpec {
            colour: LEAPING_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::JumpBoost, 1, 3_600)])),
        },
        10 => PotionSpec {
            colour: LEAPING_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::JumpBoost, 1, 9_600)])),
        },
        11 => PotionSpec {
            colour: LEAPING_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::JumpBoost, 2, 1_800)])),
        },
        12 | 13 => PotionSpec {
            colour: FIRE_RESISTANCE_COLOUR,
            action: None,
        },
        14 => PotionSpec {
            colour: SWIFTNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Speed, 1, 3_600)])),
        },
        15 => PotionSpec {
            colour: SWIFTNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Speed, 1, 9_600)])),
        },
        16 => PotionSpec {
            colour: SWIFTNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Speed, 2, 1_800)])),
        },
        17 => PotionSpec {
            colour: SLOWNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Slowness, 1, 1_800)])),
        },
        18 => PotionSpec {
            colour: SLOWNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Slowness, 1, 4_800)])),
        },
        19 | 20 => PotionSpec {
            colour: WATER_BREATHING_COLOUR,
            action: None,
        },
        21 => PotionSpec {
            colour: HEALING_COLOUR,
            action: Some(PotionAction::Heal(4.0)),
        },
        22 => PotionSpec {
            colour: HEALING_COLOUR,
            action: Some(PotionAction::Heal(8.0)),
        },
        23 => PotionSpec {
            colour: HARMING_COLOUR,
            action: Some(PotionAction::Harm(6.0)),
        },
        24 => PotionSpec {
            colour: HARMING_COLOUR,
            action: Some(PotionAction::Harm(12.0)),
        },
        25..=27 => PotionSpec {
            colour: POISON_COLOUR,
            action: None,
        },
        28 => PotionSpec {
            colour: REGENERATION_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Regeneration, 1, 900)])),
        },
        29 => PotionSpec {
            colour: REGENERATION_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Regeneration, 1, 1_800)])),
        },
        30 => PotionSpec {
            colour: REGENERATION_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Regeneration, 2, 450)])),
        },
        31 => PotionSpec {
            colour: STRENGTH_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Strength, 1, 3_600)])),
        },
        32 => PotionSpec {
            colour: STRENGTH_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Strength, 1, 9_600)])),
        },
        33 => PotionSpec {
            colour: STRENGTH_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Strength, 2, 1_800)])),
        },
        34 => PotionSpec {
            colour: WEAKNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Weakness, 1, 1_800)])),
        },
        35 => PotionSpec {
            colour: WEAKNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Weakness, 1, 4_800)])),
        },
        36 => PotionSpec {
            colour: WITHER_COLOUR,
            action: None,
        },
        37 => PotionSpec {
            colour: TURTLE_MASTER_COLOUR,
            action: Some(PotionAction::Effects(&[
                (Effect::Slowness, 4, 400),
                (Effect::Resistance, 3, 400),
            ])),
        },
        38 => PotionSpec {
            colour: TURTLE_MASTER_COLOUR,
            action: Some(PotionAction::Effects(&[
                (Effect::Slowness, 4, 800),
                (Effect::Resistance, 3, 800),
            ])),
        },
        39 => PotionSpec {
            colour: TURTLE_MASTER_COLOUR,
            action: Some(PotionAction::Effects(&[
                (Effect::Slowness, 6, 400),
                (Effect::Resistance, 4, 400),
            ])),
        },
        40 => PotionSpec {
            colour: SLOW_FALLING_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::SlowFalling, 1, 1_800)])),
        },
        41 => PotionSpec {
            colour: SLOW_FALLING_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::SlowFalling, 1, 4_800)])),
        },
        42 => PotionSpec {
            colour: SLOWNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Slowness, 4, 400)])),
        },
        _ => PotionSpec {
            colour: WATER_COLOUR,
            action: None,
        },
    }
}

fn splash(level: &mut Control<'_, Projectiles>, impact: &Impact, metadata: u32) {
    let spec = potion_spec(metadata);
    level.show_effect(&Particle::splash(spec.colour), impact.position);
    level.play_sound(&Sound::new("random.glass"), impact.position);
    let direct = match impact.struck {
        Struck::Player(id) => Some(id),
        Struck::Block { .. } => None,
    };
    for id in level.players() {
        let shared: &Level = level;
        let Some(session) = shared.player(id) else {
            continue;
        };
        if !session.is_alive() || session.game_mode() == GameMode::Spectator {
            continue;
        }
        let scale = if direct == Some(id) {
            1.0
        } else {
            let distance = distance_to_player(impact.position, session);
            if distance >= SPLASH_RADIUS {
                continue;
            }
            1.0 - distance / SPLASH_RADIUS
        };
        if scale <= 0.0 {
            continue;
        }
        if let Some(mut player) = level.player(id) {
            apply_action(&mut player, impact.thrower, spec.action, scale);
        }
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn apply_action(
    player: &mut PlayerControl<'_>,
    thrower: Option<PlayerId>,
    action: Option<PotionAction>,
    scale: f32,
) {
    match action {
        Some(PotionAction::Effects(effects)) => {
            for &(effect, amplifier, ticks) in effects {
                let duration = (f32::from(ticks) * scale).round().max(0.0) as u64;
                if duration > 0 {
                    player.add_effect(effect, amplifier, duration);
                }
            }
        }
        Some(PotionAction::Heal(amount)) => {
            player.heal(amount * scale);
        }
        Some(PotionAction::Harm(amount)) => {
            player.hurt(amount * scale, Cause::Projectile(thrower));
        }
        None => {}
    }
}

fn distance_to_player(point: [f32; 3], session: &PlaySession) -> f32 {
    let [px, py, pz] = session.position();
    let low = [px - PLAYER_HALF_WIDTH, py, pz - PLAYER_HALF_WIDTH];
    let high = [
        px + PLAYER_HALF_WIDTH,
        py + session.pose().height(),
        pz + PLAYER_HALF_WIDTH,
    ];
    let nearest: [f32; 3] = std::array::from_fn(|axis| point[axis].clamp(low[axis], high[axis]));
    let diff: [f32; 3] = std::array::from_fn(|axis| point[axis] - nearest[axis]);
    diff.map(|axis| axis * axis).iter().sum::<f32>().sqrt()
}
