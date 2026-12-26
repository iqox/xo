use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use xo_config::{AccessList, WorldName};
use xo_player::{
    AccountKey, BossBar, Control, Decision, Effect, Level, Module, PlayerId, PlayerProfile,
    PlayerRecord, Puppet, Sidebar, WINDOW_INTERFACE, clean_message,
};
use xo_protocol::{
    Disconnect, GameMode, GamePacket, HudElement, INPUT_START_SNEAKING, INPUT_STOP_SNEAKING,
    ItemStack, PackResponse, PlayerList, RESPAWN_READY, RequestChunkRadius,
    ResourcePackClientResponse, SetHud, SetLocalPlayerAsInitialised, Skin, StackAction,
};
use xo_testing::{GROUND, SPAWN, TestServer};

type Log = Arc<Mutex<Vec<String>>>;

#[derive(Default)]
struct Guide {
    place: &'static str,
    log: Log,
    refuses: bool,
    decorates: bool,
}

impl Guide {
    fn note(&self, what: &str, id: PlayerId) {
        if let Ok(mut log) = self.log.lock() {
            log.push(format!("{} {what} {id}", self.place));
        }
    }
}

impl Module for Guide {
    type Player = ();

    fn may_join(&mut self, _profile: &PlayerProfile) -> Decision {
        Decision::allow_if(!self.refuses, "The arena is full")
    }

    fn joined(&mut self, control: &mut Control<'_, Self>, id: PlayerId) {
        self.note("joined", id);
        if self.place == "hall"
            && let Some(mut player) = control.player(id)
        {
            assert!(player.send_to("arena"));
        }
        if self.decorates {
            control.show_health_below_names("HP");
            control.show_scores_in_list("Points");
            if let Some(mut player) = control.player(id) {
                player
                    .show_sidebar(&Sidebar::new("Lobby").line("Hello"))
                    .show_boss_bar(&BossBar::new("Welcome"))
                    .hide_hud(&[HudElement::Food])
                    .add_effect(Effect::Speed, 2, 20_000);
            }
        }
    }

    fn left(&mut self, _: &mut Control<'_, Self>, id: PlayerId, _: &PlayerProfile) {
        self.note("left", id);
    }

    fn said(&mut self, control: &mut Control<'_, Self>, id: PlayerId, line: &xo_player::ChatLine) {
        if let Some(world) = line.message.strip_prefix("go ")
            && let Some(mut player) = control.player(id)
        {
            let sent = player.send_to(world);
            self.note(if sent { "sent" } else { "kept" }, id);
        }
        if line.message == "play"
            && let Some(mut player) = control.player(id)
        {
            player.keep_state();
            player.clear_items();
        }
        if line.message == "die"
            && let Some(mut player) = control.player(id)
        {
            player.kill();
        }
        if line.message == "puppet" {
            let _ = control.add_puppet(Puppet::new("Dummy", Arc::new(Skin::default())));
        }
    }
}

fn guide(place: &'static str, log: &Log) -> Guide {
    Guide {
        place,
        log: Arc::clone(log),
        ..Guide::default()
    }
}

fn server() -> (TestServer, Log) {
    let log = Log::default();
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    assert!(server.level_mut().install(guide("main", &log)).is_ok());
    for (name, mode) in [("arena", GameMode::Adventure), ("mine", GameMode::Survival)] {
        let guide = guide(name, &log);
        let added = server.add_world_with(name, mode, |level| level.install(guide));
        assert!(added.is_ok());
    }
    (server, log)
}

fn taken(log: &Log) -> Vec<String> {
    log.lock()
        .map(|mut log| std::mem::take(&mut *log))
        .unwrap_or_default()
}

fn go(server: &mut TestServer, id: PlayerId, world: &str) {
    server.say(id, &format!("go {world}"));
    server.ticks(40);
}

fn account(id: PlayerId) -> AccountKey {
    AccountKey::Xuid(id.to_string())
}

