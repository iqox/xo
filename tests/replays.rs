use std::sync::Arc;
use std::sync::mpsc::channel;

use bytes::BytesMut;
use xo_binary::Writer;
use xo_nbt::{NbtEncoding, NbtTag};
use xo_player::{
    Combat, Control, FIRST_DISPLAY_ID, MAX_REPLAY_BYTES, MAX_REPLAY_SPEED, MAX_REPLAY_TICKS,
    MAX_REPLAYS, Module, PlaybackId, PlayerId, PlayerProfile, RecordingId, Replay, ReplayError,
    Structure, Zone,
};
use xo_protocol::{
    ACTOR_EVENT_HURT, ANIMATE_SWING_ARM, Disconnect, GameMode, GamePacket, INPUT_MISSED_SWING,
    PlayerList, Skin,
};
use xo_testing::{GROUND, SPAWN, TestServer};

const HEADER_BYTES: usize = 37;

type Act = Box<dyn FnOnce(&mut Control<'_, Recorder>) + Send>;

#[derive(Default)]
struct Recorder {
    act: Option<Act>,
}

impl Module for Recorder {
    type Player = ();

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        if let Some(act) = self.act.take() {
            act(level);
        }
    }
}

fn act<R: Send + 'static>(
    server: &mut TestServer,
    work: impl FnOnce(&mut Control<'_, Recorder>) -> R + Send + 'static,
) -> R {
    let (sender, receiver) = channel();
    let act: Act = Box::new(move |level| {
        assert!(sender.send(work(level)).is_ok());
    });
    assert_eq!(
        server.level_mut().install(Recorder { act: Some(act) }),
        Ok(())
    );
    server.tick();
    receiver.try_recv().unwrap()
}

fn start_server() -> TestServer {
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    server.start();
    server
}

fn zone() -> Zone {
    Zone::between([-10, GROUND, -10], [15, GROUND + 10, 15])
}

fn record_up_to(
    server: &mut TestServer,
    ticks: u64,
    bytes: usize,
) -> Result<RecordingId, ReplayError> {
    act(server, move |level| {
        level.start_recording(zone(), ticks, bytes)
    })
}

fn record(server: &mut TestServer) -> RecordingId {
    record_up_to(server, 1_000, MAX_REPLAY_BYTES).unwrap()
}

fn stop(server: &mut TestServer, id: RecordingId) -> Replay {
    act(server, move |level| level.stop_recording(id)).unwrap()
}

fn play(server: &mut TestServer, replay: &Replay) -> Result<PlaybackId, ReplayError> {
    let replay = replay.clone();
    act(server, move |level| level.play_replay(replay))
}

fn put(server: &mut TestServer, position: [i32; 3], block: &'static str) {
    act(server, move |level| {
        let block = level.block(block).unwrap();
        level.set_block(position, block).unwrap();
    });
}

fn moved_positions(packets: &[GamePacket], id: u64) -> Vec<[f32; 3]> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            GamePacket::MoveActorAbsolute(movement) if movement.runtime_id == id => {
                Some(movement.position)
            }
            _ => None,
        })
        .collect()
}

fn has_swing(packets: &[GamePacket], id: u64) -> bool {
    packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::Animate(animate)
                if animate.runtime_id == id && animate.action == ANIMATE_SWING_ARM
        )
    })
}

fn has_hurt(packets: &[GamePacket], id: u64) -> bool {
    packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::ActorEvent(event)
                if event.runtime_id == id && event.event == ACTOR_EVENT_HURT
        )
    })
}

fn has_held(packets: &[GamePacket], id: u64, network_id: i32) -> bool {
    let in_spawn = packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::AddPlayer(added)
                if added.runtime_id == id && added.held.stack.network_id == network_id
        )
    });
    let in_update = packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::HeldItemUpdate(update)
                if update.runtime_id == id && update.item.stack.network_id == network_id
        )
    });
    in_spawn || in_update
}

fn has_armour(packets: &[GamePacket], id: u64, slot: usize, network_id: i32) -> bool {
    packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::MobArmourEquipment(eq)
                if eq.runtime_id == id && eq.armour[slot].stack.network_id == network_id
        )
    })
}

