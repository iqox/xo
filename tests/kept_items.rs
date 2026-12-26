use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_player::{Control, Death, Decision, Module, PlayerId, PlayerView};
use xo_protocol::{
    BLOCK_ACTION_PREDICT_DESTROY, BlockAction, GameMode, GamePacket, INPUT_START_SNEAKING,
    INPUT_STOP_SNEAKING, ItemStack,
};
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

    fn sneaked(&mut self, level: &mut Control<'_, Self>, id: PlayerId, is_sneaking: bool) {
        if !is_sneaking {
            return;
        }
        if let Some(stone) = level.block("stone") {
            assert_eq!(level.set_block(ABOVE, stone), Ok(()));
        }
        let Some(mut shulker) = level.item("undyed_shulker_box", 1) else {
            return;
        };
        let diamond = [
            ("Slot", NbtTag::Byte(4)),
            ("Name", NbtTag::String("minecraft:diamond".to_owned())),
            ("Count", NbtTag::Byte(3)),
        ]
        .map(|(name, value)| (name.to_owned(), value));
        let items = NbtTag::List(vec![NbtTag::Compound(diamond.into())]);
        let name = [("Name".to_owned(), NbtTag::String("Loot".to_owned()))];
        let display = NbtTag::Compound(name.into());
        shulker.nbt = Some(Arc::new(NbtTag::Compound(
            [
                ("Items".to_owned(), items),
                ("display".to_owned(), display),
                ("mine:kit".to_owned(), NbtTag::Byte(1)),
            ]
            .into(),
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

fn held(server: &TestServer, id: PlayerId) -> Option<ItemStack> {
    server.player(id)?.inventory().held().cloned()
}

fn contents(server: &TestServer) -> Option<NbtTag> {
    let data = server.level().world().block_data(ABOVE_BESIDE)?;
    data.get("Items").cloned()
}

#[test]
fn a_shulker_box_keeps_its_items_when_it_is_placed_and_broken() {
    let (mut server, ana) = server();
    server.press(ana, INPUT_START_SNEAKING);
    server.ticks(2);
    server.press(ana, INPUT_STOP_SNEAKING);
    server.ticks(2);
    let shulker = held(&server, ana);
    let items = shulker
        .as_ref()
        .and_then(|shulker| shulker.nbt.as_ref()?.get("Items").cloned());
    assert!(items.is_some());
    server.click_block(ana, BESIDE);
    server.ticks(4);
    let placed = server.block_at(ABOVE_BESIDE);
    assert_eq!(placed, Some("minecraft:undyed_shulker_box"));
    assert_eq!((contents(&server), held(&server, ana)), (items, None));

    server.packets(ana);
    server.click_block(ana, ABOVE_BESIDE);
    let packets = server.packets(ana);
    let shown = packets.iter().find_map(|packet| match packet {
        GamePacket::InventoryContent(content) if content.window == 1 => {
            Some(content.items.iter().map(|item| item.stack.count).sum())
        }
        _ => None,
    });
    assert_eq!(shown, Some(3_u16));

    server.close_chest(ana);
    server.break_block(ana, ABOVE_BESIDE);
    for _ in 0..80 {
        server.input(ana, |_| {});
        server.tick();
    }
    server.input(ana, |input| {
        input.block_actions.push(BlockAction {
            action: BLOCK_ACTION_PREDICT_DESTROY,
            position: ABOVE_BESIDE,
            face: 1,
        });
    });
    server.ticks(40);
    assert_eq!(server.block_at(ABOVE_BESIDE), Some("minecraft:air"));
    let dropped = server.level().dropped_items().iter();
    let mut found: Vec<ItemStack> = dropped.map(|(_, item)| item.stack().clone()).collect();
    found.extend(held(&server, ana));
    assert_eq!(found, shulker.into_iter().collect::<Vec<_>>());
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

struct Shop;

impl Module for Shop {
    type Player = ();

    fn sneaked(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: bool) {
        for name in ["chest", "furnace", "enchanting_table", "stone"] {
            let Some(item) = level.item(name, 1) else {
                continue;
            };
            if let Some(mut player) = level.player(id) {
                player.give(item.named("Tools"));
            }
        }
    }
}

#[test]
fn a_placed_container_keeps_the_name_of_its_item() {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    assert_eq!(server.level_mut().install(Shop), Ok(()));
    let ana = server.join("Ana");
    server.ticks(10);
    server.press(ana, INPUT_START_SNEAKING);
    server.ticks(2);
    let title = |server: &TestServer, position| {
        let data = server.level().world().block_data(position)?;
        Some(data.get("CustomName")?.as_str()?.to_owned())
    };
    let expected = [Some("Tools"), Some("Tools"), Some("Tools"), None];
    for ((slot, side), expected) in (0..).zip([-2, 2, -1, 1]).zip(expected) {
        server.select(ana, slot);
        let ground = [side, BESIDE[1], 2];
        server.click_block(ana, ground);
        server.ticks(6);
        let above = [ground[0], ground[1] + 1, ground[2]];
        assert_ne!(server.block_at(above), Some("minecraft:air"));
        assert_eq!(title(&server, above).as_deref(), expected, "{side}");
    }
}
