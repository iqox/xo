use xo_gameplay::{hunger, meals};
use xo_player::{
    Cause, Combat, Control, Damage, Effect, Hunger, Module, PlaySession, PlayerControl, PlayerId,
};
use xo_protocol::{Enchantment, GameMode};
use xo_testing::{SPAWN, TestServer};

type Act = Box<dyn FnOnce(&mut PlayerControl<'_>) + Send>;

struct Once(Option<(PlayerId, Act)>);

impl Module for Once {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(Combat::default());
        if let Some((id, act)) = self.0.take()
            && let Some(mut player) = level.player(id)
        {
            act(&mut player);
        }
    }
}

fn with(
    server: &mut TestServer,
    id: PlayerId,
    act: impl FnOnce(&mut PlayerControl<'_>) + Send + 'static,
) {
    let once = Once(Some((id, Box::new(act))));
    assert_eq!(server.level_mut().install(once), Ok(()));
    server.start();
}

fn table() -> (TestServer, PlayerId) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    assert_eq!(server.level_mut().install(meals::module()), Ok(()));
    let ana = server.join("Ana");
    server.ticks(20);
    with(&mut server, ana, |player| {
        player.set_hunger(Hunger {
            food: 10,
            saturation: 0.0,
            exhaustion: 0.0,
        });
    });
    (server, ana)
}

fn eat(server: &mut TestServer, id: PlayerId, name: &str, metadata: u32) {
    let stack = server.level().item(name, 1);
    assert!(stack.is_some(), "{name}");
    with(server, id, move |player| {
        if let Some(mut stack) = stack {
            stack.metadata = metadata;
            player.set_item(0, Some(stack));
        }
    });
    server.select(id, 0);
    server.click_air(id);
    server.ticks(41);
    server.click_air(id);
    server.tick();
}

fn effects(server: &TestServer, id: PlayerId) -> Vec<(Effect, u8)> {
    let session = server.player(id);
    let active = Effect::ALL
        .into_iter()
        .filter_map(|effect| session.and_then(|session| session.effect(effect)));
    active.map(|active| (active.effect, active.level)).collect()
}

fn health(server: &TestServer, id: PlayerId) -> f32 {
    server.player(id).map_or(-1.0, PlaySession::health)
}

fn hunger(server: &TestServer, id: PlayerId) -> Hunger {
    let hunger = server.player(id).map(PlaySession::hunger);
    hunger.unwrap_or_default()
}

#[test]
fn golden_apples_give_what_they_give_in_the_game() {
    let (mut server, ana) = table();
    eat(&mut server, ana, "golden_apple", 0);
    assert_eq!(
        effects(&server, ana),
        [(Effect::Regeneration, 2), (Effect::Absorption, 1)]
    );
    eat(&mut server, ana, "enchanted_golden_apple", 0);
    let strongest = [
        (Effect::Regeneration, 2),
        (Effect::Resistance, 1),
        (Effect::FireResistance, 1),
        (Effect::Absorption, 4),
    ];
    assert_eq!(effects(&server, ana), strongest);
    eat(&mut server, ana, "golden_apple", 0);
    assert_eq!(effects(&server, ana), strongest);
}

#[test]
fn poison_leaves_one_point_of_health_and_wither_kills() {
    for (effect, left) in [(Effect::Poison, 1.0), (Effect::Wither, 0.0)] {
        let (mut server, ana) = table();
        with(&mut server, ana, move |player| {
            player.hurt(16.0, Cause::Other("test"));
            player.add_effect(effect, 1, 400);
        });
        server.ticks(300);
        assert_eq!(health(&server, ana), left, "{effect:?}");
    }
}

#[test]
fn poison_hurts_every_second_and_a_quarter_whatever_the_armour() {
    let (mut server, ana) = table();
    let plate = server.level().item("diamond_chestplate", 1);
    with(&mut server, ana, move |player| {
        if let Some(plate) = plate {
            player.set_armour(1, Some(plate.enchanted(Enchantment::Protection, 4)));
        }
        player.add_effect(Effect::Poison, 1, 100);
    });
    server.ticks(101);
    assert_eq!(health(&server, ana), 16.0);
}

