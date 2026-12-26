use xo_player::{
    Cause, Combat, Control, Damage, Death, Decision, InventoryItems, Module, PlayerId, PlayerView,
    Zone, ZoneRules, Zones,
};
use xo_protocol::{ACTOR_EVENT_HURT, Enchantment, GameMode, GamePacket, ItemStack, Text};
use xo_testing::{GROUND, SPAWN, TestServer};

const NEAR: [f32; 3] = [2.5, 64.0, 0.5];
const DELAY: u32 = 10;
const NOTHING: [[f32; 3]; 0] = [];

struct Duel(Combat);

impl Module for Duel {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(self.0);
    }
}

struct Dress(PlayerId, Box<InventoryItems>);

impl Module for Dress {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        if let Some(mut player) = level.player(self.0) {
            for (slot, item) in self.1.slots.iter().enumerate() {
                player.set_item(slot, item.clone());
            }
            for (piece, item) in self.1.armour.iter().enumerate() {
                player.set_armour(piece, item.clone());
            }
        }
    }
}

fn duel(combat: Combat) -> (TestServer, PlayerId, PlayerId) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    assert_eq!(server.level_mut().install(Duel(combat)), Ok(()));
    server.start();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.walk_to(luis, NEAR);
    server.ticks(3);
    server.packets(ana);
    server.packets(luis);
    (server, ana, luis)
}

fn dress(server: &mut TestServer, id: PlayerId, items: InventoryItems) {
    let dress = Dress(id, Box::new(items));
    assert_eq!(server.level_mut().install(dress), Ok(()));
    server.start();
    server.packets(id);
}

fn item(server: &TestServer, name: &str) -> ItemStack {
    match server.level().item(name, 1) {
        Some(item) => item,
        None => unreachable!("{name} must exist"),
    }
}

fn arm(server: &mut TestServer, id: PlayerId, weapon: ItemStack) {
    let mut items = InventoryItems::default();
    items.slots[0] = Some(weapon);
    dress(server, id, items);
}

fn lost(server: &TestServer, id: PlayerId) -> f32 {
    server
        .player(id)
        .map_or(-1.0, |session| 20.0 - session.health())
}

fn is_near(left: f32, right: f32) -> bool {
    (left - right).abs() < 1e-3
}

fn pushes(packets: &[GamePacket], id: PlayerId) -> Vec<[f32; 3]> {
    let pushes = packets.iter().filter_map(|packet| match packet {
        GamePacket::SetActorMotion(motion) if motion.runtime_id == id => Some(motion.velocity),
        _ => None,
    });
    pushes.collect()
}

fn sounds(packets: &[GamePacket]) -> Vec<&str> {
    let sounds = packets.iter().filter_map(|packet| match packet {
        GamePacket::WorldSound(sound) => Some(sound.sound),
        _ => None,
    });
    sounds.collect()
}

fn hurts(packets: &[GamePacket]) -> usize {
    let is_hurt = |packet: &&GamePacket| matches!(packet, GamePacket::ActorEvent(event) if event.event == ACTOR_EVENT_HURT);
    packets.iter().filter(is_hurt).count()
}

#[test]
fn ten_hits_in_the_air_push_exactly_the_same() {
    let (mut server, ana, luis) = duel(Combat::default());
    for hit in 0..10_u8 {
        let height = 64.0 + 0.2 * f32::from(hit % 7);
        server.walk_to(luis, [2.5, height, 0.5]);
        server.packets(luis);
        server.attack(ana, luis);
        let packets = server.packets(luis);
        assert_eq!(pushes(&packets, luis), [[0.4, 0.4, 0.0]], "hit {hit}");
        let is_correction = |packet: &GamePacket| matches!(packet, GamePacket::MovePlayer(_));
        assert!(!packets.iter().any(is_correction));
        for _ in 0..DELAY {
            server.tick();
        }
        assert_eq!(pushes(&server.packets(luis), luis), NOTHING);
    }
    assert!(is_near(lost(&server, luis), 10.0));
}

#[test]
fn two_clicks_in_one_tick_are_one_hit() {
    let (mut server, ana, luis) = duel(Combat::default());
    let sword = item(&server, "diamond_sword");
    let mut items = InventoryItems::default();
    items.slots[1] = Some(sword);
    dress(&mut server, ana, items);
    server.attack(ana, luis);
    server.select(ana, 1);
    server.attack(ana, luis);
    assert!(is_near(lost(&server, luis), 1.0));
    let packets = server.packets(luis);
    assert_eq!(pushes(&packets, luis).len(), 1);
    assert_eq!(hurts(&packets), 1);
}