fn is_removed(packets: &[GamePacket], id: u64) -> bool {
    packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::RemoveActor(removed) if removed.unique_id.unsigned_abs() == id
        )
    })
}

fn spawned_ids(packets: &[GamePacket], min_id: u64) -> Vec<(u64, String)> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            GamePacket::AddPlayer(added) if added.runtime_id >= min_id => {
                Some((added.runtime_id, added.name.clone()))
            }
            _ => None,
        })
        .collect()
}

fn is_named(server: &TestServer, position: [i32; 3], name: &str) -> bool {
    server.block_at(position) == Some(format!("minecraft:{name}").as_str())
}

fn shown_as(packets: &[GamePacket], name: &str) -> Option<u64> {
    let spawned = spawned_ids(packets, FIRST_DISPLAY_ID);
    let found = spawned.into_iter().find(|(_, shown)| shown == name);
    found.map(|(id, _)| id)
}

fn walk_east(server: &mut TestServer, id: PlayerId, steps: u8) {
    for step in 1..=steps {
        let east = f32::from(step) * 0.2;
        server.walk_to(id, [SPAWN[0] + east, SPAWN[1], SPAWN[2]]);
        server.tick();
    }
}

#[test]
fn a_match_is_recorded_and_played_again() {
    let mut server = start_server();
    act(&mut server, |level| {
        level.set_combat(Combat::default().delay(0));
    });
    let ana = server.join("Ana");
    let leo = server.join("Leo");
    server.ticks(10);
    assert!(server.hold(ana, "diamond_sword", 1));
    assert!(server.hold(leo, "iron_helmet", 1));
    server.click_air(leo);
    server.tick();
    let [sword, helmet, apple] = ["diamond_sword", "iron_helmet", "apple"]
        .map(|name| server.level().item(name, 1).unwrap().network_id);

    let recording = record(&mut server);
    server.walk_to(ana, [SPAWN[0] + 0.2, SPAWN[1], SPAWN[2]]);
    server.input(ana, |input| {
        input.yaw = 90.0;
        input.head_yaw = 90.0;
        input.flags = 1_u128 << INPUT_MISSED_SWING;
    });
    server.tick();
    assert!(server.hold(ana, "apple", 1));
    server.attack(ana, leo);
    server.tick();
    server.leave(leo);
    server.tick();
    let replay = stop(&mut server, recording);
    assert_eq!(replay.ticks(), 4);
    let decoded = Replay::from_bytes(&replay.to_bytes().unwrap()).unwrap();
    assert_eq!(decoded, replay);

    server.leave(ana);
    let watcher = server.join("Watcher");
    server.ticks(10);
    server.packets(watcher);
    let playback = play(&mut server, &decoded).unwrap();
    let first = server.packets(watcher);
    let ana = shown_as(&first, "Ana").unwrap();
    let leo = shown_as(&first, "Leo").unwrap();
    assert!(has_held(&first, ana, sword));
    assert!(has_armour(&first, leo, 0, helmet));
    assert_eq!(server.level().len(), 1);

    server.tick();
    let second = server.packets(watcher);
    assert!(!moved_positions(&second, ana).is_empty());
    assert!(has_swing(&second, ana));
    server.tick();
    let third = server.packets(watcher);
    assert!(has_held(&third, ana, apple));
    assert!(!is_removed(&third, ana));
    assert_eq!(shown_as(&third, "Ana"), None);
    assert!(has_hurt(&third, leo));
    server.tick();
    assert!(is_removed(&server.packets(watcher), leo));
    server.tick();
    assert_eq!(server.level().replay_tick(playback), None);
    assert!(is_removed(&server.packets(watcher), ana));
}

