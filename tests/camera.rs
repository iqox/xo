use std::collections::BTreeMap;
use std::sync::mpsc::channel;

use xo_player::{
    CameraView, Control, Fade, InputLock, Module, Perspective, PlayerId, Scene, seconds,
};
use xo_protocol::{
    CameraInstruction, CameraSet, CameraShake, Easing, GameMode, GamePacket, INPUT_LOCK_CAMERA,
    INPUT_LOCK_JUMP, INPUT_LOCK_MOVEMENT, ShakeKind, Text,
};
use xo_testing::{SPAWN, TestServer};

const HIGH: [f32; 3] = [10.0, 80.0, 10.0];
const SCENE_LOCKS: u32 = INPUT_LOCK_CAMERA | INPUT_LOCK_MOVEMENT;

type Act = Box<dyn FnOnce(&mut Control<'_, Director>) + Send>;

#[derive(Default)]
struct Director {
    act: Option<Act>,
    fails: bool,
}

impl Module for Director {
    type Player = u32;

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        if let Some(act) = self.act.take() {
            act(level);
        }
        assert!(!self.fails, "this module fails on purpose");
    }

    fn camera_returned(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        if let Some(count) = level.data(id) {
            *count += 1;
        }
        let count = level.data(id).map(|count| *count);
        level.tell(id, format!("returned {}", count.unwrap_or_default()));
    }
}

fn act<R: Send + 'static>(
    server: &mut TestServer,
    act: impl FnOnce(&mut Control<'_, Director>) -> R + Send + 'static,
) -> R {
    let (sender, receiver) = channel();
    let act: Act = Box::new(move |level| {
        assert!(sender.send(act(level)).is_ok());
    });
    let director = Director {
        act: Some(act),
        fails: false,
    };
    assert_eq!(server.level_mut().install(director), Ok(()));
    server.tick();
    let Ok(result) = receiver.try_recv() else {
        unreachable!("the module fails or does not run");
    };
    result
}

fn play(server: &mut TestServer, id: PlayerId, scene: Scene) -> bool {
    act(server, move |level| {
        level
            .player(id)
            .is_some_and(|mut player| player.play_scene(scene))
    })
}

