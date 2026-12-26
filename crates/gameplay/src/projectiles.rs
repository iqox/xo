use std::collections::{BTreeMap, VecDeque};

use xo_player::{
    Cause, Click, Control, Death, Display, INVENTORY_SLOTS, Impact, Level, MAX_PROJECTILES, Module,
    PROJECTILE_LIFE_TICKS, Particle, PlaySession, PlayerControl, PlayerId, Projectile, Sound,
    Struck, seconds,
};
use xo_protocol::{Enchantment, GameMode, ItemStack};

use crate::experience::points_between;
use crate::potions::{PotionAction, apply_action, apply_lingering, potion_spec};

const VANILLA_PEARL_DAMAGE: f32 = 5.0;
const VANILLA_PEARL_COOLDOWN: u32 = 20;
const WIND_CHARGE_COOLDOWN: u32 = 10;
const THROW_SPEED: f32 = 1.5;
const SPLASH_SPEED: f32 = 0.5;
const XP_BOTTLE_SPEED: f32 = 0.7;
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
const BALL_PIECES: u8 = 6;
const RISE: f32 = 0.4;
const SPLASH_RADIUS: f32 = 4.0;
const XP_BOTTLE_RADIUS: f32 = 8.0;
const XP_MIN: u8 = 3;
const XP_MAX: u8 = 11;
const WIND_CHARGE_DAMAGE: f32 = 1.0;
const WIND_CHARGE_RADIUS: f32 = 2.4;
const WIND_CHARGE_PUSH: f32 = 1.22;
const WIND_BURST_OFFSET: f32 = 0.25;
const WIND_BURST_SOUND: &str = "wind_charge.burst";
const MAX_CLOUDS: usize = 64;
const CLOUD_DURATION: u64 = 600;
const CLOUD_CHECK_TICKS: u64 = 10;
const CLOUD_PLAYER_COOLDOWN: u64 = 40;
const CLOUD_START_RADIUS: f32 = 3.0;
const CLOUD_MIN_RADIUS: f32 = 0.5;
const CLOUD_SHRINK_PER_TICK: f32 = 0.005;
const CLOUD_SHRINK_PER_PICKUP: f32 = 0.5;
const CLOUD_HEIGHT: f32 = 0.5;
const TIPPED_DIVISOR: f32 = 8.0;
const EYE_HEIGHT_RATIO: f32 = 0.9;
const PLAYER_HALF_WIDTH: f32 = 0.3;
const POWER_DAMAGE_BASE: f32 = 0.25;
const FLAME_TICKS: u64 = seconds(5);

#[derive(Default)]
pub struct Shooter {
    token: u64,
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
    LingeringPotion(u32),
    ExperienceBottle,
    WindCharge,
    Ball(Particle),
}

#[derive(Clone, Debug)]
struct Shot {
    kind: ShotKind,
    token: u64,
    launched: u64,
}

#[derive(Clone, Debug)]
struct Cloud {
    display_id: u64,
    position: [f32; 3],
    action: Option<PotionAction>,
    thrower: Option<PlayerId>,
    radius: f32,
    age: u64,
    cooldowns: BTreeMap<PlayerId, u64>,
}

#[derive(Clone, Debug)]
pub struct Projectiles {
    pearl_damage: f32,
    pearl_cooldown: u32,
    shots: BTreeMap<u64, Shot>,
    clouds: VecDeque<Cloud>,
    gives_experience: bool,
    next_token: u64,
}