#[test]
fn blocks_start_as_they_were_and_come_back_at_the_end() {
    let mut server = start_server();
    server.join("Ana");
    server.ticks(10);
    let place = [3, 64, 3];
    put(&mut server, place, "stone");
    let recording = record(&mut server);
    put(&mut server, place, "gold_block");
    put(&mut server, place, "diamond_block");
    let replay = stop(&mut server, recording);
    assert_eq!(replay.ticks(), 3);
    assert!(is_named(&server, place, "diamond_block"));

    let playback = play(&mut server, &replay).unwrap();
    for block in ["stone", "gold_block", "diamond_block"] {
        assert!(is_named(&server, place, block), "{block}");
        assert!(server.level().replay_tick(playback).is_some());
        server.tick();
    }
    assert_eq!(server.level().replay_tick(playback), None);
    assert!(is_named(&server, place, "diamond_block"));
}

fn fence_in_water() -> Structure {
    let compound = |fields: Vec<(&str, NbtTag)>| {
        let fields = fields.into_iter();
        NbtTag::Compound(fields.map(|(name, tag)| (name.to_owned(), tag)).collect())
    };
    let integers =
        |values: &[i32]| NbtTag::List(values.iter().map(|value| NbtTag::Int(*value)).collect());
    let palette = ["minecraft:oak_fence", "minecraft:water"].map(|name| {
        compound(vec![
            ("name", NbtTag::String(name.to_owned())),
            ("states", compound(vec![])),
            ("version", NbtTag::Int(18_168_865)),
        ])
    });
    let palette = compound(vec![
        ("block_palette", NbtTag::List(palette.to_vec())),
        ("block_position_data", compound(vec![])),
    ]);
    let layers = [&[0][..], &[1]].map(integers).to_vec();
    let content = compound(vec![
        ("block_indices", NbtTag::List(layers)),
        ("palette", compound(vec![("default", palette)])),
    ]);
    let file = compound(vec![
        ("format_version", NbtTag::Int(1)),
        ("size", integers(&[1; 3])),
        ("structure", content),
        ("structure_world_origin", integers(&[0; 3])),
    ]);
    let mut bytes = BytesMut::new();
    let mut writer = Writer::new(&mut bytes);
    xo_nbt::encode(&mut writer, NbtEncoding::LittleEndian, "", &file).unwrap();
    Structure::read(&bytes).unwrap()
}

#[test]
fn water_and_chests_under_a_replay_come_back() {
    let mut server = start_server();
    server.join("Ana");
    server.ticks(10);
    let (wet, chest) = ([3, 64, 3], [5, 64, 5]);
    let recording = record(&mut server);
    put(&mut server, wet, "gold_block");
    put(&mut server, chest, "gold_block");
    let replay = stop(&mut server, recording);

    put(&mut server, chest, "chest");
    act(&mut server, move |level| {
        let apple = level.item("apple", 3).unwrap();
        level.paste(fence_in_water(), wet, |_, _, _| {}).unwrap();
        assert!(level.set_chest_item(chest, 0, Some(apple)));
    });
    server.ticks(2);
    let water = server.level().block("water");
    assert_eq!(server.level().world().second_layer(wet), water);
    let items = server.level().chest_items(chest);
    let playback = play(&mut server, &replay).unwrap();
    assert!(is_named(&server, chest, "air"));
    act(&mut server, move |level| {
        assert!(level.jump_replay(playback, 2));
    });
    assert!(is_named(&server, wet, "gold_block"));
    act(&mut server, move |level| {
        assert!(level.stop_replay(playback))
    });
    assert!(is_named(&server, wet, "oak_fence"));
    assert_eq!(server.level().world().second_layer(wet), water);
    assert_eq!(server.level().chest_items(chest), items);
}