fn returns(packets: &[GamePacket]) -> usize {
    let returned = |packet: &&GamePacket| matches!(packet, GamePacket::Text(Text::System(text)) if text.starts_with("returned"));
    packets.iter().filter(returned).count()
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

fn instructions(packets: &[GamePacket]) -> Vec<CameraInstruction> {
    let found = packets.iter().filter_map(|packet| match packet {
        GamePacket::CameraInstruction(instruction) => Some((**instruction).clone()),
        _ => None,
    });
    found.collect()
}

fn sets(packets: &[GamePacket]) -> Vec<CameraSet> {
    let instructions = instructions(packets).into_iter();
    instructions.filter_map(|found| found.set).collect()
}

fn locks(packets: &[GamePacket]) -> Vec<u32> {
    let found = packets.iter().filter_map(|packet| match packet {
        GamePacket::InputLocks(locks) => Some(*locks),
        _ => None,
    });
    found.collect()
}

fn is_given_back(packets: &[GamePacket]) -> bool {
    let instructions = instructions(packets);
    instructions.last().is_some_and(|last| {
        last.clear == Some(true) || last.field_of_view.is_some_and(|view| view.clears)
    }) && locks(packets).last() == Some(&0)
}

fn set(view: CameraView, ease: Option<(Easing, f32)>) -> CameraSet {
    CameraSet {
        ease,
        position: Some(view.position()),
        rotation: Some(view.rotation()),
        ..CameraSet::default()
    }
}

#[test]
fn the_presets_arrive_on_joining_and_nothing_else_of_the_camera() {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    let ana = server.join("Ana");
    server.ticks(20);
    let packets = server.packets(ana);
    let presets = packets.iter().filter_map(|packet| match packet {
        GamePacket::CameraPresets(presets) => Some(presets[0].name),
        _ => None,
    });
    assert_eq!(presets.collect::<Vec<_>>(), ["minecraft:free"]);
    assert!(instructions(&packets).is_empty() && locks(&packets).is_empty());
}

#[test]
fn a_view_looks_at_a_place_with_the_angles_of_the_game() {
    let look = |point| {
        let view = CameraView::at([0.0; 3]).looking_at(point);
        view.rotation().map(|angle| angle.round() + 0.0)
    };
    assert_eq!(look([0.0, 0.0, 5.0]), [0.0, 0.0]);
    assert_eq!(look([-5.0, 0.0, 0.0]), [0.0, 90.0]);
    assert_eq!(look([5.0, 0.0, 0.0]), [0.0, -90.0]);
    assert_eq!(look([0.0, -5.0, 0.0])[0], 90.0);
    assert_eq!(look([0.0, 5.0, 5.0]), [-45.0, 0.0]);
}

#[test]
fn a_scene_shows_its_steps_in_time_and_gives_the_camera_back() {
    let (mut server, ana, leo) = two_players();
    let first = CameraView::at(HIGH).looking_at(SPAWN);
    let second = CameraView::at([-10.0, 80.0, 10.0]).turned(30.0, -90.0);
    let scene = Scene::new()
        .fade(Fade::black().times(10, 5, 10))
        .cut(first)
        .wait(5)
        .glide(second, 40, Easing::InOutSine)
        .zoom(10.0, 20, Easing::Linear)
        .shake(ShakeKind::Rotational, 9.0, 200)
        .wait(3);
    assert!(play(&mut server, ana, scene));
    let packets = server.packets(ana);
    let shown = instructions(&packets);
    assert_eq!(
        shown[0].fade.and_then(|fade| fade.times),
        Some([0.5, 0.25, 0.5])
    );
    assert_eq!(sets(&packets), [set(first, None)]);
    assert_eq!(locks(&packets), [SCENE_LOCKS]);
    server.ticks(4);
    assert!(sets(&server.packets(ana)).is_empty());
    server.tick();
    let glided = sets(&server.packets(ana));
    assert_eq!(glided[0].ease, Some((Easing::InOutSine, 2.0)));
    assert_eq!(glided[0].position, Some(second.position()));
    server.ticks(39);
    assert!(instructions(&server.packets(ana)).is_empty());
    server.tick();
    let packets = server.packets(ana);
    let zoom = instructions(&packets)[0].field_of_view;
    assert_eq!(
        zoom.map(|zoom| (zoom.degrees, zoom.clears)),
        Some((30.0, false))
    );
    let shake = CameraShake::Add {
        intensity: 4.0,
        seconds: 10.0,
        kind: ShakeKind::Rotational,
    };
    assert!(packets.contains(&GamePacket::CameraShake(shake)));
    server.ticks(3);
    let packets = server.packets(ana);
    assert!(is_given_back(&packets));
    assert!(packets.contains(&GamePacket::CameraShake(CameraShake::Stop)));
    assert_eq!(returns(&packets), 1);
    server.ticks(22);
    assert!(instructions(&server.packets(ana)).is_empty());
    assert!(instructions(&server.packets(leo)).is_empty());
}

#[test]
fn a_travel_passes_through_its_views_without_turning_the_long_way() {
    let (mut server, ana, _) = two_players();
    let views = [
        CameraView::at([0.0, 70.0, 0.0]).turned(0.0, 170.0),
        CameraView::at([10.0, 75.0, 0.0]).turned(10.0, -170.0),
        CameraView::at([20.0, 70.0, 0.0]).turned(0.0, -150.0),
    ];
    assert!(play(
        &mut server,
        ana,
        Scene::new().travel(views, 40).stay()
    ));
    server.ticks(59);
    let shown = sets(&server.packets(ana));
    assert_eq!(shown[0], set(views[0], None));
    assert_eq!(shown.len(), 41);
    let places: Vec<[f32; 3]> = shown.iter().filter_map(|set| set.position).collect();
    let yaws: Vec<f32> = shown
        .iter()
        .filter_map(|set| set.rotation.map(|[_, yaw]| yaw))
        .collect();
    assert_eq!(places.last(), Some(&[20.0, 70.0, 0.0]));
    assert_eq!(yaws.last(), Some(&210.0));
    for pair in places.windows(2) {
        assert!(
            (-0.01..1.5).contains(&(pair[1][0] - pair[0][0])),
            "{pair:?}"
        );
    }
    assert!(yaws.windows(2).all(|pair| (pair[1] - pair[0]).abs() < 5.0));
    let nearest = |[x, y, _]: &[f32; 3]| (x - 10.0).hypot(y - 75.0);
    assert!(places.iter().map(nearest).fold(f32::MAX, f32::min) < 0.6);
    assert!(
        shown[1..]
            .iter()
            .all(|set| set.ease == Some((Easing::Linear, 0.1)))
    );
}

#[test]
fn a_followed_player_stays_in_view_and_the_camera_returns_when_it_leaves() {
    let (mut server, ana, leo) = two_players();
    assert!(play(
        &mut server,
        ana,
        Scene::new().follow(leo, [0.0, 3.0, -5.0]).stay(),
    ));
    let [x, y, z] = SPAWN;
    let shown = sets(&server.packets(ana));
    let position = shown[0].position.unwrap_or_default();
    assert!(
        (position[1] - (y + 1.62 + 3.0)).abs() < 0.01,
        "{position:?}"
    );
    server.ticks(4);
    assert!(sets(&server.packets(ana)).is_empty());
    server.walk_to(leo, [x + 0.3, y, z]);
    server.tick();
    let moved = sets(&server.packets(ana));
    assert_eq!(moved[0].position.map(|[x, ..]| x), Some(position[0] + 0.3));
    server.leave(leo);
    server.tick();
    let packets = server.packets(ana);
    assert!(is_given_back(&packets));
    assert_eq!(returns(&packets), 1);
}

#[test]
fn watching_through_a_player_hides_it_and_shows_it_again() {
    let (mut server, ana, leo) = two_players();
    let removed = |packets: &[GamePacket]| {
        let mut packets = packets.iter();
        packets.any(|packet| matches!(packet, GamePacket::RemoveActor(_)))
    };
    let added = |packets: &[GamePacket]| {
        let mut packets = packets.iter();
        packets
            .any(|packet| matches!(packet, GamePacket::AddPlayer(added) if added.runtime_id == leo))
    };
    assert!(play(&mut server, ana, Scene::new().watch(leo).stay()));
    assert!(removed(&server.packets(ana)) && !server.level().sees(ana, leo));
    server.input(leo, |input| {
        input.pitch = 20.0;
        input.yaw = 45.0;
        input.head_yaw = 45.0;
    });
    server.tick();
    let turned = sets(&server.packets(ana));
    assert_eq!(
        turned.last().and_then(|set| set.rotation),
        Some([20.0, 45.0])
    );
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(ana) {
            assert!(player.is_in_scene());
            player.release_camera();
            assert!(!player.is_in_scene());
        }
    });
    server.ticks(3);
    let packets = server.packets(ana);
    assert!(is_given_back(&packets) && added(&packets));
    assert!(server.level().sees(ana, leo));
    assert_eq!(returns(&packets), 0);
}