#[test]
fn the_delay_is_exactly_ten_ticks() {
    let (mut server, ana, luis) = duel(Combat::default());
    server.attack(ana, luis);
    for _ in 1..DELAY {
        server.tick();
        server.attack(ana, luis);
        assert!(is_near(lost(&server, luis), 1.0));
    }
    server.tick();
    server.attack(ana, luis);
    assert!(is_near(lost(&server, luis), 2.0));

    let (mut server, ana, luis) = duel(Combat::default().delay(3));
    server.attack(ana, luis);
    server.ticks(3);
    server.attack(ana, luis);
    assert!(is_near(lost(&server, luis), 2.0));
}

#[test]
fn swings_and_hits_send_no_sound_of_their_own() {
    let (mut server, ana, luis) = duel(Combat::default());
    server.packets(ana);
    server.packets(luis);
    for tick in 0..=DELAY {
        server.attack(ana, luis);
        for viewer in [ana, luis] {
            let packets = server.packets(viewer);
            assert_eq!(sounds(&packets), [""; 0], "tick {tick}");
            assert_eq!(hurts(&packets), usize::from(tick % DELAY == 0));
        }
        server.tick();
    }
}

#[test]
fn a_stronger_hit_during_the_delay_deals_only_the_difference() {
    let (mut server, ana, luis) = duel(Combat::default());
    let eva = server.join("Eva");
    server.walk_to(eva, NEAR);
    server.ticks(2);
    let sword = item(&server, "diamond_sword");
    arm(&mut server, eva, sword);
    server.attack(ana, luis);
    server.packets(luis);
    server.ticks(4);
    server.attack(eva, luis);
    let packets = server.packets(luis);
    assert!(is_near(lost(&server, luis), 8.0), "{}", lost(&server, luis));
    assert_eq!(pushes(&packets, luis), NOTHING);
    server.ticks(6);
    server.attack(ana, luis);
    assert_eq!(pushes(&server.packets(luis), luis).len(), 1);
}

#[test]
fn a_hit_needs_reach_and_the_server_remembers_where_the_victim_was() {
    let (mut server, ana, luis) = duel(Combat::default());
    server.walk_to(luis, [5.0, 64.0, 0.5]);
    server.ticks(12);
    server.attack(ana, luis);
    assert!(is_near(lost(&server, luis), 0.0));

    let (mut server, ana, luis) = duel(Combat::default());
    server.walk_to(luis, [4.0, 64.0, 0.5]);
    server.ticks(12);
    server.walk_to(luis, [6.5, 64.0, 0.5]);
    server.tick();
    server.attack(ana, luis);
    assert!(is_near(lost(&server, luis), 1.0));

    let (mut server, ana, luis) = duel(Combat::default().reach(8.0));
    server.walk_to(luis, [8.5, 64.0, 0.5]);
    server.ticks(12);
    server.attack(ana, luis);
    assert!(is_near(lost(&server, luis), 1.0));
}

#[test]
fn nothing_hurts_without_combat_or_in_creative_or_oneself() {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.ticks(3);
    server.attack(ana, luis);
    assert!(is_near(lost(&server, luis), 0.0));

    let (mut server, ana, luis) = duel(Combat::default());
    server.attack(ana, ana);
    server.tick();
    server.attack(ana, 9_999);
    server.console("gamemode creative Luis");
    server.tick();
    server.attack(ana, luis);
    server.tick();
    server.console("gamemode spectator Ana");
    server.console("gamemode survival Luis");
    server.tick();
    server.attack(ana, luis);
    assert!(is_near(lost(&server, ana), 0.0));
    assert!(is_near(lost(&server, luis), 0.0));
}

#[test]
fn a_falling_attacker_lands_a_critical_hit() {
    let (mut server, ana, luis) = duel(Combat::default());
    let sword = item(&server, "diamond_sword");
    arm(&mut server, ana, sword.enchanted(Enchantment::Sharpness, 5));
    let [x, y, z] = SPAWN;
    server.walk_to(ana, [x, y + 1.0, z]);
    server.walk_to(ana, [x, y + 0.6, z]);
    server.packets(luis);
    server.attack(ana, luis);
    let expected = (8.0 + 3.0) * 1.5;
    assert!(
        is_near(lost(&server, luis), expected),
        "{}",
        lost(&server, luis)
    );
    let shown = server.packets(luis);
    let animations = shown.iter().filter(
        |packet| matches!(packet, GamePacket::Animate(animate) if animate.runtime_id == luis),
    );
    assert_eq!(animations.count(), 2);
}