fn profile(number: u64, name: &str) -> PlayerProfile {
    let mut uuid = [0; 16];
    uuid[..8].copy_from_slice(&number.to_be_bytes());
    PlayerProfile {
        name: name.to_owned(),
        uuid,
        xuid: number.to_string(),
        play_fab_id: String::new(),
        skin: Arc::new(Skin::default()),
    }
}

fn count(server: &TestServer, id: PlayerId) -> u16 {
    let items = server.player(id).map(|session| session.inventory().items());
    let slots = items
        .map(|items| items.slots)
        .into_iter()
        .flatten()
        .flatten();
    slots.map(|stack: ItemStack| stack.count).sum()
}

fn operators(server: &mut TestServer, id: PlayerId) {
    server.level_mut().set_access(AccessList {
        operators: [(id.to_string(), String::new())].into(),
        ..AccessList::default()
    });
}

fn position(server: &TestServer, id: PlayerId) -> [f32; 3] {
    server
        .player(id)
        .map(|session| session.position())
        .unwrap_or_default()
}

#[test]
fn a_player_goes_to_another_world_with_its_items_and_back() {
    let (mut server, log) = server();
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 40));
    server.ticks(20);
    server.walk_to(ana, [3.5, SPAWN[1], 0.5]);
    taken(&log);
    server.packets(ana);

    go(&mut server, ana, "arena");
    assert_eq!(server.whereabouts(ana), Some("arena"));
    assert_eq!(
        taken(&log),
        ["main sent 1", "main left 1", "arena joined 1"]
    );
    assert!(server.level().player(ana).is_none());
    assert_eq!((count(&server, ana), position(&server, ana)), (40, SPAWN));
    let mode = server.player(ana).map(|session| session.game_mode());
    assert_eq!(mode, Some(GameMode::Adventure));
    let packets = server.packets(ana);
    assert!(packets.contains(&GamePacket::SetPlayerGameType(GameMode::Adventure)));

    go(&mut server, ana, "mine");
    assert_eq!(server.whereabouts(ana), Some("mine"));
    assert_eq!(
        taken(&log),
        ["arena sent 1", "arena left 1", "mine joined 1"]
    );
    go(&mut server, ana, "main");
    assert_eq!(server.whereabouts(ana), Some("main"));
    assert_eq!(count(&server, ana), 40);
    let mode = server.player(ana).map(|session| session.game_mode());
    assert_eq!(mode, Some(GameMode::Survival));
    assert_eq!(server.level().len(), 1);
}

#[test]
fn an_item_on_the_cursor_leaves_the_screen_when_the_player_travels() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 40));
    server.open_inventory(ana);
    let take = StackAction::Take {
        count: 40,
        source: server.inventory_slot(ana, 0),
        destination: server.cursor_slot(ana),
    };
    assert!(server.move_items(ana, vec![take]));
    server.packets(ana);
    go(&mut server, ana, "arena");
    server.ticks(2);
    assert_eq!(count(&server, ana), 40);
    let packets = server.packets(ana);
    let shown = packets.iter().rev().find_map(|packet| match packet {
        GamePacket::InventoryContent(content) if content.window == WINDOW_INTERFACE => {
            content.items.first()
        }
        _ => None,
    });
    assert_eq!(shown.map(|item| item.stack.count), Some(0));
}

#[test]
fn the_ground_arrives_before_the_player_is_moved_and_old_movements_are_ignored() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    server.ticks(20);
    server.packets(ana);
    server.say(ana, "go arena");
    server.walk_to(ana, [0.5, SPAWN[1], 0.5]);
    server.walk_to(ana, [2.5, SPAWN[1], 0.5]);
    assert_eq!(position(&server, ana), SPAWN);
    server.ticks(3);
    let packets = server.packets(ana);
    let ground = packets.iter().position(
        |packet| matches!(packet, GamePacket::LevelChunk(chunk) if (chunk.x, chunk.z) == (0, 0)),
    );
    let moved = packets
        .iter()
        .position(|packet| matches!(packet, GamePacket::MovePlayer(_)));
    assert!(ground.is_some() && ground < moved, "{ground:?} {moved:?}");
    server.walk_to(ana, SPAWN);
    server.walk_to(ana, [2.5, SPAWN[1], 0.5]);
    assert_eq!(position(&server, ana), [2.5, SPAWN[1], 0.5]);
}

