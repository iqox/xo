use xo_player::{
    Control, FIRST_FLOATING_TEXT_ID, MAX_FLOATING_TEXT_BYTES, MAX_FLOATING_TEXTS, Module, PlayerId,
};
use xo_protocol::{
    GameMode, GamePacket, INPUT_START_SNEAKING, INPUT_STOP_SNEAKING, METADATA_NAME, MetadataValue,
};
use xo_testing::{SPAWN, TestServer};

struct Board {
    text: Option<u64>,
}

impl Module for Board {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        self.text = level.show_text(SPAWN, "Welcome");
        assert_eq!(self.text, Some(FIRST_FLOATING_TEXT_ID));
        assert_eq!(level.show_text([f32::NAN, 0.0, 0.0], "lost"), None);
        let long = "x".repeat(MAX_FLOATING_TEXT_BYTES + 1);
        assert_eq!(level.show_text(SPAWN, long), None);
        let others: Vec<u64> = (1..MAX_FLOATING_TEXTS)
            .filter_map(|_| level.show_text(SPAWN, "spare"))
            .collect();
        assert_eq!(others.len(), MAX_FLOATING_TEXTS - 1);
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
                Some(format!(
                    "+{} {name}",
                    actor.runtime_id - FIRST_FLOATING_TEXT_ID
                ))
            }
            GamePacket::SetActorData(data) if data.runtime_id >= FIRST_FLOATING_TEXT_ID => {
                Some(format!("={}", name(data.metadata.0.get(&METADATA_NAME))))
            }
            GamePacket::RemoveActor(actor)
                if actor.unique_id.unsigned_abs() >= FIRST_FLOATING_TEXT_ID =>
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