#[test]
fn milk_ends_every_effect_and_honey_only_the_poison() {
    let (mut server, ana) = table();
    let sicken = |server: &mut TestServer| {
        with(server, ana, |player| {
            player.add_effect(Effect::Poison, 1, 4_000);
            player.add_effect(Effect::Speed, 1, 4_000);
        });
    };
    sicken(&mut server);
    eat(&mut server, ana, "honey_bottle", 0);
    assert_eq!(effects(&server, ana), [(Effect::Speed, 1)]);
    sicken(&mut server);
    eat(&mut server, ana, "milk_bucket", 0);
    assert_eq!(effects(&server, ana), []);
}

#[test]
fn potions_and_stews_follow_their_number() {
    let meals = [
        ("potion", 14, Some((Effect::Speed, 1))),
        ("potion", 12, Some((Effect::FireResistance, 1))),
        ("potion", 0, None),
        ("potion", u32::MAX, None),
        ("suspicious_stew", 2, Some((Effect::Weakness, 1))),
        ("suspicious_stew", 99, None),
        ("spider_eye", 0, Some((Effect::Poison, 1))),
    ];
    for (name, metadata, expected) in meals {
        let (mut server, ana) = table();
        eat(&mut server, ana, name, metadata);
        let expected: Vec<_> = expected.into_iter().collect();
        assert_eq!(effects(&server, ana), expected, "{name} {metadata}");
    }
    let (mut server, ana) = table();
    eat(&mut server, ana, "suspicious_stew", 5);
    assert_eq!(hunger(&server, ana).food, 16);
}

#[test]
fn long_potions_last_as_long_as_in_the_game() {
    for (metadata, effect, seconds) in [
        (29, Effect::Regeneration, 120),
        (26, Effect::Poison, 120),
        (15, Effect::Speed, 480),
    ] {
        let (mut server, ana) = table();
        eat(&mut server, ana, "potion", metadata);
        let session = server.player(ana);
        let active = session.and_then(|session| session.effect(effect));
        let left = active.map(|active| active.ticks.div_ceil(20));
        assert!(
            left.is_some_and(|left| (seconds - 5..=seconds).contains(&left)),
            "{effect:?} {left:?}"
        );
    }
}

#[test]
fn the_hunger_of_bad_food_tires_only_with_the_part_of_the_hunger() {
    for has_hunger in [false, true] {
        let (mut server, ana) = table();
        if has_hunger {
            assert_eq!(server.level_mut().install(hunger::module()), Ok(()));
            server.start();
        }
        with(&mut server, ana, |player| {
            player.add_effect(Effect::Hunger, 1, 1_000);
        });
        server.ticks(900);
        let food = hunger(&server, ana).food;
        assert_eq!(food, if has_hunger { 9 } else { 10 });
    }
}

#[test]
fn a_chorus_fruit_ends_on_solid_ground_nearby() {
    let (mut server, ana) = table();
    let mut has_moved = false;
    for _ in 0..4 {
        let before = server.player(ana).map_or(SPAWN, PlaySession::position);
        eat(&mut server, ana, "chorus_fruit", 0);
        let after = server.player(ana).map_or(SPAWN, PlaySession::position);
        has_moved |= before != after;
        assert!((after[0] - before[0]).abs() <= 9.0);
        assert!((after[2] - before[2]).abs() <= 9.0);
        assert_eq!(after[1], SPAWN[1]);
    }
    assert!(has_moved);
}

struct Burns;

impl Module for Burns {
    type Player = u32;

    fn hurt(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &Damage) {
        if let Some(burns) = level.data(id) {
            *burns += 1;
            assert_eq!(*burns, 1);
        }
    }
}

#[test]
fn fire_does_nothing_to_who_resists_it() {
    let (mut server, ana) = table();
    assert_eq!(server.level_mut().install(Burns), Ok(()));
    let burn = |server: &mut TestServer| {
        with(server, ana, |player| {
            player.hurt(4.0, Cause::Fire);
        });
        server.ticks(20);
    };
    burn(&mut server);
    assert_eq!(health(&server, ana), 16.0);
    with(&mut server, ana, |player| {
        player.add_effect(Effect::FireResistance, 1, 1_000);
    });
    burn(&mut server);
    assert_eq!(health(&server, ana), 16.0);
}
