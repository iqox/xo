use std::sync::Arc;

use xo_player::{
    Cause, Combat, Control, Experience, FULL_FOOD, HIGHEST_LEVEL, Hunger, Module, PlayerControl,
    PlayerId, PlayerProfile, PlayerRecord,
};
use xo_protocol::{
    GameMode, GamePacket, INPUT_START_SPRINTING, InventoryTransaction, Skin, StackAction,
};
use xo_testing::TestServer;

type Act = Box<dyn FnOnce(&mut PlayerControl<'_>) + Send>;

const HUNGRY: Hunger = Hunger {
    food: 9,
    saturation: 2.5,
    exhaustion: 1.25,
};
const LEARNED: Experience = Experience {
    level: 12,
    progress: 0.25,
};
const FOOD: &str = "minecraft:player.hunger";
const SATURATION: &str = "minecraft:player.saturation";
const EXHAUSTION: &str = "minecraft:player.exhaustion";
const LEVEL: &str = "minecraft:player.level";
const PROGRESS: &str = "minecraft:player.experience";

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

fn server() -> TestServer {
    match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    }
}

fn ana() -> PlayerProfile {
    PlayerProfile {
        name: "Ana".to_owned(),
        uuid: [7; 16],
        xuid: "77".to_owned(),
        play_fab_id: String::new(),
        skin: Arc::new(Skin::default()),
    }
}

fn joined() -> (TestServer, PlayerId) {
    let mut server = server();
    let id = server.join_as(ana());
    server.ticks(20);
    server.packets(id);
    (server, id)
}

fn hunger(server: &TestServer, id: PlayerId) -> Option<Hunger> {
    server.player(id).map(|session| session.hunger())
}

fn experience(server: &TestServer, id: PlayerId) -> Option<Experience> {
    server.player(id).map(|session| session.experience())
}

fn shown(server: &mut TestServer, id: PlayerId) -> Vec<(String, f32)> {
    let packets = server.packets(id).into_iter();
    let updates = packets.filter_map(|packet| match packet {
        GamePacket::UpdateAttributes(update) => Some(update.attributes),
        _ => None,
    });
    let bars = [FOOD, SATURATION, EXHAUSTION, LEVEL, PROGRESS];
    let values = updates.flatten().map(|bar| (bar.name, bar.value));
    values
        .filter(|(name, _)| bars.contains(&name.as_str()))
        .collect()
}

fn bars(values: &[(&str, f32)]) -> Vec<(String, f32)> {
    let named = values
        .iter()
        .map(|(name, value)| ((*name).to_owned(), *value));
    named.collect()
}

fn record(server: &mut TestServer) -> PlayerRecord {
    server.save();
    match server.stored(&ana().account()) {
        Some(record) => record.clone(),
        None => unreachable!("the player was not saved"),
    }
}

fn count(server: &TestServer, id: PlayerId, name: &str) -> u16 {
    let wanted = server.level().item(name, 1).map(|item| item.network_id);
    let items = server.player(id).map(|session| session.inventory().items());
    let stacks = items.into_iter().flat_map(|items| {
        let slots = items.slots.into_iter();
        slots.chain([items.offhand, items.cursor]).chain(items.grid)
    });
    let carried = stacks
        .flatten()
        .map(|stack| (stack.network_id, stack.count));
    let dropped = server.level().dropped_items().iter();
    let dropped = dropped.map(|(_, item)| (item.stack().network_id, item.stack().count));
    carried
        .chain(dropped)
        .filter(|(item, _)| Some(*item) == wanted)
        .map(|(_, count)| count)
        .sum()
}

#[test]
fn without_modules_nothing_is_shown_saved_or_changed() {
    let mut server = server();
    let id = server.join_as(ana());
    server.ticks(20);
    server.press(id, INPUT_START_SPRINTING);
    server.ticks(400);
    assert_eq!(shown(&mut server, id), Vec::new());
    assert_eq!(hunger(&server, id), Some(Hunger::default()));
    server.leave(id);
    let record = record(&mut server);
    assert_eq!((record.hunger, record.experience), (None, None));
}

