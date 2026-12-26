use std::sync::Arc;

use xo_gameplay::hunger::Appetite;
use xo_gameplay::{experience, hunger};
use xo_player::{
    Cause, Combat, Control, Experience, FIRST_PUPPET_ID, Hunger, Module, PlaySession,
    PlayerControl, PlayerId, Puppet,
};
use xo_protocol::{
    BLOCK_ACTION_PREDICT_DESTROY, BlockAction, Enchantment, GameMode, INPUT_START_JUMPING,
    INPUT_START_SPRINTING, ItemStack, Skin,
};
use xo_testing::{GROUND, SPAWN, TestServer};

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

struct Doll;

impl Module for Doll {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        let doll = Puppet::new("Doll", Arc::new(Skin::default()));
        assert!(level.add_puppet(doll).is_ok());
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

fn survival(appetite: Appetite) -> (TestServer, PlayerId) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    assert_eq!(server.level_mut().install(appetite), Ok(()));
    let rewards = experience::module();
    assert_eq!(server.level_mut().install(rewards), Ok(()));
    let ana = server.join("Ana");
    server.ticks(20);
    (server, ana)
}

fn feed(server: &mut TestServer, id: PlayerId, food: u8, saturation: f32) {
    with(server, id, move |player| {
        player.set_hunger(Hunger {
            food,
            saturation,
            exhaustion: 0.0,
        });
    });
}

fn hunger(server: &TestServer, id: PlayerId) -> Hunger {
    let hunger = server.player(id).map(PlaySession::hunger);
    hunger.unwrap_or_default()
}

fn health(server: &TestServer, id: PlayerId) -> f32 {
    server.player(id).map_or(-1.0, PlaySession::health)
}

fn learned(server: &TestServer, id: PlayerId) -> Experience {
    let experience = server.player(id).map(PlaySession::experience);
    experience.unwrap_or_default()
}

fn wound(server: &mut TestServer, id: PlayerId, amount: f32) {
    with(server, id, move |player| {
        player.hurt(amount, Cause::Other("test"));
    });
}

fn is_near(left: f32, right: f32) -> bool {
    (left - right).abs() < 0.01
}

#[test]
fn walking_is_free_and_sprinting_and_jumping_tire() {
    let (mut server, ana) = survival(hunger::module());
    let [x, y, z] = SPAWN;
    server.walk_to(ana, [x + 0.5, y, z]);
    server.tick();
    assert_eq!(hunger(&server, ana), Hunger::default());
    server.press(ana, INPUT_START_SPRINTING);
    server.walk_to(ana, [x, y, z]);
    server.tick();
    assert!(is_near(hunger(&server, ana).exhaustion, 0.05));
    server.press(ana, INPUT_START_JUMPING);
    server.tick();
    assert!(is_near(hunger(&server, ana).exhaustion, 0.25));
}

#[test]
fn tiredness_takes_the_saturation_first_and_then_the_food() {
    let (mut server, ana) = survival(hunger::module());
    feed(&mut server, ana, 10, 1.0);
    let jump = |server: &mut TestServer, times: u32| {
        for _ in 0..times {
            server.press(ana, INPUT_START_JUMPING);
            server.tick();
        }
    };
    jump(&mut server, 82);
    assert_eq!(
        (hunger(&server, ana).food, hunger(&server, ana).saturation),
        (10, 0.0)
    );
    jump(&mut server, 82);
    assert_eq!(hunger(&server, ana).food, 9);
}

#[test]
fn a_fed_player_heals_and_pays_for_it() {
    let (mut server, ana) = survival(hunger::module());
    feed(&mut server, ana, 18, 0.0);
    wound(&mut server, ana, 4.0);
    server.ticks(75);
    assert_eq!(health(&server, ana), 16.0);
    server.ticks(10);
    assert_eq!(health(&server, ana), 17.0);
    assert_eq!(hunger(&server, ana).food, 17);
    server.ticks(200);
    assert_eq!(health(&server, ana), 17.0);
    feed(&mut server, ana, 20, 12.0);
    server.ticks(12);
    assert_eq!(health(&server, ana), 18.0);
}