#[test]
fn nothing_of_the_old_world_stays_on_the_screen() {
    let log = Log::default();
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    let decorated = Guide {
        decorates: true,
        ..guide("main", &log)
    };
    assert!(server.level_mut().install(decorated).is_ok());
    assert!(server.add_world("arena", GameMode::Survival).is_ok());
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.say(luis, "puppet");
    server.ticks(20);
    assert!(server.hold(luis, "dirt", 5));
    server.drop_held(luis);
    server.ticks(20);
    let mut actors = BTreeSet::new();
    let mut listed = BTreeSet::new();
    let mut boards: BTreeSet<&str> = BTreeSet::new();
    let mut effects = BTreeSet::new();
    let mut watch = |packets: Vec<GamePacket>| {
        let mut boss = 0;
        for packet in packets {
            match packet {
                GamePacket::AddPlayer(added) => {
                    actors.insert(added.runtime_id);
                }
                GamePacket::AddItemActor(added) => {
                    actors.insert(added.runtime_id);
                }
                GamePacket::RemoveActor(removed) => {
                    actors.remove(&u64::try_from(removed.unique_id).unwrap_or_default());
                }
                GamePacket::PlayerList(PlayerList::Add(entries)) => {
                    listed.extend(entries.into_iter().map(|entry| entry.uuid));
                }
                GamePacket::PlayerList(PlayerList::Remove(uuids)) => {
                    listed.retain(|uuid| !uuids.contains(uuid));
                }
                GamePacket::SetDisplayObjective(shown) => {
                    boards.insert(shown.objective);
                }
                GamePacket::RemoveObjective(objective) => {
                    boards.remove(objective);
                }
                GamePacket::MobEffect(effect) => {
                    effects.insert(format!("{:?}", effect.change));
                }
                GamePacket::BossEvent(_) => boss += 1,
                _ => {}
            }
        }
        (
            actors.clone(),
            listed.len(),
            boards.len(),
            effects.len(),
            boss,
        )
    };
    let (seen, list, shown, _, boss) = watch(server.packets(ana));
    assert_eq!((seen.len(), list, shown, boss), (3, 3, 3, 1), "{seen:?}");
    let sent = server.console("world tp arena Ana");
    assert_eq!(sent, ["Sent Ana to the world arena"]);
    server.ticks(40);
    let packets = server.packets(ana);
    let restored = GamePacket::SetHud(SetHud {
        elements: vec![HudElement::Food],
        is_shown: true,
    });
    assert!(packets.contains(&restored));
    let compass = packets
        .iter()
        .filter(|packet| matches!(packet, GamePacket::SetSpawnPosition(_)));
    assert_eq!(compass.count(), 1);
    let (seen, list, shown, _, boss) = watch(packets);
    assert_eq!((seen.len(), list, shown, boss), (0, 1, 0, 1), "{seen:?}");
    assert!(!server.packets(luis).is_empty());
    let level = server
        .player(ana)
        .map(|session| session.effect_level(Effect::Speed));
    assert_eq!(level, Some(2));
}

#[test]
fn players_only_see_and_hear_those_in_their_world() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.ticks(20);
    assert!(server.level().sees(ana, luis));
    go(&mut server, ana, "arena");
    assert!(!server.level().sees(luis, ana));
    server.messages(ana);
    server.messages(luis);
    server.say(ana, "hello");
    assert!(server.messages(luis).is_empty());
    go(&mut server, luis, "arena");
    let arena = server.world("arena");
    assert!(arena.is_some_and(|arena| arena.sees(ana, luis) && arena.sees(luis, ana)));
    server.messages(luis);
    server.say(ana, "again");
    assert!(!server.messages(luis).is_empty());
}