#[test]
fn hunger_is_bounded_and_told_only_when_the_bar_can_change() {
    let (mut server, id) = joined();
    with(&mut server, id, |player| {
        player.set_hunger(Hunger {
            food: 200,
            saturation: 99.0,
            exhaustion: f32::INFINITY,
        });
    });
    let full = [(FOOD, 20.0), (SATURATION, 20.0), (EXHAUSTION, 0.0)];
    assert_eq!(shown(&mut server, id), bars(&full));
    with(&mut server, id, |player| {
        player.set_hunger(Hunger {
            food: 3,
            saturation: 7.0,
            exhaustion: 100.0,
        });
    });
    let low = [(FOOD, 3.0), (SATURATION, 3.0), (EXHAUSTION, 5.0)];
    assert_eq!(shown(&mut server, id), bars(&low));
    with(&mut server, id, |player| {
        player.set_hunger(Hunger {
            food: 3,
            saturation: 3.0,
            exhaustion: -1.0,
        });
    });
    assert_eq!(shown(&mut server, id), Vec::new());
    assert_eq!(
        hunger(&server, id).map(|hunger| hunger.exhaustion),
        Some(0.0)
    );
}

#[test]
fn hunger_and_experience_return_with_the_player() {
    let (mut server, id) = joined();
    with(&mut server, id, |player| {
        player.set_hunger(HUNGRY).set_experience(LEARNED);
    });
    server.leave(id);
    let record = record(&mut server);
    assert_eq!(record.hunger, Some(HUNGRY));
    assert_eq!(record.experience, Some(LEARNED));
    let id = server.join_as(ana());
    server.ticks(20);
    assert_eq!(hunger(&server, id), Some(HUNGRY));
    assert_eq!(experience(&server, id), Some(LEARNED));
    let expected = [
        (FOOD, 9.0),
        (SATURATION, 2.5),
        (EXHAUSTION, 1.25),
        (LEVEL, 12.0),
        (PROGRESS, 0.25),
    ];
    assert_eq!(shown(&mut server, id), bars(&expected));
}

#[test]
fn a_countdown_and_a_borrowed_appetite_are_not_saved() {
    let (mut server, id) = joined();
    with(&mut server, id, |player| {
        player.set_experience(LEARNED);
        player.set_food(4).show_experience(3, 0.5);
    });
    let expected = [
        (LEVEL, 12.0),
        (PROGRESS, 0.25),
        (FOOD, 4.0),
        (LEVEL, 3.0),
        (PROGRESS, 0.5),
    ];
    assert_eq!(shown(&mut server, id), bars(&expected));
    assert_eq!(experience(&server, id), Some(LEARNED));
    server.leave(id);
    let record = record(&mut server);
    assert_eq!((record.hunger, record.experience), (None, Some(LEARNED)));
}

#[test]
fn hunger_and_experience_go_along_to_another_world() {
    let (mut server, id) = joined();
    assert!(server.add_world("arena", GameMode::Survival).is_ok());
    with(&mut server, id, |player| {
        player.set_hunger(HUNGRY).set_experience(LEARNED);
        assert!(player.send_to("arena"));
    });
    server.ticks(5);
    assert_eq!(server.whereabouts(id), Some("arena"));
    assert_eq!(hunger(&server, id), Some(HUNGRY));
    assert_eq!(experience(&server, id), Some(LEARNED));
    let shown = shown(&mut server, id);
    let last = |name: &str| shown.iter().rfind(|(bar, _)| bar == name).map(|bar| bar.1);
    assert_eq!((last(FOOD), last(LEVEL)), (Some(9.0), Some(12.0)));
}

#[test]
fn a_kept_state_brings_back_hunger_and_experience() {
    let (mut server, id) = joined();
    with(&mut server, id, |player| {
        player.set_hunger(HUNGRY).set_experience(LEARNED);
        assert!(player.keep_state());
        player.set_hunger(Hunger::default());
        player.set_experience(Experience::default());
    });
    with(&mut server, id, |player| {
        assert!(player.restore_state());
    });
    assert_eq!(hunger(&server, id), Some(HUNGRY));
    assert_eq!(experience(&server, id), Some(LEARNED));
}

#[test]
fn a_hungry_player_cannot_sprint_even_if_the_client_says_so() {
    let (mut server, id) = joined();
    let sprints = |server: &TestServer| server.player(id).map(|session| session.pose().sprinting);
    server.press(id, INPUT_START_SPRINTING);
    assert_eq!(sprints(&server), Some(true));
    with(&mut server, id, |player| {
        player.set_hunger(Hunger { food: 6, ..HUNGRY });
    });
    assert_eq!(sprints(&server), Some(false));
    server.press(id, INPUT_START_SPRINTING);
    assert_eq!(sprints(&server), Some(false));
    with(&mut server, id, |player| {
        player.set_hunger(Hunger { food: 7, ..HUNGRY });
    });
    server.press(id, INPUT_START_SPRINTING);
    assert_eq!(sprints(&server), Some(true));
}