#[test]
fn a_spectator_is_carried_to_whom_it_watches() {
    let (mut server, ana, leo) = two_players();
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(leo) {
            player.teleport([60.5, SPAWN[1], 0.5]);
        }
        if let Some(mut player) = level.player(ana) {
            player.set_game_mode(GameMode::Spectator);
            assert!(player.play_scene(Scene::new().watch(leo).stay()));
        }
    });
    server.ticks(3);
    let place = server.player(ana).map(|session| session.position()[0]);
    assert_eq!(place, Some(60.5));
}

#[test]
fn death_gives_the_camera_and_the_keys_back() {
    let (mut server, ana, _) = two_players();
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(ana) {
            player.lock_input(&[InputLock::Jumping]);
            assert!(player.play_scene(Scene::new().cut(CameraView::at(HIGH)).stay()));
        }
    });
    let both = SCENE_LOCKS | INPUT_LOCK_JUMP;
    assert_eq!(locks(&server.packets(ana)), [INPUT_LOCK_JUMP, both]);
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(ana) {
            player.kill();
        }
    });
    server.ticks(2);
    let packets = server.packets(ana);
    assert!(is_given_back(&packets));
    assert!(returns(&packets) > 0);
    let scene = Scene::new().cut(CameraView::at(HIGH)).stay();
    assert!(!play(&mut server, ana, scene));
    assert!(sets(&server.packets(ana)).is_empty());
}

#[test]
fn another_world_and_joining_again_give_the_camera_back() {
    let (mut server, ana, _) = two_players();
    assert!(server.add_world("arena", GameMode::Survival).is_ok());
    let scene = Scene::new().cut(CameraView::at(HIGH)).stay();
    assert!(play(&mut server, ana, scene.clone()));
    server.ticks(1);
    server.packets(ana);
    act(&mut server, move |level| {
        assert!(
            level
                .player(ana)
                .is_some_and(|mut player| player.send_to("arena"))
        );
    });
    server.ticks(5);
    assert_eq!(server.whereabouts(ana), Some("arena"));
    assert!(is_given_back(&server.packets(ana)));

    let (mut server, _, leo) = two_players();
    assert!(play(&mut server, leo, scene));
    server.ticks(1);
    server.leave(leo);
    server.ticks(2);
    let leo = server.join("Leo");
    server.ticks(20);
    let packets = server.packets(leo);
    assert!(instructions(&packets).is_empty() && locks(&packets).is_empty());
}