#[test]
fn a_replay_can_pause_jump_and_change_speed() {
    let mut server = start_server();
    let ana = server.join("Ana");
    server.ticks(10);
    let place = [3, 64, 3];
    let recording = record(&mut server);
    walk_east(&mut server, ana, 3);
    put(&mut server, place, "gold_block");
    walk_east(&mut server, ana, 3);
    let replay = stop(&mut server, recording);
    assert_eq!(replay.ticks(), 8);

    let playback = play(&mut server, &replay).unwrap();
    act(&mut server, move |level| {
        for speed in [-1.0, f32::NAN, MAX_REPLAY_SPEED + 1.0] {
            assert!(!level.set_replay_speed(playback, speed));
        }
        assert!(!level.jump_replay(playback, 8));
        assert!(level.set_replay_speed(playback, 0.0));
    });
    let paused = server.level().replay_tick(playback);
    server.ticks(5);
    assert_eq!(server.level().replay_tick(playback), paused);
    for (tick, block) in [(6, "gold_block"), (2, "air"), (4, "gold_block")] {
        act(&mut server, move |level| {
            assert!(level.jump_replay(playback, tick));
        });
        assert_eq!(server.level().replay_tick(playback), Some(tick));
        assert!(is_named(&server, place, block), "{tick}");
    }
    act(&mut server, move |level| {
        assert!(level.set_replay_speed(playback, 0.5));
    });
    server.ticks(2);
    assert_eq!(server.level().replay_tick(playback), Some(5));
    act(&mut server, move |level| {
        assert!(level.set_replay_speed(playback, 2.0));
    });
    assert_eq!(server.level().replay_tick(playback), Some(7));
    server.tick();
    assert_eq!(server.level().replay_tick(playback), None);
}

#[test]
fn a_closing_level_puts_its_blocks_back() {
    let mut server = start_server();
    server.join("Ana");
    server.ticks(10);
    let place = [3, 64, 3];
    let recording = record(&mut server);
    put(&mut server, place, "gold_block");
    let replay = stop(&mut server, recording);
    play(&mut server, &replay).unwrap();
    assert!(is_named(&server, place, "air"));
    let mut out = Vec::new();
    let reason = Disconnect::new(0, "shut");
    server.level_mut().close(&reason, &mut out);
    assert!(is_named(&server, place, "gold_block"));
}

#[test]
fn two_replays_never_share_a_block() {
    let mut server = start_server();
    server.join("Ana");
    server.ticks(10);
    let recording = record(&mut server);
    put(&mut server, [3, 64, 3], "gold_block");
    let replay = stop(&mut server, recording);
    let playback = play(&mut server, &replay).unwrap();
    assert_eq!(play(&mut server, &replay), Err(ReplayError::Occupied));
    act(&mut server, move |level| {
        level.stop_replay(playback);
        assert!(!level.stop_replay(playback));
    });
    assert!(play(&mut server, &replay).is_ok());
}

#[test]
fn a_recording_stops_at_its_limits() {
    let mut server = start_server();
    let ana = server.join("Ana");
    server.ticks(10);
    for (ticks, bytes) in [
        (0, 1_024),
        (u64::from(MAX_REPLAY_TICKS) + 1, 1_024),
        (10, HEADER_BYTES - 1),
        (10, MAX_REPLAY_BYTES + 1),
    ] {
        let refused = record_up_to(&mut server, ticks, bytes);
        assert_eq!(refused, Err(ReplayError::Invalid("limits")));
    }

    let recording = record_up_to(&mut server, 4, MAX_REPLAY_BYTES).unwrap();
    walk_east(&mut server, ana, 6);
    assert!(!server.level().is_recording(recording));
    let full = stop(&mut server, recording);
    assert_eq!(full.ticks(), 4);

    let limit = full.to_bytes().unwrap().len();
    let recording = record_up_to(&mut server, 100, limit).unwrap();
    walk_east(&mut server, ana, 20);
    assert!(!server.level().is_recording(recording));
    let short = stop(&mut server, recording);
    assert!(short.to_bytes().unwrap().len() <= limit);
    assert!((1..20).contains(&short.ticks()));

    let empty = record_up_to(&mut server, 100, HEADER_BYTES).unwrap();
    let empty = stop(&mut server, empty);
    assert_eq!(empty.ticks(), 0);
    assert_eq!(empty.to_bytes().unwrap().len(), HEADER_BYTES);
    for _ in 0..MAX_REPLAYS {
        record(&mut server);
    }
    let refused = record_up_to(&mut server, 10, 1_024);
    assert_eq!(refused, Err(ReplayError::TooMany));
}

