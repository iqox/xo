use std::sync::{Arc, Mutex};

use xo_nbt::NbtTag;
use xo_player::{ChatLine, ChestMenu, Control, Module, PlayerId, Rows};
use xo_protocol::{
    CONTAINER_LEVEL_ENTITY, ContainerClose, GameMode, GamePacket, NetworkStackLatency, SlotRef,
    StackAction, StackRequest,
};
use xo_testing::TestServer;

type Log = Arc<Mutex<Vec<String>>>;

struct Shop {
    log: Log,
    sold: u16,
}

impl Shop {
    fn note(&self, text: impl Into<String>) {
        if let Ok(mut log) = self.log.lock() {
            log.push(text.into());
        }
    }

    fn open(&mut self, level: &mut Control<'_, Self>, id: PlayerId, title: &str, rows: Rows) {
        let menu = ChestMenu::new(title, rows)
            .decoration(0, level.item("dirt", 1))
            .item(
                13,
                level.item("diamond_sword", self.sold + 1),
                |shop: &mut Self, level, id| {
                    shop.sold += 1;
                    shop.note(format!("sold {}", shop.sold));
                    shop.open(level, id, "Shop", Rows::Three);
                },
            )
            .item(14, None, |shop, level, id| {
                shop.note("leave");
                level.close_chest(id);
            })
            .item(15, None, |shop, _, _| shop.note("again"))
            .item(500, level.item("dirt", 1), |shop, _, _| shop.note("never"))
            .on_close(|shop, _, _| shop.note("closed"));
        assert!(level.show_chest(id, menu));
    }
}

impl Module for Shop {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        let rows = if line.message == "Big" {
            Rows::Six
        } else {
            Rows::Three
        };
        self.open(level, id, &line.message, rows);
    }
}

fn shop() -> (TestServer, PlayerId, Log) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    let log = Log::default();
    let shop = Shop {
        log: Arc::clone(&log),
        sold: 0,
    };
    assert_eq!(server.level_mut().install(shop), Ok(()));
    let ana = server.join("Ana");
    server.packets(ana);
    (server, ana, log)
}

fn take(log: &Log) -> Vec<String> {
    log.lock()
        .map(|mut log| std::mem::take(&mut *log))
        .unwrap_or_default()
}

fn is_ready(server: &mut TestServer, id: PlayerId) {
    let latency = NetworkStackLatency {
        timestamp: 0,
        needs_response: false,
    };
    server.send(id, GamePacket::NetworkStackLatency(latency));
}

fn close(server: &mut TestServer, id: PlayerId, window: u8) {
    let close = ContainerClose {
        window,
        container_type: 0,
        server_side: false,
    };
    server.send(id, GamePacket::ContainerClose(close));
}

fn opened(packets: &[GamePacket]) -> usize {
    let opens = packets
        .iter()
        .filter(|packet| matches!(packet, GamePacket::ContainerOpen(_)));
    opens.count()
}

fn hidden_chests(packets: &[GamePacket]) -> Vec<&NbtTag> {
    let chests = packets.iter().filter_map(|packet| match packet {
        GamePacket::BlockActorData(chest) => Some(&chest.data),
        _ => None,
    });
    chests.collect()
}

#[test]
fn a_menu_opens_when_the_client_is_ready() {
    let (mut server, ana, log) = shop();
    server.say(ana, "Shop");
    let packets = server.packets(ana);
    assert_eq!(opened(&packets), 0);
    let chests = hidden_chests(&packets);
    assert_eq!(chests.len(), 1);
    let name = chests[0].get("CustomName").and_then(NbtTag::as_str);
    assert_eq!(name, Some("Shop"));
    is_ready(&mut server, ana);
    let packets = server.packets(ana);
    assert_eq!(opened(&packets), 1);
    assert!(packets.iter().any(
        |packet| matches!(packet, GamePacket::InventoryContent(content) if content.items.len() == 27)
    ));
    is_ready(&mut server, ana);
    assert_eq!(opened(&server.packets(ana)), 0);
    assert_eq!(take(&log), Vec::<String>::new());
}

