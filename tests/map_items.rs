use xo_nbt::NbtTag;
use xo_player::{Control, Module, PlayerId, Zone};
use xo_protocol::{GameMode, GamePacket, INPUT_START_SNEAKING};
use xo_testing::{GROUND, TestServer};

const CHEST: [i32; 3] = [2, GROUND + 1, 2];
const SIGN: [i32; 3] = [4, GROUND + 1, 2];
const LAST_SLOT: usize = 26;

struct Map;

impl Module for Map {
    type Player = ();

    fn joined(&mut self, level: &mut Control<'_, Self>, _: PlayerId) {
        for (position, name) in [(CHEST, "chest"), (SIGN, "standing_sign")] {
            let block = level.block(name).unwrap_or_default();
            assert_eq!(level.set_block(position, block), Ok(()));
        }
        let helmet = level.item("leather_helmet", 1);
        let helmet = helmet.map(|helmet| helmet.dyed([200, 30, 30]));
        assert!(level.set_chest_item(CHEST, 0, helmet));
        assert!(level.write_sign(SIGN, "Red team\n0 / 4"));
        assert_eq!(level.sign_text(SIGN).as_deref(), Some("Red team\n0 / 4"));
        assert_eq!(level.sign_text(CHEST), None);
        assert!(!level.write_sign(CHEST, "nothing"));
        assert!(!level.set_chest_item(SIGN, 0, None));
        assert_eq!(level.chest_items(SIGN), None);
        for position in [[3, GROUND + 1, 3], [12, GROUND + 1, 12]] {
            let stone = level.item("stone", 2);
            assert!(stone.is_some_and(|stone| level.drop_item(position, stone)));
        }
        level.clear_dropped_items(Zone::between([0, 0, 0], [6, 100, 6]));
        let left: Vec<u64> = level.dropped_items().iter().map(|(id, _)| id).collect();
        assert_eq!(left.len(), 1);
        for id in left {
            assert!(level.remove_dropped_item(id));
            assert!(!level.remove_dropped_item(id));
        }
    }

    fn sneaked(&mut self, level: &mut Control<'_, Self>, _: PlayerId, _: bool) {
        let stone = level.item("stone", 200);
        assert!(level.set_chest_item(CHEST, 0, None));
        assert!(level.set_chest_item(CHEST, LAST_SLOT, stone));
        assert!(!level.set_chest_item(CHEST, LAST_SLOT + 1, None));
    }
}

fn server() -> Option<(TestServer, PlayerId)> {
    let mut server = TestServer::new(GameMode::Survival).ok()?;
    server.level_mut().install(Map).ok()?;
    server.start();
    let ana = server.join("Ana");
    server.ticks(20);
    Some((server, ana))
}

#[test]
fn a_module_fills_a_chest_that_players_open() {
    let Some((mut server, ana)) = server() else {
        unreachable!("the server starts");
    };
    server.packets(ana);
    server.click_block(ana, CHEST);
    let packets = server.packets(ana);
    let shown = packets.iter().find_map(|packet| match packet {
        GamePacket::InventoryContent(content) if content.window == 1 => content.items.first(),
        _ => None,
    });
    let Some(helmet) = shown.map(|shown| shown.stack.clone()) else {
        unreachable!("the chest shows its items");
    };
    assert_eq!(
        server.level().item_name(&helmet),
        Some("minecraft:leather_helmet")
    );
    let dye = helmet.nbt.as_ref().and_then(|nbt| nbt.get("customColor"));
    assert_eq!(dye, Some(&NbtTag::Int(0xffc8_1e1e_u32.cast_signed())));

    server.press(ana, INPUT_START_SNEAKING);
    server.ticks(2);
    let packets = server.packets(ana);
    let updates: Vec<(u32, u16)> = packets
        .iter()
        .filter_map(|packet| match packet {
            GamePacket::InventorySlot(update) if update.window == 1 => {
                Some((update.slot, update.item.stack.count))
            }
            _ => None,
        })
        .collect();
    assert_eq!(updates, [(0, 0), (26, 64)]);
    let items = server.level().chest_items(CHEST).unwrap_or_default();
    let counts: Vec<u16> = items.iter().flatten().map(|stack| stack.count).collect();
    assert_eq!((items.len(), counts), (27, vec![64]));
}

struct Doubled;

impl Module for Doubled {
    type Player = ();

    fn sneaked(&mut self, level: &mut Control<'_, Self>, _: PlayerId, _: bool) {
        let apple = level.item("apple", 3);
        assert!(level.set_chest_item(CHEST, 2 * LAST_SLOT + 1, apple));
        assert!(!level.set_chest_item(CHEST, 2 * LAST_SLOT + 2, None));
    }
}

#[test]
fn a_double_chest_is_filled_as_one() {
    let Ok(mut server) = TestServer::new(GameMode::Creative) else {
        unreachable!("the server starts");
    };
    assert!(server.level_mut().install(Doubled).is_ok());
    server.start();
    let ana = server.join("Ana");
    server.ticks(20);
    let [x, y, z] = CHEST;
    for x in [x, x + 1] {
        assert!(server.hold(ana, "chest", 1));
        server.click_block(ana, [x, y - 1, z]);
        server.ticks(5);
    }
    server.press(ana, INPUT_START_SNEAKING);
    server.ticks(2);
    for place in [CHEST, [x + 1, y, z]] {
        let items = server.level().chest_items(place).unwrap_or_default();
        let last = items.last().and_then(Option::as_ref);
        assert_eq!((items.len(), last.map(|stack| stack.count)), (54, Some(3)));
    }
}