#[test]
fn a_refused_player_returns_to_where_it_was() {
    let (mut server, log) = server();
    let closed = Guide {
        refuses: true,
        ..guide("closed", &log)
    };
    let added = server.add_world_with("closed", GameMode::Survival, |level| level.install(closed));
    assert!(added.is_ok());
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 7));
    server.ticks(20);
    for (world, place) in [
        ("main", [3.5, SPAWN[1], 0.5]),
        ("mine", [1.5, SPAWN[1], 3.5]),
    ] {
        if world != "main" {
            go(&mut server, ana, world);
        }
        server.walk_to(ana, SPAWN);
        server.walk_to(ana, place);
        assert_eq!(position(&server, ana), place);
        server.messages(ana);
        go(&mut server, ana, "closed");
        assert_eq!(server.whereabouts(ana), Some(world));
        assert_eq!((position(&server, ana), count(&server, ana)), (place, 7));
        let messages = server.messages(ana);
        assert!(
            messages
                .iter()
                .any(|text| text.contains("The arena is full")),
            "{messages:?}"
        );
    }
    assert!(server.kicked(ana).is_none());
}

#[test]
fn a_player_joins_the_world_it_left() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 12));
    go(&mut server, ana, "mine");
    server.walk_to(ana, SPAWN);
    server.walk_to(ana, [4.5, SPAWN[1], 2.5]);
    server.leave(ana);
    assert_eq!((server.whereabouts(ana), server.level().len()), (None, 0));

    let again = server.join_as(profile(ana, "Ana"));
    server.ticks(5);
    assert_eq!(server.whereabouts(again), Some("mine"));
    assert_eq!(
        (position(&server, again), count(&server, again)),
        ([4.5, SPAWN[1], 2.5], 12)
    );
    server.leave(again);
    server.save();
    let stored = server.stored(&account(ana));
    let world = stored.and_then(|record| record.world.as_ref());
    assert_eq!(world.map(WorldName::as_str), Some("mine"));

    server.close_world("mine");
    let last = server.join_as(profile(ana, "Ana"));
    server.ticks(5);
    assert_eq!(server.whereabouts(last), Some("main"));
    assert_eq!((position(&server, last), count(&server, last)), (SPAWN, 12));
}

#[test]
fn joining_twice_never_copies_items() {
    let (mut server, _) = server();
    let first = server.join("Ana");
    assert!(server.hold(first, "dirt", 64));
    server.save();
    go(&mut server, first, "mine");
    server.drop_held(first);
    let kept = count(&server, first);
    assert!(kept < 64);
    let second = server.join_as(profile(first, "Ana"));
    server.ticks(5);
    assert!(server.kicked(first).is_some());
    assert_eq!((server.whereabouts(first), server.level().len()), (None, 1));
    assert_eq!(server.whereabouts(second), Some("mine"));
    assert_eq!(count(&server, second), kept);
    let arena = server.world("mine");
    assert_eq!(arena.map(Level::len), Some(1));
}

#[test]
fn a_game_in_progress_does_not_leave_its_world() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 9));
    server.say(ana, "play");
    assert_eq!(count(&server, ana), 0);
    go(&mut server, ana, "arena");
    assert_eq!(count(&server, ana), 9);
    server.say(ana, "play");
    assert_eq!(count(&server, ana), 0);
    server.leave(ana);
    let again = server.join_as(profile(ana, "Ana"));
    assert_eq!(count(&server, again), 9);
}

#[test]
fn a_dead_player_arrives_alive() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    server.ticks(20);
    server.say(ana, "die");
    let is_alive = |server: &TestServer| server.player(ana).map(|session| session.is_alive());
    assert_eq!(is_alive(&server), Some(false));
    assert_eq!(
        server.console("world tp arena Ana"),
        ["Sent Ana to the world arena"]
    );
    server.ticks(5);
    assert_eq!(server.whereabouts(ana), Some("arena"));
    assert_eq!(is_alive(&server), Some(true));
}

