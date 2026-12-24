use xo_player::{Control, Module, PlayerId};
use xo_protocol::{GameMode, GamePacket, METADATA_NAME, METADATA_TEXT_BELOW_NAME, MetadataValue};
use xo_testing::TestServer;

type Act = Box<dyn FnOnce(&mut Control<'_, Once>) + Send>;

struct Once(Option<Act>);

impl Module for Once {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        if let Some(act) = self.0.take() {
            act(level);
        }
    }
}

fn act(server: &mut TestServer, act: impl FnOnce(&mut Control<'_, Once>) + Send + 'static) {
    let once = Once(Some(Box::new(act)));
    assert_eq!(server.level_mut().install(once), Ok(()));
    server.start();
    server.ticks(2);
}

fn two_players() -> (TestServer, PlayerId, PlayerId) {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    let (ana, leo) = (server.join("Ana"), server.join("Leo"));
    server.ticks(20);
    server.packets(ana);
    server.packets(leo);
    (server, ana, leo)
}

fn shown(server: &mut TestServer, viewer: PlayerId, target: PlayerId) -> Vec<[Option<String>; 2]> {
    let packets = server.packets(viewer);
    let metadata = packets.iter().filter_map(|packet| match packet {
        GamePacket::SetActorData(data) if data.runtime_id == target => Some(&data.metadata),
        GamePacket::AddPlayer(added) if added.runtime_id == target => Some(&added.metadata),
        _ => None,
    });
    let text = |value: Option<&MetadataValue>| match value {
        Some(MetadataValue::String(text)) => Some(text.clone()),
        _ => None,
    };
    metadata
        .map(|data| [METADATA_NAME, METADATA_TEXT_BELOW_NAME].map(|key| text(data.0.get(&key))))
        .collect()
}

fn texts(name: &str, below: Option<&str>) -> Vec<[Option<String>; 2]> {
    vec![[Some(name.to_owned()), below.map(str::to_owned)]]
}

#[test]
fn a_name_tag_and_the_text_below_it_change_and_come_back() {
    let (mut server, ana, leo) = two_players();
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(ana) {
            player
                .set_name_tag("[Red] Ana")
                .set_text_below_name("3 kills");
        }
    });
    assert_eq!(
        shown(&mut server, leo, ana),
        texts("[Red] Ana", Some("3 kills"))
    );
    let mia = server.join("Mia");
    server.ticks(20);
    assert_eq!(
        shown(&mut server, mia, ana),
        texts("[Red] Ana", Some("3 kills"))
    );
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(ana) {
            player.clear_name_tag().set_text_below_name("");
        }
    });
    assert_eq!(shown(&mut server, leo, ana), texts("Ana", Some("")));
    let eva = server.join("Eva");
    server.ticks(20);
    assert_eq!(shown(&mut server, eva, ana), texts("Ana", None));
}

#[test]
fn a_player_can_be_hidden_from_one_and_not_from_the_others() {
    let (mut server, ana, leo) = two_players();
    let mia = server.join("Mia");
    server.ticks(20);
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(leo) {
            player.hide_player(ana).hide_player(leo);
        }
    });
    assert!(!server.level().sees(leo, ana));
    assert!(server.level().sees(mia, ana) && server.level().sees(ana, leo));
    server.ticks(100);
    assert!(!server.level().sees(leo, ana));
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(leo) {
            player.show_player(ana);
        }
    });
    assert!(server.level().sees(leo, ana));
}