#[test]
fn starvation_stops_where_the_server_says() {
    for (limit, expected) in [(None, 10.0), (Some(1.0), 1.0)] {
        let appetite = hunger::module();
        let appetite = match limit {
            Some(limit) => appetite.starving_down_to(limit),
            None => appetite,
        };
        let (mut server, ana) = survival(appetite);
        feed(&mut server, ana, 0, 0.0);
        server.ticks(85);
        assert_eq!(health(&server, ana), 19.0);
        server.ticks(80 * 25);
        assert_eq!(health(&server, ana), expected);
    }
    let (mut server, ana) = survival(hunger::module().starving_down_to(0.0));
    feed(&mut server, ana, 0, 0.0);
    wound(&mut server, ana, 19.0);
    server.messages(ana);
    server.ticks(90);
    assert_eq!(health(&server, ana), 0.0);
    let said = server.messages(ana);
    assert!(
        said.iter().any(|line| line == "Ana starved to death"),
        "{said:?}"
    );
    server.respawn(ana);
    server.tick();
    assert_eq!(hunger(&server, ana), Hunger::default());
}

#[test]
fn bread_fills_the_bar_and_cannot_be_eaten_with_it_full() {
    let (mut server, ana) = survival(hunger::module());
    feed(&mut server, ana, 13, 0.0);
    assert!(server.hold(ana, "bread", 5));
    let eat = |server: &mut TestServer| {
        server.click_air(ana);
        server.ticks(32);
        server.click_air(ana);
        server.tick();
    };
    let left = |server: &TestServer| {
        let session = server.player(ana);
        let held = session.and_then(|session| session.inventory().held());
        held.map(|held| held.count)
    };
    eat(&mut server);
    assert_eq!(
        (hunger(&server, ana).food, hunger(&server, ana).saturation),
        (18, 6.0)
    );
    eat(&mut server);
    assert_eq!(
        (hunger(&server, ana).food, hunger(&server, ana).saturation),
        (20, 12.0)
    );
    eat(&mut server);
    assert_eq!(left(&server), Some(3));
}

#[test]
fn dried_kelp_fills_as_in_the_game() {
    assert!(hunger::FOODS.contains(&("dried_kelp", 1, 0.6)));
}

#[test]
fn every_food_of_the_module_can_be_eaten() {
    let (mut server, ana) = survival(hunger::module());
    for food in hunger::FOODS {
        feed(&mut server, ana, 1, 0.0);
        assert!(server.hold(ana, food.0, 1), "{}", food.0);
        server.click_air(ana);
        server.ticks(40);
        server.click_air(ana);
        server.tick();
        assert_eq!(hunger(&server, ana).food, 1 + food.1, "{}", food.0);
        with(&mut server, ana, |player| {
            player.clear_items();
        });
    }
}

#[test]
fn creative_players_and_puppets_never_get_hungry() {
    let (mut server, ana) = survival(hunger::module());
    feed(&mut server, ana, 0, 0.0);
    with(&mut server, ana, |player| {
        player.set_game_mode(GameMode::Creative);
    });
    server.ticks(200);
    assert_eq!(health(&server, ana), 20.0);
    assert_eq!(server.level_mut().install(Doll), Ok(()));
    server.start();
    let puppet = FIRST_PUPPET_ID;
    assert_eq!(health(&server, puppet), 20.0);
    wound(&mut server, puppet, 4.0);
    server.ticks(200);
    assert_eq!(health(&server, puppet), 16.0);
}

fn dig(server: &mut TestServer, id: PlayerId, block: &str) {
    let place = [2, GROUND + 1, 0];
    let [x, y, z] = place;
    server.console(&format!("fill {x} {y} {z} {x} {y} {z} {block}"));
    server.ticks(3);
    server.break_block(id, place);
    for _ in 0..60 {
        server.input(id, |_| {});
        server.tick();
    }
    server.input(id, |input| {
        input.block_actions.push(BlockAction {
            action: BLOCK_ACTION_PREDICT_DESTROY,
            position: place,
            face: 1,
        });
    });
    server.tick();
    assert_eq!(server.block_at(place), Some("minecraft:air"), "{block}");
}

