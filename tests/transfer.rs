use xo_player::{ChatLine, Control, Module, PlayerId};
use xo_protocol::{GameMode, GamePacket, Transfer};
use xo_testing::TestServer;

struct Portal;

impl Module for Portal {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        let port = if line.message == "closed" { 0 } else { 19_132 };
        let is_sent = level
            .player(id)
            .is_some_and(|mut player| player.transfer(line.message.clone(), port));
        if !is_sent {
            level.tell(id, "Bad address");
        }
    }
}

fn portal() -> (TestServer, PlayerId) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    assert_eq!(server.level_mut().install(Portal), Ok(()));
    let ana = server.join("Ana");
    server.packets(ana);
    (server, ana)
}

#[test]
fn a_player_is_saved_and_sent_and_then_has_to_leave() {
    let (mut server, ana) = portal();
    assert!(server.hold(ana, "dirt", 40));
    server.say(ana, "play.example.com");
    let transfer = GamePacket::Transfer(Transfer {
        address: "play.example.com".to_owned(),
        port: 19_132,
    });
    assert!(server.packets(ana).contains(&transfer));
    let unsaved = server.level_mut().take_unsaved();
    let held = unsaved.and_then(|unsaved| {
        let slot = unsaved.players.first()?.record.items.slots[0].clone();
        slot.map(|stack| stack.count)
    });
    assert_eq!(held, Some(40));
    server.ticks(99);
    assert_eq!(server.kicked(ana), None);
    server.ticks(1);
    assert!(server.kicked(ana).is_some());
    assert!(server.player(ana).is_none());
}

#[test]
fn a_bad_address_keeps_the_player() {
    let (mut server, ana) = portal();
    for address in ["closed", "two words", "ñ"] {
        server.ticks(40);
        server.say(ana, address);
        let packets = server.packets(ana);
        let is_sent = packets
            .iter()
            .any(|packet| matches!(packet, GamePacket::Transfer(_)));
        assert!(!is_sent, "{address}");
    }
    server.ticks(200);
    assert_eq!(server.kicked(ana), None);
}
