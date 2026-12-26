use xo_gameplay::hazards;
use xo_player::{
    Cause, Combat, Control, Effect, FULL_AIR, Module, PlaySession, PlayerControl, PlayerId, seconds,
};
use xo_protocol::{Enchantment, GameMode};
use xo_testing::{SPAWN, TestServer};

type Act = Box<dyn FnOnce(&mut Control<'_, Once>, PlayerId) + Send>;

struct Once(Option<(PlayerId, Act)>);

impl Module for Once {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(Combat::default());
        if let Some((id, act)) = self.0.take() {
            act(level, id);
        }
    }
}

fn with(
    server: &mut TestServer,
    id: PlayerId,
    act: impl FnOnce(&mut Control<'_, Once>, PlayerId) + Send + 'static,
) {
    let once = Once(Some((id, Box::new(act))));
    assert_eq!(server.level_mut().install(once), Ok(()));
    server.start();
}

fn change(
    server: &mut TestServer,
    id: PlayerId,
    act: impl FnOnce(&mut PlayerControl<'_>) + Send + 'static,
) {
    with(server, id, |level, id| {
        if let Some(mut player) = level.player(id) {
            act(&mut player);
        }
    });
}

fn field(game_mode: GameMode) -> (TestServer, PlayerId) {
    let mut server = match TestServer::new(game_mode) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    assert_eq!(server.level_mut().install(hazards::module()), Ok(()));
    let ana = server.join("Ana");
    server.ticks(20);
    (server, ana)
}

#[allow(clippy::cast_possible_truncation)]
fn feet() -> [i32; 3] {
    SPAWN.map(|axis| axis.floor() as i32)
}

fn put(server: &mut TestServer, id: PlayerId, up: i32, name: &'static str) {
    with(server, id, move |level, _| {
        let [x, y, z] = feet();
        let block = level.block(name);
        assert!(block.is_some(), "{name}");
        if let Some(block) = block {
            assert_eq!(level.set_block([x, y + up, z], block), Ok(()));
        }
    });
}

fn health(server: &TestServer, id: PlayerId) -> Option<f32> {
    server.player(id).map(PlaySession::health)
}

fn burns(server: &TestServer, id: PlayerId) -> Option<bool> {
    server.player(id).map(|session| session.pose().burning)
}

fn air(server: &TestServer, id: PlayerId) -> Option<u16> {
    server.player(id).map(PlaySession::air)
}

#[test]
fn each_block_hurts_what_it_hurts_in_the_game() {
    let cases = [
        ("minecraft:lava", 0, 16.0, true),
        ("minecraft:fire", 0, 19.0, true),
        ("minecraft:soul_fire", 0, 18.0, true),
        ("minecraft:campfire", 0, 19.0, false),
        ("minecraft:soul_campfire", 0, 18.0, false),
        ("minecraft:cactus", 0, 19.0, false),
        ("minecraft:magma", -1, 19.0, false),
        ("minecraft:stone", 1, 19.0, false),
        ("minecraft:glass", 1, 20.0, false),
        ("minecraft:stone", -1, 20.0, false),
        ("minecraft:sweet_berry_bush", 0, 20.0, false),
    ];
    for (name, up, left, is_burning) in cases {
        let (mut server, ana) = field(GameMode::Survival);
        put(&mut server, ana, up, name);
        server.ticks(3);
        assert_eq!(health(&server, ana), Some(left), "{name}");
        assert_eq!(burns(&server, ana), Some(is_burning), "{name}");
    }
}

fn is_near(left: Option<f32>, right: f32) -> bool {
    left.is_some_and(|left| (left - right).abs() < 0.001)
}

#[test]
fn what_is_worn_and_resistance_soften_what_they_soften_in_the_game() {
    let cases = [
        ("minecraft:lava", 0, 2.24, 0.68),
        ("minecraft:cactus", 0, 0.56, 0.68),
        ("minecraft:stone", 1, 1.0, 0.68),
    ];
    for (name, up, through_armour, through_protection) in cases {
        for (is_enchanted, resistance) in [(false, 0), (true, 0), (true, 2)] {
            let (mut server, ana) = field(GameMode::Survival);
            let mut armour = ["diamond_chestplate", "diamond_boots"]
                .map(|piece| server.level().item(piece, 1).unwrap());
            if is_enchanted {
                armour = armour.map(|piece| piece.enchanted(Enchantment::Protection, 4));
            }
            change(&mut server, ana, move |player| {
                let [chest, boots] = armour;
                player.set_armour(1, Some(chest)).set_armour(3, Some(boots));
                player.add_effect(Effect::Resistance, resistance, seconds(60));
            });
            put(&mut server, ana, up, name);
            server.ticks(3);
            let protected = if is_enchanted {
                through_protection
            } else {
                1.0
            };
            let spared = 1.0 - 0.2 * f32::from(resistance);
            let left = 20.0 - through_armour * protected * spared;
            assert!(is_near(health(&server, ana), left), "{name} {left}");
        }
    }
}

#[test]
fn armour_does_not_soften_burning_and_its_enchantments_do() {
    for (enchantment, harm) in [(None, 1.0), (Some(Enchantment::Protection), 0.84)] {
        let (mut server, ana) = field(GameMode::Survival);
        let chest = server.level().item("diamond_chestplate", 1).unwrap();
        let chest = match enchantment {
            Some(enchantment) => chest.enchanted(enchantment, 4),
            None => chest,
        };
        change(&mut server, ana, move |player| {
            player.set_armour(1, Some(chest)).ignite(seconds(5));
        });
        server.ticks(110);
        assert!(is_near(health(&server, ana), 20.0 - 5.0 * harm));
    }
}

#[test]
fn a_sick_player_burns_too() {
    let (mut server, ana) = field(GameMode::Survival);
    change(&mut server, ana, |player| {
        player.add_effect(Effect::Wither, 10, 4).ignite(1);
    });
    server.tick();
    assert_eq!(health(&server, ana), Some(18.0));
}

#[test]
fn a_fireproof_player_is_still_hurt_by_the_rest() {
    let (mut server, ana) = field(GameMode::Survival);
    change(&mut server, ana, |player| {
        player.add_effect(Effect::FireResistance, 1, seconds(60));
    });
    put(&mut server, ana, 0, "minecraft:lava");
    put(&mut server, ana, 1, "minecraft:stone");
    server.ticks(3);
    assert_eq!(health(&server, ana), Some(19.0));
}

#[test]
fn a_player_beside_lava_is_not_in_it() {
    let (mut server, ana) = field(GameMode::Survival);
    put(&mut server, ana, -1, "minecraft:lava");
    let [x, y, z] = SPAWN;
    server.walk_to(ana, [x + 0.6, y - 0.0004, z]);
    server.ticks(3);
    assert_eq!(health(&server, ana), Some(20.0));
    assert_eq!(burns(&server, ana), Some(false));
}

#[test]
fn a_waterlogged_block_gives_no_air() {
    let (mut server, ana) = field(GameMode::Survival);
    put(&mut server, ana, 1, "minecraft:kelp");
    with(&mut server, ana, |level, _| {
        let [x, y, z] = feet();
        let water = level.block("minecraft:water").unwrap();
        assert_eq!(level.set_second_layer([x, y + 1, z], water), Ok(()));
    });
    server.ticks(100);
    assert!(air(&server, ana) < Some(210));
}

#[test]
fn a_block_hurts_twice_a_second() {
    let (mut server, ana) = field(GameMode::Survival);
    put(&mut server, ana, 0, "minecraft:cactus");
    server.ticks(41);
    assert_eq!(health(&server, ana), Some(15.0));
}

#[test]
fn nothing_hurts_in_creative() {
    for name in ["minecraft:lava", "minecraft:cactus", "minecraft:water"] {
        let (mut server, ana) = field(GameMode::Creative);
        put(&mut server, ana, 0, name);
        put(&mut server, ana, 1, name);
        server.ticks(400);
        assert_eq!(health(&server, ana), Some(20.0), "{name}");
        assert_eq!(burns(&server, ana), Some(false), "{name}");
        assert_eq!(air(&server, ana), Some(FULL_AIR), "{name}");
    }
}

#[test]
fn a_fire_goes_on_after_leaving_it_and_ends_by_itself() {
    let (mut server, ana) = field(GameMode::Survival);
    change(&mut server, ana, |player| {
        player.ignite(seconds(8));
    });
    server.ticks(100);
    assert_eq!(health(&server, ana), Some(15.0));
    assert_eq!(burns(&server, ana), Some(true));
    server.ticks(200);
    assert_eq!(health(&server, ana), Some(12.0));
    assert_eq!(burns(&server, ana), Some(false));
}

#[test]
fn fire_protection_shortens_a_fire() {
    let (mut server, ana) = field(GameMode::Survival);
    let boots = server.level().item("minecraft:diamond_boots", 1);
    let boots = boots.map(|boots| boots.enchanted(Enchantment::FireProtection, 4));
    assert!(boots.is_some());
    change(&mut server, ana, |player| {
        player.set_armour(3, boots);
        player.ignite(seconds(8));
    });
    server.ticks(200);
    assert!(is_near(health(&server, ana), 20.0 - 4.0 * 0.72));
}

#[test]
fn water_and_resistance_put_a_fire_out() {
    let (mut server, ana) = field(GameMode::Survival);
    change(&mut server, ana, |player| {
        player.ignite(seconds(8));
    });
    put(&mut server, ana, 0, "minecraft:water");
    server.ticks(30);
    assert_eq!(burns(&server, ana), Some(false));
    assert_eq!(health(&server, ana), Some(20.0));

    let (mut server, ana) = field(GameMode::Survival);
    change(&mut server, ana, |player| {
        player.add_effect(Effect::FireResistance, 1, seconds(60));
    });
    put(&mut server, ana, 0, "minecraft:lava");
    server.ticks(60);
    assert_eq!(burns(&server, ana), Some(false));
    assert_eq!(health(&server, ana), Some(20.0));
}

#[test]
fn air_runs_out_under_water_and_comes_back() {
    let (mut server, ana) = field(GameMode::Survival);
    put(&mut server, ana, 0, "minecraft:water");
    put(&mut server, ana, 1, "minecraft:water");
    server.ticks(290);
    assert_eq!(health(&server, ana), Some(20.0));
    assert!(air(&server, ana) < Some(20));
    server.ticks(35);
    assert_eq!(health(&server, ana), Some(18.0));
    server.ticks(20);
    assert_eq!(health(&server, ana), Some(16.0));
    put(&mut server, ana, 1, "minecraft:air");
    server.ticks(70);
    assert_eq!(air(&server, ana), Some(FULL_AIR));
    assert_eq!(health(&server, ana), Some(16.0));
}

#[test]
fn water_breathing_keeps_the_air() {
    let (mut server, ana) = field(GameMode::Survival);
    change(&mut server, ana, |player| {
        player.add_effect(Effect::WaterBreathing, 1, seconds(60));
    });
    put(&mut server, ana, 0, "minecraft:water");
    put(&mut server, ana, 1, "minecraft:water");
    server.ticks(100);
    assert_eq!(air(&server, ana), Some(FULL_AIR));
}

#[test]
fn a_death_puts_the_fire_out_and_gives_the_air_back() {
    let (mut server, ana) = field(GameMode::Survival);
    change(&mut server, ana, |player| {
        player
            .set_air(3)
            .ignite(seconds(60))
            .hurt(19.0, Cause::Fire);
    });
    server.ticks(30);
    assert_eq!(health(&server, ana), Some(0.0));
    server.ticks(20);
    server.respawn(ana);
    server.ticks(2);
    assert_eq!(health(&server, ana), Some(20.0));
    assert_eq!(burns(&server, ana), Some(false));
    assert_eq!(air(&server, ana), Some(FULL_AIR));
}