#[test]
fn a_module_that_fails_in_a_world_does_not_keep_the_camera() {
    let (mut server, ana, _) = two_players();
    let film = move |level: &mut Control<'_, Director>| {
        level.each_player(|player| {
            player.play_scene(Scene::new().cut(CameraView::at(HIGH)).stay());
        });
    };
    let prepared = server.add_world_with("arena", GameMode::Survival, |level| {
        let mut waited = 0;
        level.install(Director {
            act: Some(Box::new(move |level| {
                level.every(1, move |director, level| {
                    waited += 1;
                    if waited == 10 {
                        film(level);
                    }
                    director.fails = waited == 20;
                });
            })),
            fails: false,
        })
    });
    assert!(prepared.is_ok());
    act(&mut server, move |level| {
        if let Some(mut player) = level.player(ana) {
            player.send_to("arena");
        }
    });
    server.ticks(14);
    assert_eq!(sets(&server.packets(ana)).len(), 1);
    server.ticks(20);
    assert_eq!(server.whereabouts(ana), Some("main"));
    assert!(is_given_back(&server.packets(ana)));
}

#[test]
fn a_scene_that_makes_no_sense_is_refused() {
    let (mut server, ana, _) = two_players();
    let view = CameraView::at(HIGH);
    let refused = vec![
        Scene::new(),
        Scene::new().cut(CameraView::at([f32::NAN, 0.0, 0.0])),
        Scene::new().cut(view.turned(200.0, 0.0)),
        Scene::new().cut(view.turned(0.0, f32::INFINITY)),
        Scene::new().travel([view], 20),
        Scene::new().travel([view; 65], 20),
        Scene::new().wait(u64::MAX),
        Scene::new().zoom(f32::NAN, 1, Easing::Linear),
        (0..257).fold(Scene::new(), |scene, _| scene.wait(1)),
    ];
    for scene in refused {
        assert!(!play(&mut server, ana, scene));
    }
    assert!(instructions(&server.packets(ana)).is_empty());
}

#[test]
fn an_unlocked_scene_leaves_the_keys_and_another_one_takes_its_place() {
    let (mut server, ana, _) = two_players();
    let above = Scene::new().cut(CameraView::at(HIGH)).stay().unlocked();
    assert!(play(&mut server, ana, above));
    let packets = server.packets(ana);
    assert!(locks(&packets).is_empty() && sets(&packets).len() == 1);
    let behind = Scene::new().perspective(Perspective::ThirdPerson).stay();
    assert!(play(&mut server, ana, behind));
    let packets = server.packets(ana);
    let shown: BTreeMap<u32, bool> = sets(&packets)
        .iter()
        .map(|set| (set.preset, set.position.is_some()))
        .collect();
    assert_eq!(shown, [(2, false)].into());
    assert_eq!(locks(&packets), [SCENE_LOCKS]);
    assert_eq!(returns(&packets), 0);
}

#[test]
fn the_scene_of_the_guide_plays_to_its_end() {
    let (mut server, ana, leo) = two_players();
    let centre = [0.5, 64.0, 0.5];
    let corners = [
        [30.5, 90.0, 30.5],
        [30.5, 80.0, -30.5],
        [-30.5, 75.0, -30.5],
    ];
    let scene = Scene::new()
        .fade(Fade::black().times(10, 10, 20))
        .wait(10)
        .travel(
            corners.map(|place| CameraView::at(place).looking_at(centre)),
            seconds(8),
        )
        .glide(
            CameraView::at([0.5, 70.0, 12.5]).looking_at(centre),
            40,
            Easing::InOutSine,
        )
        .wait(20)
        .follow(leo, [0.0, 2.0, -4.0])
        .wait(seconds(3));
    assert!(play(&mut server, ana, scene));
    server.ticks(289);
    assert!(!is_given_back(&server.packets(ana)));
    server.tick();
    assert!(is_given_back(&server.packets(ana)));
}
