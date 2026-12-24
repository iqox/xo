use xo_player::{Control, Decision, Module, PlayerId, PlayerView, picked_item};
use xo_protocol::{GameMode, GamePacket, StackRequest};
use xo_testing::{TestServer, catalog};

const PLANKS: [i32; 3] = [2, 65, 0];
const LAMP: [i32; 3] = [0, 65, 2];
const FAR: [i32; 3] = [14, 65, 0];
const HOTBAR: u8 = 9;

struct Blocks {
    is_locked: bool,
}

impl Module for Blocks {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        for (position, name) in [
            (PLANKS, "oak_planks"),
            (LAMP, "lit_redstone_lamp"),
            (FAR, "gold_block"),
        ] {
            let block = level.block(name);
            assert!(block.is_some_and(|block| level.set_block(position, block).is_ok()));
        }
    }

    fn may_move_items(&mut self, _: &mut PlayerView<'_, ()>, _: &StackRequest) -> Decision {
        Decision::allow_if(!self.is_locked, "")
    }
}

fn server(mode: GameMode, is_locked: bool) -> (TestServer, PlayerId) {
    let mut server = match TestServer::new(mode) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    let ana = server.join("Ana");
    server.ticks(3);
    assert_eq!(server.level_mut().install(Blocks { is_locked }), Ok(()));
    server.start();
    server.ticks(3);
    (server, ana)
}

fn pick(server: &mut TestServer, id: PlayerId, position: [i32; 3]) {
    server.send(id, GamePacket::BlockPickRequest(position));
}

fn name_of(network_id: i32) -> Option<&'static str> {
    let items = &catalog().ok()?.items;
    let entry = items
        .iter()
        .find(|entry| i32::from(entry.runtime_id) == network_id)?;
    entry.name.strip_prefix("minecraft:")
}

fn held(server: &TestServer, id: PlayerId) -> Option<(u8, &'static str, u16)> {
    let inventory = server.player(id)?.inventory();
    let stack = inventory.held()?;
    Some((
        inventory.held_slot(),
        name_of(stack.network_id)?,
        stack.count,
    ))
}

fn carried(server: &TestServer, id: PlayerId) -> usize {
    let inventory = server.player(id).map(|player| player.inventory());
    inventory.map_or(0, |inventory| {
        (0..36)
            .filter(|slot| inventory.slot(*slot).is_some())
            .count()
    })
}

#[test]
fn picking_in_creative_gives_the_block_once() {
    let (mut server, ana) = server(GameMode::Creative, false);
    server.packets(ana);
    pick(&mut server, ana, PLANKS);
    assert_eq!(held(&server, ana), Some((0, "oak_planks", 1)));
    let sent = format!("{:?}", server.packets(ana));
    assert!(sent.contains("InventorySlot") && sent.contains("HeldItemUpdate"));

    pick(&mut server, ana, LAMP);
    assert_eq!(held(&server, ana), Some((1, "redstone_lamp", 1)));
    pick(&mut server, ana, PLANKS);
    assert_eq!(held(&server, ana), Some((0, "oak_planks", 1)));
    assert_eq!(carried(&server, ana), 2);
}

#[test]
fn a_full_hotbar_keeps_its_items() {
    let (mut server, ana) = server(GameMode::Creative, false);
    for slot in 0..HOTBAR {
        server.select(ana, slot);
        assert!(server.hold(ana, "dirt", 64));
    }
    let before = carried(&server, ana);
    server.select(ana, 4);
    pick(&mut server, ana, PLANKS);
    assert_eq!(held(&server, ana), Some((4, "oak_planks", 1)));
    assert_eq!(carried(&server, ana), before + 1);
}

#[test]
fn survival_only_reaches_for_what_the_player_has() {
    let (mut server, ana) = server(GameMode::Survival, false);
    pick(&mut server, ana, PLANKS);
    assert_eq!(carried(&server, ana), 0);
    assert!(server.hold(ana, "oak_planks", 5));
    server.select(ana, 7);
    assert_eq!(held(&server, ana), None);
    pick(&mut server, ana, PLANKS);
    assert_eq!(held(&server, ana), Some((0, "oak_planks", 5)));
    assert_eq!(carried(&server, ana), 1);
}

#[test]
fn picking_respects_distance_and_modules() {
    let (mut server, ana) = server(GameMode::Creative, false);
    for position in [FAR, [0, 70, 0], [i32::MAX, i32::MIN, i32::MAX]] {
        pick(&mut server, ana, position);
    }
    assert_eq!(server.block_at(FAR), Some("minecraft:gold_block"));
    assert_eq!(carried(&server, ana), 0);

    let (mut server, ana) = self::server(GameMode::Creative, true);
    pick(&mut server, ana, PLANKS);
    assert_eq!(carried(&server, ana), 0);

    let (mut server, ana) = self::server(GameMode::Spectator, false);
    pick(&mut server, ana, PLANKS);
    assert_eq!(carried(&server, ana), 0);
}

#[test]
fn blocks_without_their_own_item_give_the_one_that_places_them() {
    let Ok(catalog) = catalog() else {
        unreachable!("the vanilla catalog is valid")
    };
    let picked = |block: &str| {
        let is_it = |hash: &u32| {
            let state = catalog.blocks.state(*hash);
            state.is_some_and(|state| state.name == format!("minecraft:{block}"))
        };
        let block = catalog.blocks.hashes().find(is_it)?;
        let item = picked_item(&catalog.blocks, &catalog.mining, &catalog.creative, block)?;
        name_of(item.network_id)
    };
    for (block, item) in [
        ("bedrock", "bedrock"),
        ("glass", "glass"),
        ("oak_leaves", "oak_leaves"),
        ("wheat", "wheat_seeds"),
        ("carrots", "carrot"),
        ("oak_double_slab", "oak_slab"),
        ("wall_sign", "oak_sign"),
        ("lit_furnace", "furnace"),
        ("redstone_wire", "redstone"),
        ("unpowered_repeater", "repeater"),
    ] {
        assert_eq!(picked(block), Some(item), "{block}");
    }
    assert_eq!(picked("air"), None);
    assert_eq!(picked("water"), None);
}

#[test]
fn a_pick_request_is_read_whole() {
    let packet = [34, 4, 119, 1, 1, 8];
    let position = GamePacket::BlockPickRequest([2, -60, -1]);
    assert_eq!(GamePacket::decode(&packet), Ok(position));
    for length in 1..packet.len() {
        assert!(GamePacket::decode(&packet[..length]).is_err());
    }
    assert!(GamePacket::decode(&[34, 4, 119, 1, 1, 8, 0]).is_err());
}