#[test]
fn a_skin_that_does_not_fit_never_hides_the_player() {
    let mut server = start_server();
    let skin = Skin {
        geometry: vec![b' '; 600 * 1024],
        ..Skin::default()
    };
    server.join_as(PlayerProfile {
        name: "Ana".to_owned(),
        uuid: [7; 16],
        xuid: "7".to_owned(),
        play_fab_id: String::new(),
        skin: Arc::new(skin.clone()),
    });
    server.ticks(10);
    for (max_bytes, fits) in [(512 * 1024, false), (1024 * 1024, true)] {
        let recording = record_up_to(&mut server, 1_000, max_bytes).unwrap();
        server.ticks(5);
        assert!(server.level().is_recording(recording));
        let replay = stop(&mut server, recording);
        assert!(replay.ticks() >= 5);
        assert!(replay.to_bytes().unwrap().len() <= max_bytes);
        let watcher = server.join("Watcher");
        server.ticks(10);
        server.packets(watcher);
        play(&mut server, &replay).unwrap();
        let packets = server.packets(watcher);
        assert!(shown_as(&packets, "Ana").is_some());
        let skins = packets.iter().filter_map(|packet| match packet {
            GamePacket::PlayerList(PlayerList::Add(entries)) => Some(entries),
            _ => None,
        });
        let shown = skins.flatten().find(|entry| entry.name == "Ana").unwrap();
        assert_eq!(*shown.skin == skin, fits);
        assert_eq!(shown.skin.image.data.is_empty(), fits);
        server.leave(watcher);
        server.ticks(10);
    }
}

#[test]
fn hostile_bytes_are_refused() {
    let mut server = start_server();
    server.join("Ana");
    server.ticks(10);
    let recording = record(&mut server);
    put(&mut server, [1, 64, 1], "gold_block");
    let valid = stop(&mut server, recording).to_bytes().unwrap();
    assert!(Replay::from_bytes(&valid).is_ok());
    for length in 0..valid.len() {
        assert!(Replay::from_bytes(&valid[..length]).is_err(), "{length}");
    }
    let mut longer = valid.clone();
    longer.push(0);
    assert_eq!(
        Replay::from_bytes(&longer),
        Err(ReplayError::Invalid("end"))
    );
    let huge = vec![0; MAX_REPLAY_BYTES + 1];
    assert_eq!(Replay::from_bytes(&huge), Err(ReplayError::Invalid("size")));

    let header = |ticks: u32, events: u32, event: &[u8]| {
        let mut bytes = valid[..HEADER_BYTES - 8].to_vec();
        bytes.extend(ticks.to_le_bytes());
        bytes.extend(events.to_le_bytes());
        bytes.extend(event);
        Replay::from_bytes(&bytes)
    };
    assert!(header(1, 0, &[]).is_ok());
    for (ticks, events, event, wrong) in [
        (MAX_REPLAY_TICKS + 1, 0, &[][..], "length"),
        (1, u32::MAX, &[], "length"),
        (1, 1, &[1, 5, 0], "length"),
        (1, 1, &[0, 5, 0], "player"),
        (1, 1, &[0, 9], "event"),
        (1, 1, &[0, 8, 26, 0, 0], "block"),
        (1, 1, &[0, 0, 1, b'A', 1], "skin"),
    ] {
        let refused = header(ticks, events, event);
        assert_eq!(refused, Err(ReplayError::Invalid(wrong)), "{event:?}");
    }
    let mut wide = valid.clone();
    wide[5..9].copy_from_slice(&i32::MIN.to_le_bytes());
    assert_eq!(Replay::from_bytes(&wide), Err(ReplayError::Invalid("zone")));

    let mut unknown = valid;
    let last = unknown.len() - 4;
    unknown[last..].copy_from_slice(&u32::MAX.to_le_bytes());
    let unknown = Replay::from_bytes(&unknown).unwrap();
    assert!(matches!(
        play(&mut server, &unknown),
        Err(ReplayError::Edit(_))
    ));
    assert!(is_named(&server, [1, 64, 1], "gold_block"));
}