#[test]
fn a_menu_opens_even_if_the_client_never_says_it_is_ready() {
    let (mut server, ana, _) = shop();
    server.say(ana, "Big");
    let packets = server.packets(ana);
    let leads: Vec<Option<i8>> = hidden_chests(&packets)
        .iter()
        .map(|chest| chest.get("pairlead").and_then(NbtTag::as_i8))
        .collect();
    assert_eq!(leads, [Some(1), Some(0)]);
    server.ticks(9);
    assert_eq!(opened(&server.packets(ana)), 0);
    server.ticks(1);
    assert_eq!(opened(&server.packets(ana)), 1);
}

#[test]
fn a_click_runs_code_and_moves_nothing() {
    let (mut server, ana, log) = shop();
    assert!(server.hold(ana, "dirt", 40));
    server.say(ana, "Shop");
    server.click_chest(ana, 13);
    assert_eq!(take(&log), Vec::<String>::new());
    server.ticks(10);
    server.packets(ana);
    server.click_chest(ana, 13);
    assert_eq!(take(&log), ["sold 1"]);
    let packets = server.packets(ana);
    assert_eq!(opened(&packets), 0);
    assert_eq!(server.chest_item(ana, 13).map(|item| item.count), Some(2));
    server.click_chest(ana, 13);
    server.click_chest(ana, 0);
    server.click_chest(ana, 15);
    server.click_chest(ana, 15);
    server.click_chest(ana, 200);
    assert_eq!(take(&log), ["sold 2", "again", "again"]);
    let session = server.player(ana);
    let held = session.and_then(|session| session.inventory().held());
    assert_eq!(held.map(|held| held.count), Some(40));
    assert_eq!(server.level().dropped_items().iter().count(), 0);
}

#[test]
fn items_of_the_player_cannot_enter_the_menu() {
    let (mut server, ana, log) = shop();
    assert!(server.hold(ana, "dirt", 40));
    server.say(ana, "Shop");
    server.ticks(10);
    let slot = |container, slot| SlotRef {
        container,
        dynamic_id: None,
        slot,
        stack_id: 1,
    };
    let request = StackRequest {
        id: -1,
        actions: vec![StackAction::Place {
            count: 1,
            source: slot(28, 0),
            destination: slot(CONTAINER_LEVEL_ENTITY, 15),
        }],
    };
    server.send(ana, GamePacket::ItemStackRequest(vec![request]));
    assert_eq!(take(&log), ["again"]);
    assert_eq!(server.chest_item(ana, 15), None);
    let session = server.player(ana);
    let held = session.and_then(|session| session.inventory().held());
    assert_eq!(held.map(|held| held.count), Some(40));
}

#[test]
fn closing_brings_the_real_blocks_back() {
    let (mut server, ana, log) = shop();
    server.say(ana, "Shop");
    server.ticks(10);
    server.packets(ana);
    server.close_chest(ana);
    server.ticks(2);
    assert_eq!(take(&log), ["closed"]);
    let packets = server.packets(ana);
    assert!(
        packets
            .iter()
            .any(|packet| matches!(packet, GamePacket::UpdateBlock(_)))
    );
    server.click_chest(ana, 13);
    assert_eq!(take(&log), Vec::<String>::new());
    server.say(ana, "Shop");
    server.ticks(10);
    server.click_chest(ana, 14);
    server.ticks(2);
    assert_eq!(take(&log), ["leave", "closed"]);
    assert_eq!(server.chest_item(ana, 0), None);
}

#[test]
fn a_client_that_cannot_open_it_yet_is_asked_again() {
    let (mut server, ana, log) = shop();
    server.say(ana, "Shop");
    is_ready(&mut server, ana);
    assert_eq!(opened(&server.packets(ana)), 1);
    close(&mut server, ana, 0xff);
    server.ticks(10);
    assert_eq!(opened(&server.packets(ana)), 1);
    for _ in 0..19 {
        close(&mut server, ana, 0xff);
        server.ticks(10);
    }
    assert_eq!(take(&log), ["closed"]);
    assert_eq!(server.chest_item(ana, 0), None);
}

#[test]
fn another_menu_takes_the_place_of_the_open_one() {
    let (mut server, ana, log) = shop();
    server.say(ana, "Shop");
    server.ticks(10);
    server.packets(ana);
    server.say(ana, "Big");
    server.ticks(10);
    assert_eq!(opened(&server.packets(ana)), 1);
    assert_eq!(take(&log), Vec::<String>::new());
    server.close_chest(ana);
    server.ticks(2);
    assert_eq!(take(&log), ["closed"]);
    server.leave(ana);
}