#[test]
fn the_death_screen_can_be_left_in_another_world() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    server.ticks(20);
    server.say(ana, "die");
    server.console("world tp arena Ana");
    server.ticks(5);
    server.packets(ana);
    server.respawn(ana);
    let packets = server.packets(ana);
    let is_ready = |packet: &GamePacket| matches!(packet, GamePacket::Respawn(respawn) if respawn.state == RESPAWN_READY);
    assert!(packets.iter().any(is_ready));
    server.respawn(ana);
    assert!(!server.packets(ana).iter().any(is_ready));
}

#[test]
fn a_player_rejected_while_entering_another_world_can_return() {
    let (mut server, _) = server();
    let record = PlayerRecord {
        world: WorldName::parse("arena").ok(),
        position: SPAWN,
        ..PlayerRecord::default()
    };
    server.store(account(1), record);
    let ana = server.begin_join(profile(1, "Ana"));
    assert_eq!(server.whereabouts(ana), Some("arena"));
    let response = PackResponse::Refused;
    let refusal = ResourcePackClientResponse { response };
    server.send(ana, GamePacket::ResourcePackClientResponse(refusal));
    assert!(server.kicked(ana).is_some());
    server.leave(ana);
    assert_eq!((server.whereabouts(ana), server.level().len()), (None, 0));
    let again = server.join_as(profile(1, "Ana"));
    server.ticks(5);
    assert!(server.whereabouts(again).is_some());
    assert!(server.kicked(again).is_none());
}

#[test]
fn a_world_that_stops_answering_keeps_its_players_until_it_ends() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 5));
    go(&mut server, ana, "mine");
    let mine = WorldName::parse("mine");
    assert!(mine.is_ok_and(|mine| {
        server.level_mut().lose_world(&mine);
        server.level().has_other_worlds()
    }));
    assert_eq!(server.whereabouts(ana), Some("mine"));
    assert_eq!(
        server.console("world load mine"),
        ["The world mine is still opening or closing"]
    );
    server.close_world("mine");
    assert_eq!(server.whereabouts(ana), None);
}

#[test]
fn a_closed_world_returns_its_players() {
    let (mut server, log) = server();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    assert!(server.hold(ana, "dirt", 3));
    go(&mut server, ana, "arena");
    taken(&log);
    let closing = server.console("world unload arena");
    assert_eq!(
        closing,
        ["Closing the world arena, its players go to the main world"]
    );
    assert_eq!(server.whereabouts(ana), Some("main"));
    assert_eq!(count(&server, ana), 3);
    assert_eq!(taken(&log), ["arena left 1", "main joined 1"]);
    assert_eq!(
        server.console("world load arena"),
        ["The world arena is still opening or closing"]
    );
    server.close_world("arena");
    server.ticks(20);
    assert!(server.level().sees(ana, luis));
    assert_eq!(
        server.console("world unload arena"),
        ["The world arena is not open"]
    );
    assert_eq!(
        server.console("world unload main"),
        ["The world main stays open while the server runs"]
    );
}

#[test]
fn a_world_that_disappears_frees_its_players() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 5));
    go(&mut server, ana, "mine");
    server.close_world("mine");
    assert_eq!((server.whereabouts(ana), server.level().len()), (None, 0));
    let again = server.join_as(profile(ana, "Ana"));
    server.ticks(5);
    assert_eq!(
        (server.whereabouts(again), count(&server, again)),
        (Some("main"), 5)
    );
}

#[test]
fn a_shutdown_disconnects_everyone_and_keeps_their_items() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 8));
    go(&mut server, ana, "mine");
    let reason = Disconnect::new(0, "bye");
    server.change_in(None, |level, _| level.close_worlds(&reason));
    assert_eq!(server.kicked(ana), Some(&reason));
    assert_eq!(server.level().len(), 0);
    server.save();
    let stored = server.stored(&account(ana));
    let stacks = stored.map(|record| record.items.slots.iter().flatten().count());
    assert_eq!(stacks, Some(1));
}

