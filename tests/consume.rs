use std::sync::mpsc::{Sender, channel};

use xo_player::{Control, Decision, Effect, Module, PlaySession, PlayerId, PlayerView, seconds};
use xo_protocol::{
    ACTOR_FLAG_USING_ITEM, GameMode, GamePacket, InventoryTransaction, ItemStack, METADATA_FLAGS,
    MetadataValue,
};
use xo_testing::TestServer;

const MEALS: [(&str, u16); 3] = [("golden_apple", 5), ("potion", 1), ("stone", 9)];

#[derive(Default)]
struct Kitchen {
    refuses: bool,
}

impl Module for Kitchen {
    type Player = ();

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        let items = MEALS.map(|(name, count)| level.item(name, count));
        if let Some(mut player) = level.player(id) {
            for (slot, item) in items.into_iter().enumerate() {
                player.set_item(slot, item);
            }
        }
    }

    fn may_consume(&mut self, _: &mut PlayerView<'_, ()>, _: &ItemStack) -> Decision {
        Decision::allow_if(!self.refuses, "not now")
    }

    fn consumed(&mut self, level: &mut Control<'_, Self>, id: PlayerId, stack: &ItemStack) {
        assert_eq!(stack.count, 1);
        if let Some(mut player) = level.player(id) {
            player.add_effect(Effect::Regeneration, 2, seconds(5));
            assert!(!player.is_cooling_down("golden_apple"));
            assert!(player.cool_down("golden_apple", 100));
            assert!(player.is_cooling_down("golden_apple"));
            assert!(!player.cool_down("no_such_item", 100));
        }
    }
}

fn kitchen(mode: GameMode, refuses: bool) -> (TestServer, PlayerId) {
    let Ok(mut server) = TestServer::new(mode) else {
        unreachable!("the game data is valid");
    };
    let installed = server.level_mut().install(Kitchen { refuses });
    assert_eq!(installed, Ok(()));
    let ana = server.join("Ana");
    server.ticks(20);
    (server, ana)
}

fn count(server: &TestServer, id: PlayerId, slot: usize) -> u16 {
    let inventory = server.player(id).map(PlaySession::inventory);
    let item = inventory.and_then(|inventory| inventory.slot(slot));
    item.map_or(0, |item| item.count)
}

fn has_eaten(server: &TestServer, id: PlayerId) -> bool {
    let level = server
        .player(id)
        .map(|player| player.effect_level(Effect::Regeneration));
    level.is_some_and(|level| level > 0)
}

fn eat(server: &mut TestServer, id: PlayerId, ticks: u32) {
    server.click_air(id);
    server.ticks(ticks);
    server.click_air(id);
    server.tick();
}

#[test]
fn a_whole_meal_takes_one_item_and_tells_the_modules() {
    let (mut server, ana) = kitchen(GameMode::Survival, false);
    eat(&mut server, ana, 10);
    assert_eq!(count(&server, ana, 0), 5);
    assert!(!has_eaten(&server, ana));
    server.ticks(22);
    server.click_air(ana);
    server.tick();
    assert_eq!(count(&server, ana, 0), 4);
    assert!(has_eaten(&server, ana));
}

#[test]
fn letting_go_or_changing_the_item_starts_again() {
    let (mut server, ana) = kitchen(GameMode::Survival, false);
    let release = GamePacket::InventoryTransaction(InventoryTransaction::ReleaseItem);
    server.click_air(ana);
    server.ticks(30);
    server.send(ana, release);
    eat(&mut server, ana, 10);
    assert_eq!(count(&server, ana, 0), 5);
    server.ticks(20);
    server.select(ana, 1);
    server.select(ana, 0);
    server.click_air(ana);
    assert_eq!(count(&server, ana, 0), 5);
}

#[test]
fn a_potion_leaves_its_bottle_and_a_stone_cannot_be_eaten() {
    let (mut server, ana) = kitchen(GameMode::Survival, false);
    server.select(ana, 1);
    eat(&mut server, ana, 32);
    let bottle = server
        .level()
        .item("glass_bottle", 1)
        .map(|item| item.network_id);
    let left = server
        .player(ana)
        .and_then(|player| player.inventory().slot(1));
    assert_eq!(left.map(|item| item.network_id), bottle);
    server.select(ana, 2);
    eat(&mut server, ana, 40);
    assert_eq!(count(&server, ana, 2), 9);
}

