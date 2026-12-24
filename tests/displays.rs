use xo_player::{
    ChatLine, Control, Display, FIRST_DISPLAY_ID, MAX_DISPLAY_SCALE, MAX_DISPLAY_TEXT_BYTES,
    MAX_DISPLAYS, Module, PlayerId, Touch,
};
use xo_protocol::{
    GameMode, GamePacket, INPUT_START_SNEAKING, INPUT_STOP_SNEAKING, ItemStack, METADATA_NAME,
    METADATA_VARIANT, MetadataValue, PlayerList, Skin,
};
use xo_testing::{SPAWN, TestServer};

struct Board {
    text: Option<u64>,
}

impl Module for Board {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        self.text = level.show_text(SPAWN, "Welcome");
        assert_eq!(self.text, Some(FIRST_DISPLAY_ID));
        assert_eq!(level.show_text([f32::NAN, 0.0, 0.0], "lost"), None);
        let long = "x".repeat(MAX_DISPLAY_TEXT_BYTES + 1);
        assert_eq!(level.show_text(SPAWN, long), None);
        let others: Vec<u64> = (1..MAX_DISPLAYS)
            .filter_map(|_| level.show_text(SPAWN, "spare"))
            .collect();
        assert_eq!(others.len(), MAX_DISPLAYS - 1);
        assert_eq!(level.show_text(SPAWN, "one too many"), None);
        assert!(others.iter().all(|text| level.remove_text(*text)));
    }

    fn held(&mut self, level: &mut Control<'_, Self>, id: PlayerId, slot: u8) {
        let [x, y, z] = SPAWN;
        let place = [x + 600.0 * f32::from(slot), y, z];
        let player = level.player(id);
        assert!(player.is_some_and(|mut player| player.teleport(place)));
    }

    fn sneaked(&mut self, level: &mut Control<'_, Self>, id: PlayerId, is_sneaking: bool) {
        let Some(text) = self.text else {
            return;
        };
        if is_sneaking {
            assert!(level.change_text(text, "Bye"));
            assert!(level.change_text(text, "Goodbye"));
        } else {
            assert!(level.remove_text(text));
            assert!(!level.remove_text(text) && !level.change_text(text, "gone"));
            level.tell(id, "removed");
        }
    }
}

