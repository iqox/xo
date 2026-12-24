use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_player::{Control, Death, Decision, Module, PlayerId, PlayerView};
use xo_protocol::{GameMode, INPUT_START_SNEAKING};
use xo_testing::{GROUND, TestServer};

const FLOOR: [i32; 3] = [2, GROUND, 2];
const ABOVE: [i32; 3] = [2, GROUND + 1, 2];
const BESIDE: [i32; 3] = [3, GROUND, 2];
const ABOVE_BESIDE: [i32; 3] = [3, GROUND + 1, 2];

struct Giver;

impl Module for Giver {
    type Player = ();

    fn may_die(&mut self, _: &mut PlayerView<'_, ()>, _: &mut Death) -> Decision {
        Decision::allow_if(false, "")
    }

    fn sneaked(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: bool) {
        if let Some(stone) = level.block("stone") {
            assert_eq!(level.set_block(ABOVE, stone), Ok(()));
        }
        let Some(mut shulker) = level.item("undyed_shulker_box", 1) else {
            return;
        };
        let diamond = [(
            "Name".to_owned(),
            NbtTag::String("minecraft:diamond".to_owned()),
        )];
        let items = NbtTag::List(vec![NbtTag::Compound(diamond.into())]);
        shulker.nbt = Some(Arc::new(NbtTag::Compound(
            [("Items".to_owned(), items)].into(),
        )));
        if let Some(mut player) = level.player(id) {
            player.give(shulker);
            player.kill();
        }
    }
}

fn server() -> (TestServer, PlayerId) {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    assert_eq!(server.level_mut().install(Giver), Ok(()));
    let ana = server.join("Ana");
    server.ticks(10);
    (server, ana)
}

#[test]
fn a_shulker_box_with_items_is_not_placed_and_lost() {
    let (mut server, ana) = server();
    server.press(ana, INPUT_START_SNEAKING);
    server.ticks(2);
    let held = |server: &TestServer| {
        let player = server.player(ana);
        player.and_then(|player| player.inventory().held().map(|held| held.count))
    };
    assert_eq!(held(&server), Some(1));
    server.click_block(ana, BESIDE);
    assert_eq!(server.block_at(ABOVE_BESIDE), Some("minecraft:air"));
    assert_eq!(held(&server), Some(1));
}

#[test]
fn a_death_that_a_module_refuses_takes_no_health() {
    let (mut server, ana) = server();
    server.press(ana, INPUT_START_SNEAKING);
    server.ticks(2);
    let health = server.player(ana).map(|player| player.health());
    assert_eq!(health, Some(20.0));
}

#[test]
fn half_of_a_double_chest_replaced_by_a_module_frees_the_other() {
    let (mut server, ana) = server();
    assert!(server.hold(ana, "chest", 2));
    server.click_block(ana, FLOOR);
    server.ticks(4);
    server.click_block(ana, BESIDE);
    let is_joined = |server: &TestServer| {
        let data = server.level().world().block_data(ABOVE_BESIDE);
        data.map(|data| data.get("pairx").is_some())
    };
    assert_eq!(is_joined(&server), Some(true));
    server.press(ana, INPUT_START_SNEAKING);
    server.ticks(2);
    assert_eq!(server.block_at(ABOVE), Some("minecraft:stone"));
    assert_eq!(is_joined(&server), Some(false));
}