#[test]
fn a_refused_meal_keeps_the_item_and_creative_never_spends_it() {
    let (mut server, ana) = kitchen(GameMode::Survival, true);
    eat(&mut server, ana, 40);
    assert_eq!(count(&server, ana, 0), 5);
    assert!(!has_eaten(&server, ana));
    let (mut server, ana) = kitchen(GameMode::Creative, false);
    eat(&mut server, ana, 40);
    assert_eq!(count(&server, ana, 0), 5);
    assert!(has_eaten(&server, ana));
}

#[test]
fn the_others_see_the_player_eating() {
    let (mut server, ana) = kitchen(GameMode::Survival, false);
    let leo = server.join("Leo");
    server.ticks(20);
    server.packets(leo);
    let shown = |server: &mut TestServer| {
        let packets = server.packets(leo).into_iter();
        let flags = packets.filter_map(|packet| match packet {
            GamePacket::SetActorData(data) if data.runtime_id == ana => {
                data.metadata.0.get(&METADATA_FLAGS).cloned()
            }
            _ => None,
        });
        flags.last().map(|flags| match flags {
            MetadataValue::Long(flags) => flags >> ACTOR_FLAG_USING_ITEM & 1 == 1,
            _ => false,
        })
    };
    server.click_air(ana);
    server.ticks(2);
    assert_eq!(shown(&mut server), Some(true));
    server.ticks(32);
    server.click_air(ana);
    server.ticks(2);
    assert_eq!(shown(&mut server), Some(false));
}

#[test]
fn an_item_that_cools_down_cannot_be_eaten_yet() {
    let (mut server, ana) = kitchen(GameMode::Survival, false);
    server.packets(ana);
    eat(&mut server, ana, 32);
    assert_eq!(count(&server, ana, 0), 4);
    let told = |packet: &GamePacket| matches!(packet, GamePacket::ItemCooldown(cooldown) if cooldown.ticks == 100);
    assert!(server.packets(ana).iter().any(told));
    eat(&mut server, ana, 40);
    assert_eq!(count(&server, ana, 0), 4);
    server.ticks(60);
    eat(&mut server, ana, 32);
    assert_eq!(count(&server, ana, 0), 3);
}

struct Archery(Sender<(u16, u8)>);

impl Module for Archery {
    type Player = ();

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        let bow = level.item("bow", 1);
        if let Some(mut player) = level.player(id) {
            player.set_item(0, bow);
        }
    }

    fn released(&mut self, _: &mut Control<'_, Self>, _: PlayerId, stack: &ItemStack, ticks: u8) {
        assert_eq!(self.0.send((stack.count, ticks)), Ok(()));
    }
}

#[test]
fn a_released_bow_tells_how_long_it_was_drawn() {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    let (sender, released) = channel();
    assert_eq!(server.level_mut().install(Archery(sender)), Ok(()));
    let ana = server.join("Ana");
    server.ticks(20);
    let release = || GamePacket::InventoryTransaction(InventoryTransaction::ReleaseItem);
    server.send(ana, release());
    server.click_air(ana);
    server.ticks(20);
    server.send(ana, release());
    server.send(ana, release());
    server.ticks(2);
    assert_eq!(released.try_recv(), Ok((1, 20)));
    assert!(released.try_recv().is_err());
    server.click_air(ana);
    server.ticks(5);
    server.select(ana, 1);
    server.send(ana, release());
    server.ticks(2);
    assert!(released.try_recv().is_err());
}

#[test]
fn bread_needs_hunger_and_a_golden_apple_does_not() {
    let (mut server, ana) = kitchen(GameMode::Survival, false);
    server.hold(ana, "bread", 5);
    server.tick();
    let held = |server: &TestServer| {
        let held = server
            .player(ana)
            .and_then(|player| player.inventory().held());
        held.map(|held| held.count)
    };
    assert_eq!(held(&server), Some(5));
    eat(&mut server, ana, 40);
    assert_eq!(held(&server), Some(5));
    struct Hunger;
    impl Module for Hunger {
        type Player = ();
        fn swung(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
            assert!(
                level
                    .player(id)
                    .map(|mut player| player.set_food(19).session().map(PlaySession::food))
                    == Some(Some(19))
            );
        }
    }
    assert_eq!(server.level_mut().install(Hunger), Ok(()));
    server.press(ana, xo_protocol::INPUT_MISSED_SWING);
    server.ticks(2);
    eat(&mut server, ana, 40);
    assert_eq!(held(&server), Some(4));
}

#[test]
fn a_meal_does_not_go_on_with_another_item_in_the_hand() {
    let (mut server, ana) = kitchen(GameMode::Survival, false);
    server.click_air(ana);
    server.hold(ana, "stone", 1);
    server.hold(ana, "golden_apple", 5);
    server.ticks(40);
    server.click_air(ana);
    assert!(!has_eaten(&server, ana));
}