fn seen(server: &mut TestServer, id: PlayerId) -> Vec<String> {
    let name = |value: Option<&MetadataValue>| match value {
        Some(MetadataValue::String(name)) => name.clone(),
        _ => String::new(),
    };
    let packets = server.packets(id).into_iter();
    packets
        .filter_map(|packet| match packet {
            GamePacket::AddActor(actor) => {
                let name = name(actor.metadata.0.get(&METADATA_NAME));
                Some(format!("+{} {name}", actor.runtime_id - FIRST_DISPLAY_ID))
            }
            GamePacket::SetActorData(data) if data.runtime_id >= FIRST_DISPLAY_ID => {
                Some(format!("={}", name(data.metadata.0.get(&METADATA_NAME))))
            }
            GamePacket::RemoveActor(actor)
                if actor.unique_id.unsigned_abs() >= FIRST_DISPLAY_ID =>
            {
                Some("-".to_owned())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_floating_text_is_shown_changed_and_removed() {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    assert_eq!(server.level_mut().install(Board { text: None }), Ok(()));
    server.start();
    let ana = server.join("Ana");
    server.ticks(20);
    assert_eq!(seen(&mut server, ana), ["+0 Welcome"]);
    for (slot, expected) in [(1, "-"), (0, "+0 Welcome")] {
        server.select(ana, slot);
        server.ticks(40);
        assert_eq!(seen(&mut server, ana), [expected]);
    }
    server.press(ana, INPUT_START_SNEAKING);
    server.ticks(2);
    assert_eq!(seen(&mut server, ana), ["=Goodbye"]);
    server.press(ana, INPUT_STOP_SNEAKING);
    server.ticks(2);
    assert_eq!(seen(&mut server, ana), ["-"]);
}

#[derive(Default)]
struct Gallery {
    trophy: u64,
    block: u64,
    keeper: u64,
    secret: Option<u64>,
}

impl Module for Gallery {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        let [x, y, z] = SPAWN;
        let (Some(sword), Some(gold)) = (level.item("diamond_sword", 1), level.block("gold_block"))
        else {
            unreachable!("the game data has them");
        };
        let trophy = Display::item(sword.clone()).labelled("First prize");
        self.trophy = level.show_display(trophy.at(SPAWN)).unwrap_or_default();
        let block = Display::block(gold).scaled(0.5).at([x, y + 2.0, z]);
        self.block = level.show_display(block).unwrap_or_default();
        let keeper = Display::character(Skin::default())
            .labelled("Shop")
            .holding(sword.clone())
            .facing(90.0)
            .watching(6.0)
            .at([x, y, z + 4.0]);
        self.keeper = level.show_display(keeper).unwrap_or_default();
        let nothing = ItemStack { count: 0, ..sword };
        for refused in [
            Display::block(1),
            Display::item(nothing),
            Display::block(gold).scaled(0.0),
            Display::block(gold).scaled(MAX_DISPLAY_SCALE + 1.0),
            Display::block(gold).scaled(f32::NAN),
            Display::block(gold).at([0.0, f32::INFINITY, 0.0]),
            Display::character(Skin::default()).facing(f32::NAN),
            Display::text("for nobody").only_for(99),
        ] {
            assert_eq!(level.show_display(refused), None);
        }
    }

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        let [x, y, z] = SPAWN;
        match line.message.as_str() {
            "move" => {
                assert!(level.move_display(self.trophy, [x + 1.0, y, z]));
                assert!(!level.move_display(self.trophy, [f32::NAN, y, z]));
            }
            "change" => {
                let Some(stone) = level.block("stone") else {
                    unreachable!("the game data has it");
                };
                let place = [x, y + 2.0, z];
                let change = |_| Display::block(stone).at(place);
                assert!(level.change_display(self.block, change));
            }
            "secret" => {
                let secret = Display::text("only you").at(SPAWN).only_for(id);
                self.secret = level.show_display(secret);
                assert!(self.secret.is_some());
            }
            "remove" => {
                assert!(level.remove_display(self.keeper));
                assert!(!level.move_display(self.keeper, SPAWN));
            }
            _ => {}
        }
    }

    fn touched(&mut self, level: &mut Control<'_, Self>, id: PlayerId, display: u64, touch: Touch) {
        assert_eq!(display, self.keeper);
        level.tell(id, format!("{touch:?}"));
    }
}

fn gallery() -> TestServer {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    assert_eq!(server.level_mut().install(Gallery::default()), Ok(()));
    server.start();
    server
}

const TROPHY: u64 = FIRST_DISPLAY_ID;
const BLOCK: u64 = FIRST_DISPLAY_ID + 1;
const KEEPER: u64 = FIRST_DISPLAY_ID + 2;
const SECRET: u64 = FIRST_DISPLAY_ID + 3;

fn variant(packets: &[GamePacket], id: u64) -> Option<MetadataValue> {
    packets.iter().find_map(|packet| match packet {
        GamePacket::AddActor(actor) if actor.runtime_id == id => {
            actor.metadata.0.get(&METADATA_VARIANT).cloned()
        }
        _ => None,
    })
}

fn removed(packets: &[GamePacket], id: u64) -> bool {
    packets.iter().any(|packet| {
        matches!(packet, GamePacket::RemoveActor(actor) if actor.unique_id.unsigned_abs() == id)
    })
}

fn moved(packets: &[GamePacket], id: u64) -> Option<([f32; 3], [f32; 3])> {
    packets.iter().rev().find_map(|packet| match packet {
        GamePacket::MoveActorAbsolute(movement) if movement.runtime_id == id => {
            Some((movement.position, movement.rotation))
        }
        _ => None,
    })
}

#[test]
fn items_and_blocks_float_move_and_change_for_everybody() {
    let mut server = gallery();
    let gold = server.level().block("gold_block").unwrap_or_default();
    let stone = server.level().block("stone").unwrap_or_default();
    let shown = |block: u32| Some(MetadataValue::Int(block.cast_signed()));
    let ana = server.join("Ana");
    server.ticks(20);
    let packets = server.packets(ana);
    let trophy = packets.iter().find_map(|packet| match packet {
        GamePacket::AddItemActor(actor) => Some(actor),
        _ => None,
    });
    assert!(trophy.is_some_and(|actor| {
        let label = Some(&MetadataValue::String("First prize".to_owned()));
        actor.runtime_id == TROPHY
            && actor.position == SPAWN
            && actor.velocity == [0.0; 3]
            && actor.metadata.0.get(&METADATA_NAME) == label
    }));
    assert_eq!(variant(&packets, BLOCK), shown(gold));
    server.say(ana, "move");
    server.ticks(2);
    let place = moved(&server.packets(ana), TROPHY).map(|(place, _)| place[0]);
    assert_eq!(place, Some(SPAWN[0] + 1.0));
    server.say(ana, "change");
    server.ticks(2);
    let packets = server.packets(ana);
    assert!(removed(&packets, BLOCK));
    assert_eq!(variant(&packets, BLOCK), shown(stone));
    let luis = server.join("Luis");
    server.ticks(20);
    let packets = server.packets(luis);
    assert_eq!(variant(&packets, BLOCK), shown(stone));
    let place = packets.iter().find_map(|packet| match packet {
        GamePacket::AddItemActor(actor) => Some(actor.position[0]),
        _ => None,
    });
    assert_eq!(place, Some(SPAWN[0] + 1.0));
}

#[test]
fn a_display_for_one_player_is_seen_by_nobody_else_and_leaves_with_them() {
    let mut server = gallery();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.ticks(20);
    server.say(ana, "secret");
    server.ticks(2);
    assert!(variant(&server.packets(ana), SECRET).is_some());
    assert!(variant(&server.packets(luis), SECRET).is_none());
    server.leave(ana);
    let bea = server.join("Bea");
    server.ticks(20);
    let packets = server.packets(bea);
    assert!(variant(&packets, BLOCK).is_some());
    assert!(variant(&packets, SECRET).is_none());
}

#[test]
fn a_character_is_drawn_without_joining_the_player_list() {
    let mut server = gallery();
    let ana = server.join("Ana");
    server.ticks(20);
    let packets = server.packets(ana);
    let place = packets.iter().position(
        |packet| matches!(packet, GamePacket::AddPlayer(player) if player.runtime_id == KEEPER),
    );
    let Some(place) = place else {
        unreachable!("the character was not shown");
    };
    let GamePacket::AddPlayer(keeper) = &packets[place] else {
        unreachable!("it was found above");
    };
    assert_eq!(keeper.name, "Shop");
    assert_ne!(keeper.held.stack.network_id, 0);
    let uuid = keeper.uuid;
    assert!(matches!(
        &packets[place - 1],
        GamePacket::PlayerList(PlayerList::Add(entries)) if entries[0].uuid == uuid
    ));
    assert!(matches!(
        &packets[place + 1],
        GamePacket::PlayerList(PlayerList::Remove(gone)) if *gone == [uuid]
    ));
    assert!(server.player(KEEPER).is_none());
    server.say(ana, "remove");
    server.ticks(2);
    assert!(removed(&server.packets(ana), KEEPER));
}

#[test]
fn a_character_tells_who_clicks_or_hits_it_from_nearby() {
    let mut server = gallery();
    let ana = server.join("Ana");
    server.ticks(20);
    server.messages(ana);
    server.click_player(ana, KEEPER);
    server.ticks(10);
    assert_eq!(server.messages(ana), ["Click"]);
    server.attack(ana, KEEPER);
    server.ticks(10);
    assert_eq!(server.messages(ana), ["Hit"]);
    let [x, y, z] = SPAWN;
    server.walk_to(ana, [x, y, z - 4.0]);
    server.ticks(10);
    server.click_player(ana, KEEPER);
    server.attack(ana, KEEPER);
    server.click_player(ana, SECRET);
    server.ticks(10);
    assert_eq!(server.messages(ana), [""; 0]);
}

#[test]
fn a_character_looks_at_the_nearest_player() {
    let mut server = gallery();
    let ana = server.join("Ana");
    server.ticks(20);
    let [x, y, z] = SPAWN;
    for (place, yaw) in [
        ([x + 4.0, y, z + 4.0], -90.0),
        ([x - 4.0, y, z + 4.0], 90.0),
    ] {
        server.packets(ana);
        server.walk_to(ana, place);
        server.ticks(4);
        let Some((_, [pitch, body, head])) = moved(&server.packets(ana), KEEPER) else {
            unreachable!("the character did not turn");
        };
        assert!((body - yaw).abs() < 1.5 && body == head, "{body}");
        assert!(pitch.abs() < 1.5, "{pitch}");
    }
    server.walk_to(ana, [x - 40.0, y, z]);
    server.ticks(4);
    server.packets(ana);
    server.walk_to(ana, [x - 40.0, y, z + 9.0]);
    server.ticks(4);
    assert_eq!(moved(&server.packets(ana), KEEPER), None);
}