#[test]
fn leaving_while_dead_does_not_keep_the_hunger_of_that_life() {
    let (mut server, id) = joined();
    with(&mut server, id, |player| {
        player.set_hunger(Hunger { food: 0, ..HUNGRY }).kill();
    });
    server.ticks(2);
    server.leave(id);
    assert_eq!(record(&mut server).hunger, None);
}

#[test]
fn points_fill_the_levels_of_the_game() {
    let none = Experience::default();
    for (points, level) in [(6, 0), (7, 1), (352, 16), (1_395, 30), (1_507, 31)] {
        assert_eq!(none.plus(points).level, level, "{points}");
    }
    assert_eq!(none.plus(1_395).progress, 0.0);
    let mut one_by_one = none;
    for _ in 0..5_000 {
        one_by_one = one_by_one.plus(1);
    }
    assert_eq!(one_by_one, none.plus(5_000));
    let highest = none.plus(u32::MAX);
    assert_eq!((highest.level, highest.progress), (HIGHEST_LEVEL, 0.0));
    let broken = Experience {
        level: u16::MAX,
        progress: f32::NAN,
    };
    assert_eq!(broken.plus(u32::MAX), highest);
}

fn at_the_table(food: u8) -> (TestServer, PlayerId) {
    let (mut server, id) = joined();
    assert!(server.hold(id, "bread", 5));
    with(&mut server, id, move |player| {
        player.set_hunger(Hunger { food, ..HUNGRY });
    });
    (server, id)
}

#[test]
fn a_meal_cannot_be_hurried_by_clicking_on_every_tick() {
    let (mut server, id) = at_the_table(9);
    for _ in 0..27 {
        for _ in 0..5 {
            server.click_air(id);
        }
        server.tick();
    }
    assert_eq!(count(&server, id, "bread"), 5);
    server.ticks(5);
    for _ in 0..5 {
        server.click_air(id);
    }
    assert_eq!(count(&server, id, "bread"), 4);
}

#[test]
fn nothing_is_eaten_with_a_full_bar_or_an_empty_hand() {
    let (mut server, id) = at_the_table(FULL_FOOD);
    server.click_air(id);
    server.ticks(40);
    server.click_air(id);
    assert_eq!(count(&server, id, "bread"), 5);
    let (mut server, id) = at_the_table(9);
    server.click_air(id);
    server.ticks(20);
    server.select(id, 8);
    server.ticks(20);
    server.click_air(id);
    server.select(id, 0);
    server.click_air(id);
    server.ticks(10);
    server.click_air(id);
    assert_eq!(count(&server, id, "bread"), 5);
}

#[test]
fn moving_or_dropping_the_food_while_eating_makes_no_copies() {
    let (mut server, id) = at_the_table(9);
    server.click_air(id);
    server.ticks(20);
    server.open_inventory(id);
    let take = StackAction::Take {
        count: 5,
        source: server.inventory_slot(id, 0),
        destination: server.cursor_slot(id),
    };
    assert!(server.move_items(id, vec![take]));
    server.ticks(20);
    server.click_air(id);
    assert_eq!(count(&server, id, "bread"), 5);

    let (mut server, id) = at_the_table(9);
    server.click_air(id);
    server.ticks(20);
    for _ in 0..5 {
        server.drop_held(id);
    }
    server.ticks(12);
    server.click_air(id);
    server.tick();
    assert!(count(&server, id, "bread") <= 5);
}

#[test]
fn dying_or_leaving_while_eating_keeps_every_loaf_once() {
    let (mut server, id) = at_the_table(9);
    server.click_air(id);
    server.ticks(31);
    with(&mut server, id, |player| {
        player.hurt(100.0, Cause::Fall);
    });
    server.click_air(id);
    server.ticks(2);
    assert_eq!(count(&server, id, "bread"), 5);
    server.respawn(id);
    server.click_air(id);
    assert_eq!(count(&server, id, "bread"), 5);

    let (mut server, id) = at_the_table(9);
    server.click_air(id);
    server.ticks(31);
    server.leave(id);
    server.click_air(id);
    server.send(
        id,
        GamePacket::InventoryTransaction(InventoryTransaction::ReleaseItem),
    );
    let saved = record(&mut server).items.slots;
    let saved: u16 = saved.iter().flatten().map(|stack| stack.count).sum();
    assert_eq!(saved, 5);
}