#[test]
fn commands_of_the_server_work_from_any_world() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    operators(&mut server, ana);
    go(&mut server, ana, "arena");
    let listed = server.run(ana, "/list");
    assert!(
        listed.iter().any(|line| line.contains("Ana, Luis")),
        "{listed:?}"
    );
    let worlds = server.run(ana, "/world list");
    assert_eq!(worlds.len(), 4, "{worlds:?}");
    assert!(
        worlds[2].contains("arena") && worlds[2].contains('1'),
        "{worlds:?}"
    );
    server.messages(luis);
    server.run(ana, "/tell Luis hello there");
    assert!(
        server
            .messages(luis)
            .iter()
            .any(|text| text.contains("hello there"))
    );
    server.run(ana, "/say everyone");
    assert!(
        server
            .messages(luis)
            .iter()
            .any(|text| text.contains("everyone"))
    );
    assert!(
        server
            .messages(ana)
            .iter()
            .any(|text| text.contains("everyone"))
    );
    server.run(ana, "/world tp mine Luis");
    assert_eq!(server.whereabouts(luis), Some("mine"));
    server.run(ana, "/world tp arena Luis");
    assert_eq!(server.whereabouts(luis), Some("arena"));
    server.run(ana, "/world tp ARENA");
    server.run(ana, "/world tp main");
    assert_eq!(server.whereabouts(ana), Some("main"));
    server.run(ana, "/kick Luis bye");
    assert!(
        server
            .kicked(luis)
            .is_some_and(|reason| reason.message.contains("bye"))
    );
    assert_eq!((server.whereabouts(luis), server.level().len()), (None, 1));
}

#[test]
fn the_console_reaches_players_in_other_worlds() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    go(&mut server, ana, "mine");
    server.console("give ana dirt 5");
    assert_eq!((count(&server, ana), count(&server, luis)), (5, 0));
    server.console("kill Ana");
    server.ticks(2);
    let is_alive = |id| server.player(id).map(|session| session.is_alive());
    assert_eq!((is_alive(ana), is_alive(luis)), (Some(false), Some(true)));
    let unknown = server.console("kill Nobody");
    assert_eq!(unknown, ["That player cannot be found"]);
}

#[test]
fn an_operator_changed_in_one_world_changes_in_the_others() {
    let (mut server, _) = server();
    server.level_mut().set_access(AccessList::default());
    let ana = server.join("Ana");
    go(&mut server, ana, "arena");
    let is_refused = |lines: Vec<String>| lines.iter().any(|line| line.contains("unknown"));
    assert!(is_refused(server.run(ana, "/gamemode creative")));
    assert!(is_refused(server.run(ana, "/world tp main")));
    server.console("op Ana");
    assert!(server.level_mut().take_changed_access().is_some());
    server.tick();
    server.run(ana, "/gamemode creative");
    let mode = server.player(ana).map(|session| session.game_mode());
    assert_eq!(mode, Some(GameMode::Creative));
    server.console("deop Ana");
    assert!(server.level_mut().take_changed_access().is_some());
    server.tick();
    server.run(ana, "/gamemode survival");
    let mode = server.player(ana).map(|session| session.game_mode());
    assert_eq!(mode, Some(GameMode::Creative));
}

#[test]
fn a_ban_reaches_a_player_in_another_world() {
    let (mut server, _) = server();
    server.level_mut().set_access(AccessList::default());
    let ana = server.join("Ana");
    go(&mut server, ana, "arena");
    server.console("ban Ana cheating");
    assert!(
        server
            .kicked(ana)
            .is_some_and(|reason| reason.message.contains("cheating"))
    );
    assert_eq!((server.whereabouts(ana), server.level().len()), (None, 0));
    let again = server.join_as(profile(ana, "Ana"));
    assert!(server.kicked(again).is_some());
}