#[test]
fn armour_and_protection_reduce_a_hit_and_wear() {
    let (mut server, ana, luis) = duel(Combat::default());
    let sword = item(&server, "diamond_sword");
    arm(&mut server, ana, sword);
    let mut items = InventoryItems::default();
    for (slot, piece) in items
        .armour
        .iter_mut()
        .zip(["helmet", "chestplate", "leggings", "boots"])
    {
        let piece = item(&server, &format!("diamond_{piece}"));
        *slot = Some(piece.enchanted(Enchantment::Protection, 4));
    }
    dress(&mut server, luis, items);
    server.attack(ana, luis);
    let expected = 8.0 * 0.2 * 0.4;
    let dealt = lost(&server, luis);
    assert!(dealt < 8.0 * 0.2, "{dealt}");
    assert!(dealt >= expected - 1e-3, "{dealt}");

    let is_worn = |item: Option<&ItemStack>| {
        let nbt = item.and_then(|item| item.nbt.as_deref());
        nbt.is_some_and(|nbt| nbt.get("Damage").is_some())
    };
    let ana = server.player(ana).map(|session| session.inventory());
    assert!(is_worn(ana.and_then(|inventory| inventory.held())));
    let luis = server.player(luis);
    assert!(luis.is_some_and(|session| {
        let armour = session.inventory().armour();
        armour.iter().all(|piece| is_worn(Some(&piece.stack)))
    }));
}

#[test]
fn knockback_and_netherite_change_the_push() {
    let (mut server, ana, luis) = duel(Combat::default().push(0.5, 0.3));
    server.attack(ana, luis);
    assert_eq!(pushes(&server.packets(luis), luis), [[0.5, 0.3, 0.0]]);

    let (mut server, ana, luis) = duel(Combat::default());
    let sword = item(&server, "stone_sword");
    arm(&mut server, ana, sword.enchanted(Enchantment::Knockback, 2));
    server.attack(ana, luis);
    let push = pushes(&server.packets(luis), luis);
    assert!(is_near(push[0][0], 1.2) && is_near(push[0][1], 0.4));

    let (mut server, ana, luis) = duel(Combat::default());
    let mut items = InventoryItems::default();
    items.armour[1] = Some(item(&server, "netherite_chestplate"));
    dress(&mut server, luis, items);
    server.attack(ana, luis);
    let push = pushes(&server.packets(luis), luis);
    assert!(is_near(push[0][0], 0.36), "{push:?}");
}

#[test]
fn two_players_in_the_same_place_are_pushed_where_the_attacker_looks() {
    let (mut server, ana, luis) = duel(Combat::default());
    server.walk_to(luis, SPAWN);
    server.tick();
    server.packets(luis);
    server.attack(ana, luis);
    let push = pushes(&server.packets(luis), luis);
    let [x, _, z] = push[0];
    assert!(is_near(x.hypot(z), 0.4), "{push:?}");
}

#[test]
fn a_zone_without_fighting_protects_both() {
    let (mut server, ana, luis) = duel(Combat::default());
    let rules = ZoneRules {
        fighting: false,
        ..ZoneRules::default()
    };
    let lobby = Zone::between([2, GROUND, -4], [6, GROUND + 20, 4]);
    assert_eq!(
        server
            .level_mut()
            .install(Zones::default().with(lobby, rules)),
        Ok(())
    );
    server.attack(ana, luis);
    server.tick();
    server.attack(luis, ana);
    assert!(is_near(lost(&server, luis), 0.0));
    assert!(is_near(lost(&server, ana), 0.0));
}

struct Halved;

impl Module for Halved {
    type Player = u32;

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(Combat::default());
    }

    fn may_hurt(
        &mut self,
        victim: &mut PlayerView<'_, u32>,
        attacker: Option<&mut PlayerView<'_, u32>>,
        damage: &mut Damage,
    ) -> Decision {
        if let Some(attacker) = attacker {
            *attacker.data += 1;
            *victim.data += 10;
            damage.amount = (*attacker.data + *victim.data) as f32 / 2.0;
            damage.push = None;
            damage.immunity = 0;
        }
        Decision::Allow
    }
}

#[test]
fn a_module_reads_both_players_and_changes_the_hit() {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    assert_eq!(server.level_mut().install(Halved), Ok(()));
    server.start();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.ticks(3);
    server.packets(luis);
    server.attack(ana, luis);
    assert!(is_near(lost(&server, luis), 5.5));
    assert_eq!(pushes(&server.packets(luis), luis), NOTHING);
    server.tick();
    server.attack(ana, luis);
    assert!(is_near(lost(&server, luis), 16.5));
}

fn armoured(enchantment: Enchantment) -> (TestServer, PlayerId) {
    let (mut server, _, luis) = duel(Combat::default());
    let mut items = InventoryItems::default();
    items.armour[1] = Some(item(&server, "diamond_chestplate").enchanted(enchantment, 4));
    dress(&mut server, luis, items);
    (server, luis)
}

fn left_of_ten(enchantment: Enchantment, cause: Cause) -> f32 {
    let (server, luis) = armoured(enchantment);
    let session = server.player(luis);
    session.map_or(-1.0, |session| session.resist(10.0, cause))
}