#[test]
fn an_ore_teaches_only_when_it_breaks_apart() {
    let (mut server, ana) = survival(hunger::module());
    let pickaxe = server.level().item("diamond_pickaxe", 1);
    let silky = pickaxe.clone();
    let silky = silky.map(|pickaxe| pickaxe.enchanted(Enchantment::SilkTouch, 1));
    with(&mut server, ana, move |player| {
        player.set_item(0, pickaxe).set_item(1, silky);
    });
    server.select(ana, 0);
    dig(&mut server, ana, "stone");
    assert_eq!(learned(&server, ana), Experience::default());
    server.select(ana, 1);
    dig(&mut server, ana, "diamond_ore");
    assert_eq!(learned(&server, ana), Experience::default());
    server.select(ana, 0);
    dig(&mut server, ana, "diamond_ore");
    let gained = learned(&server, ana);
    let points = gained.progress * 7.0;
    assert!(
        gained.level == 1 || (2.9..=7.0).contains(&points),
        "{gained:?}"
    );
}

#[test]
fn a_dead_player_loses_the_levels_and_the_killer_gets_a_part() {
    let (mut server, ana) = survival(hunger::module());
    let leo = server.join("Leo");
    server.ticks(80);
    with(&mut server, leo, |player| {
        player.set_experience(Experience {
            level: 3,
            progress: 0.5,
        });
        player.set_hunger(Hunger {
            food: 10,
            ..Hunger::default()
        });
        player.hurt(19.5, Cause::Other("test"));
    });
    server.ticks(20);
    server.attack(ana, leo);
    server.ticks(2);
    assert_eq!(health(&server, leo), 0.0);
    assert_eq!(learned(&server, leo), Experience::default());
    assert_eq!(learned(&server, ana), Experience::default().plus(21));
    server.leave(leo);
    server.ticks(2);
    assert_eq!(learned(&server, ana), Experience::default().plus(21));
}

#[test]
fn food_taken_with_the_wrong_name_gives_nothing() {
    let (mut server, ana) = survival(hunger::module());
    feed(&mut server, ana, 5, 0.0);
    let before = hunger(&server, ana);
    let stone: Option<ItemStack> = server.level().item("stone", 1);
    with(&mut server, ana, move |player| {
        player.set_item(0, stone);
    });
    server.click_air(ana);
    server.ticks(40);
    server.click_air(ana);
    server.tick();
    assert_eq!(hunger(&server, ana), before);
}

#[test]
fn a_cake_has_seven_slices_for_who_is_hungry() {
    const CAKE: [i32; 3] = [0, GROUND + 1, 1];
    let (mut server, ana) = survival(hunger::module());
    let [x, y, z] = CAKE;
    server.console(&format!("fill {x} {y} {z} {x} {y} {z} cake"));
    server.ticks(5);
    let bite = |server: &mut TestServer| {
        server.click_block(ana, CAKE);
        server.ticks(6);
    };
    bite(&mut server);
    assert_eq!(bites(&server, CAKE), Some(0));
    feed(&mut server, ana, 1, 0.0);
    for taken in 1..=6 {
        bite(&mut server);
        assert_eq!(bites(&server, CAKE), Some(taken));
        assert_eq!(i32::from(hunger(&server, ana).food), 1 + 2 * taken);
    }
    bite(&mut server);
    assert_eq!(server.block_at(CAKE), Some("minecraft:air"));
    assert_eq!(hunger(&server, ana).food, 15);
}

fn bites(server: &TestServer, position: [i32; 3]) -> Option<i32> {
    let block = server.level().terrain().block(position)?;
    server.level().block_property(block, "bite_counter")
}