impl Default for Projectiles {
    fn default() -> Self {
        Self {
            pearl_damage: VANILLA_PEARL_DAMAGE,
            pearl_cooldown: VANILLA_PEARL_COOLDOWN,
            shots: BTreeMap::new(),
            clouds: VecDeque::new(),
            gives_experience: true,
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

pub(crate) fn without_experience() -> Projectiles {
    Projectiles {
        gives_experience: false,
        ..Projectiles::default()
    }
}

impl Module for Projectiles {
    type Player = Shooter;

    fn clicked(&mut self, level: &mut Control<'_, Self>, id: PlayerId, click: Click) {
        if click.is_answered {
            return;
        }
        let Some(name) = held_name(level, id) else {
            return;
        };
        match name.as_str() {
            "minecraft:ender_pearl" => self.launch_held(
                level,
                id,
                "minecraft:ender_pearl",
                Some(("ender_pearl", self.pearl_cooldown)),
                |_| Projectile::ender_pearl(),
                THROW_SPEED,
                |_| ShotKind::Pearl,
            ),
            "minecraft:splash_potion" => self.launch_held(
                level,
                id,
                "minecraft:splash_potion",
                None,
                |held| Projectile::splash_potion().with_variant(held.metadata.cast_signed()),
                SPLASH_SPEED,
                |held| ShotKind::SplashPotion(held.metadata),
            ),
            "minecraft:lingering_potion" => self.launch_held(
                level,
                id,
                "minecraft:lingering_potion",
                None,
                |held| Projectile::lingering_potion().with_variant(held.metadata.cast_signed()),
                SPLASH_SPEED,
                |held| ShotKind::LingeringPotion(held.metadata),
            ),
            "minecraft:experience_bottle" => self.launch_held(
                level,
                id,
                "minecraft:experience_bottle",
                None,
                |_| Projectile::xp_bottle(),
                XP_BOTTLE_SPEED,
                |_| ShotKind::ExperienceBottle,
            ),
            "minecraft:wind_charge" => self.launch_held(
                level,
                id,
                "minecraft:wind_charge",
                Some(("wind_charge", WIND_CHARGE_COOLDOWN)),
                |_| Projectile::wind_charge(),
                THROW_SPEED,
                |_| ShotKind::WindCharge,
            ),
            "minecraft:snowball" => self.launch_held(
                level,
                id,
                "minecraft:snowball",
                None,
                |_| Projectile::snowball(),
                THROW_SPEED,
                |_| ShotKind::Ball(Particle::snowball()),
            ),
            "minecraft:egg" => self.launch_held(
                level,
                id,
                "minecraft:egg",
                None,
                |_| Projectile::egg(),
                THROW_SPEED,
                |held| ShotKind::Ball(Particle::broken_item(held)),
            ),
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
        self.tick_clouds(level);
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
                player.give_or_drop(item);
            }
        }
        for cloud in std::mem::take(&mut self.clouds) {
            level.remove_display(cloud.display_id);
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
            ShotKind::LingeringPotion(metadata) => self.spawn_cloud(level, impact, metadata),
            ShotKind::ExperienceBottle => self.break_xp_bottle(level, impact),
            ShotKind::WindCharge => burst_wind_charge(level, impact),
            ShotKind::Ball(particle) => burst(level, impact, &particle),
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

    #[allow(clippy::too_many_arguments)]
    fn launch_held(
        &mut self,
        level: &mut Control<'_, Self>,
        id: PlayerId,
        expected: &str,
        cooldown: Option<(&str, u32)>,
        build: impl FnOnce(&ItemStack) -> Projectile,
        speed: f32,
        kind: impl FnOnce(&ItemStack) -> ShotKind,
    ) {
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
            if level.item_name(&held) != Some(expected) {
                return;
            }
            (held, session.game_mode() == GameMode::Creative)
        };
        let Some(mut player) = level.player(id) else {
            return;
        };
        if let Some((item, _)) = cooldown
            && player.is_cooling_down(item)
        {
            return;
        }
        let Some(proj_id) = player.throw(build(&held), speed) else {
            return;
        };
        if !is_creative {
            take_held_one(&mut player);
        }
        player.play_sound(&Sound::new("random.bow"));
        if let Some((item, ticks)) = cooldown
            && ticks > 0
        {
            player.cool_down(item, ticks);
        }
        self.record_shot(level, proj_id, kind(&held), token);
    }

    fn break_xp_bottle(&self, level: &mut Control<'_, Self>, impact: &Impact) {
        level.show_effect(&Particle::splash(potion_spec(0).colour), impact.position);
        level.play_sound(&Sound::new("random.glass"), impact.position);
        if !self.gives_experience {
            return;
        }
        let nearest = level
            .players()
            .into_iter()
            .filter_map(|id| {
                let shared: &Level = level;
                let session = shared.player(id)?;
                if !session.is_alive()
                    || !matches!(
                        session.game_mode(),
                        GameMode::Survival | GameMode::Adventure
                    )
                {
                    return None;
                }
                let distance = distance_to_player(impact.position, session);
                (distance <= XP_BOTTLE_RADIUS).then_some((id, distance))
            })
            .min_by(|(_, left), (_, right)| left.total_cmp(right));
        let Some((target, _)) = nearest else {
            return;
        };
        let points = points_between(XP_MIN, XP_MAX, level.roll());
        if let Some(mut player) = level.player(target)
            && let Some(experience) = player.session().map(PlaySession::experience)
        {
            player.set_experience(experience.plus(points));
            player.play_sound(&Sound::new("random.orb"));
        }
    }

    fn spawn_cloud(&mut self, level: &mut Control<'_, Self>, impact: &Impact, metadata: u32) {
        let spec = potion_spec(metadata);
        level.show_effect(&Particle::splash(spec.colour), impact.position);
        level.play_sound(&Sound::new("random.glass"), impact.position);
        if self.clouds.len() >= MAX_CLOUDS
            && let Some(oldest) = self.clouds.pop_front()
        {
            level.remove_display(oldest.display_id);
        }
        let display = Display::cloud(spec.colour)
            .scaled(CLOUD_START_RADIUS)
            .at(impact.position);
        let Some(display_id) = level.show_display(display) else {
            return;
        };
        self.clouds.push_back(Cloud {
            display_id,
            position: impact.position,
            action: spec.action,
            thrower: impact.thrower,
            radius: CLOUD_START_RADIUS,
            age: 0,
            cooldowns: BTreeMap::new(),
        });
    }

    fn tick_clouds(&mut self, level: &mut Control<'_, Self>) {
        if self.clouds.is_empty() {
            return;
        }
        let now = level.now();
        let players = level.players();
        let mut clouds = std::mem::take(&mut self.clouds);
        clouds.retain_mut(|cloud| {
            cloud.age += 1;
            cloud.radius -= CLOUD_SHRINK_PER_TICK;
            if cloud.age >= CLOUD_DURATION || cloud.radius < CLOUD_MIN_RADIUS {
                level.remove_display(cloud.display_id);
                return false;
            }
            if !cloud.age.is_multiple_of(CLOUD_CHECK_TICKS) {
                return true;
            }
            cloud.cooldowns.retain(|_, until| *until > now);
            if let Some(action) = cloud.action {
                for &id in &players {
                    if cloud.cooldowns.contains_key(&id) {
                        continue;
                    }
                    let in_cloud = {
                        let shared: &Level = level;
                        shared.player(id).is_some_and(|session| {
                            session.is_alive()
                                && session.game_mode() != GameMode::Spectator
                                && in_cloud_range(cloud.position, cloud.radius, session.position())
                        })
                    };
                    if !in_cloud {
                        continue;
                    }
                    if let Some(mut player) = level.player(id) {
                        apply_lingering(&mut player, Cause::Projectile(cloud.thrower), action);
                        cloud.cooldowns.insert(id, now + CLOUD_PLAYER_COOLDOWN);
                        cloud.radius -= CLOUD_SHRINK_PER_PICKUP;
                        if cloud.radius < CLOUD_MIN_RADIUS {
                            break;
                        }
                    }
                }
            }
            if cloud.radius < CLOUD_MIN_RADIUS {
                level.remove_display(cloud.display_id);
                return false;
            }
            let radius = cloud.radius;
            level.change_display(cloud.display_id, |display| display.scaled(radius));
            true
        });
        self.clouds = clouds;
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
                    let push = away(impact.velocity, BASE_ARROW_PUSH);
                    player.strike(damage, cause, impact.item.clone(), push);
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
    player.strike(damage, cause, None, away(impact.velocity, push_speed));
    if arrow.flame {
        player.ignite(FLAME_TICKS);
    }
    if let Some(potion_id) = arrow.tipped.and_then(|meta| meta.checked_sub(1))
        && let Some(mut player) = level.player(victim)
    {
        let spec = potion_spec(potion_id);
        apply_action(
            &mut player,
            Cause::Projectile(impact.thrower),
            spec.action,
            1.0 / TIPPED_DIVISOR,
        );
    }
}

fn away([x, _, z]: [f32; 3], speed: f32) -> [f32; 3] {
    let across = x.hypot(z).max(f32::EPSILON);
    [x / across * speed, RISE, z / across * speed]
}

fn burst(level: &mut Control<'_, Projectiles>, impact: &Impact, particle: &Particle) {
    for _ in 0..BALL_PIECES {
        level.show_effect(particle, impact.position);
    }
    if let Struck::Player(victim) = impact.struck
        && let Some(mut player) = level.player(victim)
        && player.session().is_some_and(is_targetable)
    {
        let push = away(impact.velocity, BASE_ARROW_PUSH);
        player.strike(0.0, Cause::Projectile(impact.thrower), None, push);
    }
}

fn drop_at_impact(level: &mut Control<'_, Projectiles>, impact: &Impact, item: ItemStack) {
    let place = match impact.struck {
        Struck::Block { position, face } => adjacent_block(position, face).unwrap_or(position),
        Struck::Player(_) => block_of(impact.position),
    };
    level.drop_item(place, item);
}

fn face_offset(face: u8) -> Option<[i8; 3]> {
    match face {
        0 => Some([0, -1, 0]),
        1 => Some([0, 1, 0]),
        2 => Some([0, 0, -1]),
        3 => Some([0, 0, 1]),
        4 => Some([-1, 0, 0]),
        5 => Some([1, 0, 0]),
        _ => None,
    }
}

fn adjacent_block([x, y, z]: [i32; 3], face: u8) -> Option<[i32; 3]> {
    let offset = face_offset(face)?;
    Some([
        x.checked_add(i32::from(offset[0]))?,
        y.checked_add(i32::from(offset[1]))?,
        z.checked_add(i32::from(offset[2]))?,
    ])
}

fn offset_by_face(position: [f32; 3], face: u8, distance: f32) -> [f32; 3] {
    let Some(offset) = face_offset(face) else {
        return position;
    };
    std::array::from_fn(|axis| position[axis] + f32::from(offset[axis]) * distance)
}

fn burst_wind_charge(level: &mut Control<'_, Projectiles>, impact: &Impact) {
    let burst = match impact.struck {
        Struck::Block { face, .. } => offset_by_face(impact.position, face, WIND_BURST_OFFSET),
        Struck::Player(_) => impact.position,
    };
    level.show_effect(&Particle::wind_burst(), burst);
    level.play_sound(&Sound::new(WIND_BURST_SOUND), burst);
    if let Struck::Player(victim) = impact.struck
        && let Some(mut player) = level.player(victim)
        && player.session().is_some_and(is_targetable)
    {
        let cause = Cause::Projectile(impact.thrower);
        let damage = player.session().map_or(WIND_CHARGE_DAMAGE, |session| {
            session.resist(WIND_CHARGE_DAMAGE, cause)
        });
        player.hurt(damage, cause);
    }
    for id in level.players() {
        let push = {
            let shared: &Level = level;
            let Some(session) = shared.player(id) else {
                continue;
            };
            if !session.is_alive()
                || session.game_mode() == GameMode::Spectator
                || session.is_flying()
            {
                continue;
            }
            let distance = point_distance(burst, session.position());
            if distance >= WIND_CHARGE_RADIUS {
                continue;
            }
            let exposure = shared.blast_exposure(burst, id);
            let strength = (1.0 - distance / WIND_CHARGE_RADIUS) * WIND_CHARGE_PUSH * exposure;
            if strength <= 0.0 {
                continue;
            }
            let (eyes, _) = session.aim();
            let away: [f32; 3] = std::array::from_fn(|axis| eyes[axis] - burst[axis]);
            let length = point_distance([0.0; 3], away);
            let direction = if length > 0.0 {
                away.map(|axis| axis / length)
            } else {
                [0.0, 1.0, 0.0]
            };
            direction.map(|axis| axis * strength)
        };
        if let Some(mut player) = level.player(id) {
            if push[1] > 0.0 {
                player.lift(push);
            } else {
                player.push(push);
            }
        }
    }
}

fn point_distance(left: [f32; 3], right: [f32; 3]) -> f32 {
    left.iter()
        .zip(right)
        .map(|(a, b)| (a - b) * (a - b))
        .sum::<f32>()
        .sqrt()
}

fn in_cloud_range(center: [f32; 3], radius: f32, feet: [f32; 3]) -> bool {
    let dx = feet[0] - center[0];
    let dz = feet[2] - center[2];
    dx * dx + dz * dz <= radius * radius && (feet[1] - center[1]).abs() <= CLOUD_HEIGHT
}

#[allow(clippy::cast_possible_truncation)]
fn block_of(position: [f32; 3]) -> [i32; 3] {
    position.map(|axis| axis.floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32)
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
            apply_action(
                &mut player,
                Cause::Projectile(impact.thrower),
                spec.action,
                scale,
            );
        }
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