#[test]
fn worlds_are_opened_once_and_with_a_valid_name() {
    let (mut server, _) = server();
    assert_eq!(server.console("world create ../secret").len(), 1);
    assert_eq!(server.console("world load con").len(), 1);
    assert!(server.asked_worlds().is_empty());
    assert_eq!(
        server.console("world create Sky"),
        ["Opening the world sky"]
    );
    assert_eq!(
        server.console("world load sky"),
        ["The world sky is still opening or closing"]
    );
    let asked = server.asked_worlds();
    assert_eq!(
        asked
            .iter()
            .map(|(name, is_new)| (name.as_str(), *is_new))
            .collect::<Vec<_>>(),
        [("sky", true)]
    );
    assert!(server.add_world("sky", GameMode::Creative).is_ok());
    assert_eq!(
        server.console("world load sky"),
        ["The world sky is already open"]
    );
    let ana = server.join("Ana");
    go(&mut server, ana, "sky");
    assert_eq!(server.whereabouts(ana), Some("sky"));
}

#[test]
fn a_module_cannot_send_players_to_a_world_that_is_not_open() {
    let (mut server, log) = server();
    let ana = server.join("Ana");
    taken(&log);
    for world in ["nowhere", "../x", "main"] {
        go(&mut server, ana, world);
        assert_eq!(server.whereabouts(ana), Some("main"));
    }
    assert_eq!(taken(&log), ["main kept 1"; 3]);
}

#[test]
fn a_stored_world_that_refuses_lets_the_player_into_the_main_one() {
    let (mut server, log) = server();
    let closed = Guide {
        refuses: true,
        ..guide("closed", &log)
    };
    let added = server.add_world_with("closed", GameMode::Survival, |level| level.install(closed));
    assert!(added.is_ok());
    let record = PlayerRecord {
        world: WorldName::parse("closed").ok(),
        position: [9.5, SPAWN[1], 9.5],
        ..PlayerRecord::default()
    };
    server.store(account(1), record);
    let ana = server.join("Ana");
    server.ticks(5);
    assert_eq!(server.whereabouts(ana), Some("main"));
    assert_eq!(position(&server, ana), SPAWN);
}

#[test]
fn a_player_that_leaves_while_loading_another_world_is_forgotten() {
    let (mut server, _) = server();
    let record = PlayerRecord {
        world: WorldName::parse("arena").ok(),
        position: SPAWN,
        ..PlayerRecord::default()
    };
    server.store(account(1), record.clone());
    let ana = server.join("Ana");
    server.leave(ana);
    server.leave(ana);
    assert_eq!((server.whereabouts(ana), server.level().len()), (None, 0));
    let response = PackResponse::Completed;
    let late = ResourcePackClientResponse { response };
    server.send(ana, GamePacket::ResourcePackClientResponse(late));
    assert_eq!(server.world("arena").map(Level::len), Some(0));
}

#[test]
fn blocks_change_only_in_their_world() {
    let (mut server, _) = server();
    assert!(server.add_world("build", GameMode::Creative).is_ok());
    let ana = server.join("Ana");
    go(&mut server, ana, "build");
    server.walk_to(ana, SPAWN);
    let block = [2, GROUND, 2];
    let before = server.level().world().block(block);
    let air = server.level().world().air();
    server.break_block(ana, block);
    let broken = server
        .world("build")
        .and_then(|level| level.world().block(block));
    assert_eq!(broken, Some(air));
    assert_eq!(server.level().world().block(block), before);
    assert_ne!(before, Some(air));
}

#[test]
fn the_console_can_read_every_reply_about_worlds() {
    let (mut server, _) = server();
    let lines = server.console("world list");
    assert_eq!(
        lines,
        [
            "There are 3 worlds:",
            "main: 0 players",
            "arena: 0 players",
            "mine: 0 players"
        ]
    );
    for line in lines {
        assert_eq!(clean_message(&line), line);
    }
}

