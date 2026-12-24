use xo_player::{Control, Module, PlayerId};
use xo_protocol::{
    GameMode, GamePacket, METADATA_NAME, METADATA_TEXT_BELOW_NAME, MOVE_MODE_RESET,
    MOVE_MODE_TELEPORT, MetadataValue, MovePlayer, PlayerList,
};
use xo_testing::{SPAWN, TestServer};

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

fn moves(server: &mut TestServer, id: PlayerId) -> Vec<MovePlayer> {
    let packets = server.packets(id);
    let moves = packets.into_iter().filter_map(|packet| match packet {
        GamePacket::MovePlayer(moved) => Some(moved),
        _ => None,
    });
    moves.collect()
}

#[test]
fn a_frozen_player_stays_until_it_is_let_go() {
    let (mut server, ana, _) = two_players();
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(ana) {
            player.freeze();
        }
    });
    let [x, y, z] = SPAWN;
    for step in 1..=20_u16 {
        server.walk_to(ana, [x + 0.3 * f32::from(step), y, z]);
        server.tick();
        let at = server.player(ana).map(|player| player.position()[0]);
        assert!(at.is_some_and(|at| at - x <= 1.01), "{at:?}");
    }
    let sent_back = moves(&mut server, ana);
    assert!(!sent_back.is_empty());
    assert!(sent_back.iter().all(|sent| sent.mode == MOVE_MODE_RESET));

    let place = [x + 40.0, y, z];
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(ana) {
            assert!(player.teleport(place));
        }
    });
    server.walk_to(ana, place);
    server.walk_to(ana, [x + 40.5, y, z]);
    server.walk_to(ana, [x + 43.0, y, z]);
    assert_eq!(
        server.player(ana).map(|player| player.position()),
        Some(place)
    );
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(ana) {
            player.unfreeze();
        }
    });
    server.walk_to(ana, place);
    server.walk_to(ana, [x + 43.0, y, z]);
    let at = server.player(ana).map(|player| player.position()[0]);
    assert_eq!(at, Some(x + 43.0));
}

#[test]
fn a_player_can_be_turned_when_it_is_teleported() {
    let (mut server, ana, _) = two_players();
    let [x, y, z] = SPAWN;
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(ana) {
            assert!(!player.teleport_facing([x, y, z], [f32::NAN, 0.0]));
            assert!(player.teleport_facing([x + 5.0, y, z], [10.0, 90.0]));
        }
    });
    let moves = moves(&mut server, ana);
    assert_eq!(moves.len(), 1);
    assert!(moves.iter().all(|moved| {
        moved.mode == MOVE_MODE_TELEPORT
            && [moved.pitch, moved.yaw, moved.head_yaw] == [10.0, 90.0, 90.0]
    }));
    let rotation = server.player(ana).map(|player| player.rotation());
    assert_eq!(rotation, Some([10.0, 90.0, 90.0]));
}

#[test]
fn the_name_in_the_player_list_changes_for_everyone() {
    let (mut server, ana, leo) = two_players();
    let listed = |packets: Vec<GamePacket>| {
        let lists = packets.into_iter().filter_map(|packet| match packet {
            GamePacket::PlayerList(PlayerList::Add(entries)) => Some(entries),
            _ => None,
        });
        let names = lists.flatten().map(|entry| entry.name);
        names.collect::<Vec<String>>()
    };
    for viewer in [ana, leo] {
        server.packets(viewer);
    }
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(ana) {
            player.set_list_name("[Red] Ana").set_list_name("[Red] Ana");
        }
    });
    for viewer in [ana, leo] {
        assert_eq!(listed(server.packets(viewer)), ["[Red] Ana"]);
    }
    let mia = server.join("Mia");
    let names = listed(server.packets(mia));
    assert!(names.contains(&"[Red] Ana".to_owned()) && !names.contains(&"Ana".to_owned()));
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(ana) {
            player.clear_list_name();
        }
    });
    assert_eq!(listed(server.packets(leo)).last(), Some(&"Ana".to_owned()));
}