#[test]
fn each_protection_resists_its_own_kind_of_harm() {
    use Enchantment::{BlastProtection, FireProtection, ProjectileProtection, Protection};
    let armour = 1.0 - 8.0 * 0.04;
    let special = |points: f32| 1.0 - points * 0.04;
    for (enchantment, cause, expected) in [
        (Protection, Cause::Attack(1), 10.0 * armour * special(4.0)),
        (ProjectileProtection, Cause::Attack(1), 10.0 * armour),
        (
            Protection,
            Cause::Projectile(None),
            10.0 * armour * special(4.0),
        ),
        (
            ProjectileProtection,
            Cause::Projectile(Some(1)),
            10.0 * armour * special(9.0),
        ),
        (
            BlastProtection,
            Cause::Explosion(None),
            10.0 * armour * special(9.0),
        ),
        (ProjectileProtection, Cause::Explosion(None), 10.0 * armour),
        (FireProtection, Cause::Fire, 10.0 * armour * special(7.0)),
        (BlastProtection, Cause::Fire, 10.0 * armour),
        (Protection, Cause::Void, 10.0),
        (Protection, Cause::Other("magic"), 10.0),
    ] {
        let left = left_of_ten(enchantment, cause);
        assert!(
            is_near(left, expected),
            "{enchantment:?} {cause:?} {left} {expected}"
        );
    }
}

struct Coroner;

impl Module for Coroner {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(Combat::default());
    }

    fn may_hurt(
        &mut self,
        _: &mut PlayerView<'_, ()>,
        attacker: Option<&mut PlayerView<'_, ()>>,
        damage: &mut Damage,
    ) -> Decision {
        let weapon = damage.weapon.as_ref();
        let sharpness = weapon.map(|weapon| weapon.enchantment_level(Enchantment::Sharpness));
        if sharpness == Some(5) && attacker.is_some() {
            damage.amount = 40.0;
        }
        Decision::Allow
    }

    fn died(&mut self, level: &mut Control<'_, Self>, _: PlayerId, death: &Death) {
        let weapon = death.weapon.as_ref();
        let weapon = weapon
            .and_then(|weapon| weapon.custom_name())
            .unwrap_or("nothing");
        level.broadcast(format!("{:?} with {weapon}", death.cause));
    }
}

fn murder() -> (TestServer, PlayerId, PlayerId) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    assert_eq!(server.level_mut().install(Coroner), Ok(()));
    server.start();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.walk_to(luis, NEAR);
    server.ticks(3);
    server.packets(luis);
    (server, ana, luis)
}

#[test]
fn a_module_reads_the_weapon_that_hurt_and_killed() {
    let (mut server, ana, luis) = murder();
    let sword = item(&server, "stone_sword").named("Fang");
    arm(&mut server, ana, sword.enchanted(Enchantment::Sharpness, 5));
    server.attack(ana, luis);
    server.ticks(2);
    let told = server.messages(luis);
    let expected = format!("Attack({ana}) with Fang");
    assert!(told.contains(&expected), "{told:?}");
}

struct Harmful(PlayerId, Cause, Option<ItemStack>);

impl Module for Harmful {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        if let Some(mut player) = level.player(self.0) {
            player.hurt_with(30.0, self.1, self.2.take());
        }
    }
}

#[test]
fn each_cause_has_its_own_words_and_credits_who_did_it() {
    for (cause, weapon, key, words) in [
        (
            Cause::Projectile(Some(1)),
            Some("Bow"),
            "death.attack.arrow",
            2,
        ),
        (Cause::Projectile(None), None, "death.attack.generic", 1),
        (
            Cause::Explosion(Some(1)),
            None,
            "death.attack.explosion.player",
            2,
        ),
        (Cause::Explosion(None), None, "death.attack.explosion", 1),
        (Cause::Fire, None, "death.attack.onFire", 1),
    ] {
        let (mut server, ana, luis) = murder();
        let cause = match cause {
            Cause::Projectile(Some(_)) => Cause::Projectile(Some(ana)),
            Cause::Explosion(Some(_)) => Cause::Explosion(Some(ana)),
            cause => cause,
        };
        let item = weapon.map(|name| item(&server, "bow").named(name));
        let harmful = Harmful(luis, cause, item);
        assert_eq!(server.level_mut().install(harmful), Ok(()));
        server.start();
        server.ticks(2);
        let packets = server.packets(luis);
        let died = packets.iter().find_map(|packet| match packet {
            GamePacket::Text(Text::Translation { key, parameters }) => {
                key.starts_with("death").then_some((*key, parameters.len()))
            }
            _ => None,
        });
        assert_eq!(died, Some((key, words)));
        let told = format!("{cause:?} with {}", weapon.unwrap_or("nothing"));
        assert!(packets.contains(&GamePacket::Text(Text::System(told))));
        assert_eq!(cause.attacker().is_some(), words == 2);
    }
}