#[test]
fn stopping_from_another_world_stops_the_server() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    operators(&mut server, ana);
    go(&mut server, ana, "arena");
    assert!(!server.level_mut().take_stop());
    server.run(ana, "/stop");
    assert_eq!(server.whereabouts(ana), Some("arena"));
    assert!(server.level_mut().take_stop());
}

#[derive(Default)]
struct Trouble;

impl Module for Trouble {
    type Player = ();

    fn said(&mut self, control: &mut Control<'_, Self>, _: PlayerId, line: &xo_player::ChatLine) {
        match line.message.as_str() {
            "stop" => control.stop_server(),
            "break" => std::panic::resume_unwind(Box::new(())),
            _ => {}
        }
    }
}

#[test]
fn a_module_of_another_world_can_stop_the_server_but_its_failure_only_closes_its_world() {
    let (mut server, _) = server();
    let added = server.add_world_with("pit", GameMode::Survival, |level| level.install(Trouble));
    assert!(added.is_ok());
    let ana = server.join("Ana");
    go(&mut server, ana, "pit");
    server.say(ana, "stop");
    assert!(server.level_mut().take_stop());
    assert_eq!(server.whereabouts(ana), Some("pit"));
    server.say(ana, "break");
    server.ticks(2);
    assert_eq!(server.whereabouts(ana), Some("main"));
    assert!(!server.level_mut().take_stop());
}

#[test]
fn a_player_still_loading_a_world_is_sent_on_when_it_arrives() {
    let (mut server, _) = server();
    let record = PlayerRecord {
        world: WorldName::parse("arena").ok(),
        position: SPAWN,
        ..PlayerRecord::default()
    };
    server.store(account(1), record);
    let ana = server.begin_join(profile(1, "Ana"));
    server.ticks(2);
    assert_eq!(server.whereabouts(ana), Some("arena"));
    server.console("world tp mine Ana");
    server.ticks(2);
    assert_eq!(server.whereabouts(ana), Some("arena"));
    server.connect(ana);
    server.ticks(10);
    assert_eq!(server.whereabouts(ana), Some("mine"));
}

#[test]
fn a_view_distance_asked_while_joining_reaches_the_next_world() {
    let log = Log::default();
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    assert!(server.level_mut().install(guide("hall", &log)).is_ok());
    assert!(server.add_world("arena", GameMode::Survival).is_ok());
    let ana = server.begin_join(profile(1, "Ana"));
    for response in [PackResponse::HaveAllPacks, PackResponse::Completed] {
        let response = ResourcePackClientResponse { response };
        server.send(ana, GamePacket::ResourcePackClientResponse(response));
    }
    for radius in [2, 4] {
        let asked = RequestChunkRadius {
            radius,
            max_radius: 8,
        };
        server.send(ana, GamePacket::RequestChunkRadius(asked));
        server.ticks(2);
    }
    let ready = SetLocalPlayerAsInitialised { runtime_id: ana };
    server.send(ana, GamePacket::SetLocalPlayerAsInitialised(ready));
    server.ticks(40);
    assert_eq!(server.whereabouts(ana), Some("arena"));
    let radius = server.player(ana).map(|session| session.chunks().radius());
    assert_eq!(radius, Some(4));
}

#[test]
fn a_sneaking_player_is_still_sneaking_in_the_next_world() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    server.ticks(20);
    let sneaks = |server: &TestServer| server.player(ana).map(|session| session.pose().sneaking);
    server.press(ana, INPUT_START_SNEAKING);
    server.ticks(1);
    assert_eq!(sneaks(&server), Some(true));

    go(&mut server, ana, "arena");
    assert_eq!(server.whereabouts(ana), Some("arena"));
    assert_eq!(sneaks(&server), Some(true));

    server.press(ana, INPUT_STOP_SNEAKING);
    server.ticks(1);
    assert_eq!(sneaks(&server), Some(false));
    go(&mut server, ana, "main");
    assert_eq!(sneaks(&server), Some(false));
}
