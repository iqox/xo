use std::sync::mpsc::{Receiver, Sender, channel};

use bytes::BytesMut;
use xo_player::{
    Burst, BurstShape, Combat, Control, Dye, FIRST_PROJECTILE_ID, Firework, Impact,
    MAX_BURST_COLOURS, MAX_FIREWORK_BURSTS, MAX_FIREWORK_FLIGHT, MAX_PROJECTILES, Module, PlayerId,
};
use xo_protocol::{
    ACTOR_EVENT_FIREWORK, GameMode, GamePacket, METADATA_FIREWORK, MetadataValue, PlaySound,
};
use xo_testing::{SPAWN, TestServer};

type Act = Box<dyn FnOnce(&mut Control<'_, Pyrotechnics>) + Send>;

struct Pyrotechnics {
    act: Option<Act>,
    hit_sender: Sender<Impact>,
}

impl Module for Pyrotechnics {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(Combat::default());
        if let Some(act) = self.act.take() {
            act(level);
        }
    }

    fn projectile_hit(&mut self, _: &mut Control<'_, Self>, impact: &Impact) {
        assert_eq!(self.hit_sender.send(impact.clone()), Ok(()));
    }
}

fn setup(
    act: impl FnOnce(&mut Control<'_, Pyrotechnics>, PlayerId, PlayerId, PlayerId) + Send + 'static,
) -> (TestServer, PlayerId, PlayerId, PlayerId, Receiver<Impact>) {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    let (ana, bea, leo) = (server.join("Ana"), server.join("Bea"), server.join("Leo"));
    server.walk_to(bea, [SPAWN[0] + 2.0, SPAWN[1], SPAWN[2]]);
    server.console("tp Leo 200 64 0");
    server.ticks(20);
    assert!((server.player(leo).unwrap().position()[0] - 200.0).abs() < 1.0);
    server.packets(ana);
    server.packets(bea);
    server.packets(leo);
    let (hit_sender, hits) = channel();
    let module = Pyrotechnics {
        act: Some(Box::new(move |level| act(level, ana, bea, leo))),
        hit_sender,
    };
    assert_eq!(server.level_mut().install(module), Ok(()));
    server.start();
    (server, ana, bea, leo, hits)
}

fn sounds(packets: &[GamePacket]) -> Vec<(String, f32)> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            GamePacket::PlaySound(PlaySound { name, volume, .. }) => Some((name.clone(), *volume)),
            _ => None,
        })
        .collect()
}

fn health(server: &TestServer, id: PlayerId) -> f32 {
    server.player(id).map_or(0.0, |player| player.health())
}

#[test]
fn a_firework_launches_flies_bursts_with_sound_and_does_no_damage() {
    let (sender, rocket_id) = channel();
    let (mut server, ana, bea, leo, hits) = setup(move |level, _, _, _| {
        let burst = Burst::new(BurstShape::LargeBall, &[Dye::Red, Dye::Yellow])
            .fading_to(&[Dye::Blue])
            .twinkling()
            .with_trail();
        let firework = Firework::new().flying_for(5).burst(burst);
        let id = level.launch_firework(firework, SPAWN);
        assert!(id.is_some_and(|id| id >= FIRST_PROJECTILE_ID));
        assert_eq!(sender.send(id.unwrap()), Ok(()));
    });
    let id = rocket_id.try_recv().unwrap();

    assert_eq!(
        sounds(&server.packets(ana)),
        [("firework.launch".to_owned(), 1.0)]
    );
    assert_eq!(
        sounds(&server.packets(bea)),
        [("firework.launch".to_owned(), 1.0)]
    );
    assert!(server.packets(leo).is_empty());

    server.tick();
    let packets = server.packets(ana);
    let actor = packets.iter().find_map(|packet| match packet {
        GamePacket::AddActor(actor) if actor.runtime_id == id => Some(actor),
        _ => None,
    });
    let actor = actor.unwrap();
    let mut wire = BytesMut::new();
    assert_eq!(
        GamePacket::AddActor(actor.clone()).encode(&mut wire),
        Ok(())
    );
    assert_eq!(actor.kind, "minecraft:fireworks_rocket");
    let Some(MetadataValue::Compound(nbt)) = actor.metadata.0.get(&METADATA_FIREWORK) else {
        unreachable!("firework metadata must be present");
    };
    let fireworks = nbt.get("Fireworks").unwrap();
    assert_eq!(fireworks.get("Flight").and_then(|v| v.as_i8()), Some(0));
    let explosions = fireworks
        .get("Explosions")
        .and_then(|v| v.as_list())
        .unwrap();
    assert_eq!(explosions.len(), 1);
    let exp = &explosions[0];
    assert_eq!(exp.get("FireworkType").and_then(|v| v.as_i8()), Some(1));
    assert_eq!(
        exp.get("FireworkColor").and_then(|v| v.as_byte_array()),
        Some([1_u8, 11_u8].as_slice())
    );
    assert_eq!(
        exp.get("FireworkFade").and_then(|v| v.as_byte_array()),
        Some([4_u8].as_slice())
    );
    assert_eq!(exp.get("FireworkFlicker").and_then(|v| v.as_i8()), Some(1));
    assert_eq!(exp.get("FireworkTrail").and_then(|v| v.as_i8()), Some(1));

    server.ticks(4);
    let moving = server.packets(ana);
    let last_y = moving
        .iter()
        .rev()
        .find_map(|packet| match packet {
            GamePacket::MoveActorAbsolute(moved) if moved.runtime_id == id => {
                Some(moved.position[1])
            }
            _ => None,
        })
        .unwrap();
    assert!(last_y > SPAWN[1]);

    server.tick();
    for viewer in [ana, bea] {
        let packets = server.packets(viewer);
        assert!(packets.iter().any(|packet| {
            matches!(
                packet,
                GamePacket::ActorEvent(event)
                    if event.runtime_id == id && event.event == ACTOR_EVENT_FIREWORK
            )
        }));
        assert_eq!(
            sounds(&packets),
            [
                ("firework.large_blast".to_owned(), 3.0),
                ("firework.twinkle".to_owned(), 3.0)
            ]
        );
        assert!(packets.iter().any(|packet| {
            matches!(
                packet,
                GamePacket::RemoveActor(removed) if removed.unique_id.unsigned_abs() == id
            )
        }));
    }
    assert!(server.packets(leo).is_empty());
    assert!(hits.try_recv().is_err());
    assert!((health(&server, ana) - 20.0).abs() < f32::EPSILON);
    assert!((health(&server, bea) - 20.0).abs() < f32::EPSILON);
}

#[test]
fn small_burst_empty_colours_and_bounds_are_enforced() {
    let (sender, ids) = channel();
    let (mut server, ana, _, _, _) = setup(move |level, _, _, _| {
        let many_dyes = [Dye::Red; MAX_BURST_COLOURS + 4];
        let mut firework = Firework::default().flying_for(MAX_FIREWORK_FLIGHT + 50);
        for _ in 0..(MAX_FIREWORK_BURSTS + 3) {
            let burst = Burst::new(BurstShape::SmallBall, &many_dyes).fading_to(&many_dyes);
            firework = firework.burst(burst);
        }
        let bounded = level.launch_firework(firework, SPAWN).unwrap();
        let plain = level
            .launch_firework(
                Firework::default()
                    .flying_for(0)
                    .burst(Burst::new(BurstShape::Spray, &[])),
                SPAWN,
            )
            .unwrap();
        let silent = level
            .launch_firework(Firework::default().flying_for(1), SPAWN)
            .unwrap();
        assert_eq!(sender.send([bounded, plain, silent]), Ok(()));
    });
    let [bounded, plain, silent] = ids.try_recv().unwrap();
    server.packets(ana);
    server.tick();
    let packets = server.packets(ana);

    let bounded_actor = packets
        .iter()
        .find_map(|packet| match packet {
            GamePacket::AddActor(actor) if actor.runtime_id == bounded => Some(actor),
            _ => None,
        })
        .unwrap();
    let Some(MetadataValue::Compound(nbt)) = bounded_actor.metadata.0.get(&METADATA_FIREWORK)
    else {
        unreachable!("firework metadata must be present");
    };
    let fireworks = nbt.get("Fireworks").unwrap();
    assert_eq!(
        fireworks.get("Flight").and_then(|v| v.as_i8()),
        Some(i8::try_from(MAX_FIREWORK_FLIGHT / 10).unwrap())
    );
    let explosions = fireworks
        .get("Explosions")
        .and_then(|v| v.as_list())
        .unwrap();
    assert_eq!(explosions.len(), MAX_FIREWORK_BURSTS);
    assert_eq!(
        explosions[0]
            .get("FireworkColor")
            .and_then(|v| v.as_byte_array())
            .map(<[u8]>::len),
        Some(MAX_BURST_COLOURS)
    );
    assert_eq!(
        explosions[0]
            .get("FireworkFade")
            .and_then(|v| v.as_byte_array())
            .map(<[u8]>::len),
        Some(MAX_BURST_COLOURS)
    );

    let plain_actor = packets
        .iter()
        .find_map(|packet| match packet {
            GamePacket::AddActor(actor) if actor.runtime_id == plain => Some(actor),
            _ => None,
        })
        .unwrap();
    let Some(MetadataValue::Compound(plain_nbt)) = plain_actor.metadata.0.get(&METADATA_FIREWORK)
    else {
        unreachable!("firework metadata must be present");
    };
    let plain_bursts = plain_nbt
        .get("Fireworks")
        .and_then(|v| v.get("Explosions"))
        .and_then(|v| v.as_list())
        .unwrap();
    assert_eq!(
        plain_bursts[0]
            .get("FireworkColor")
            .and_then(|v| v.as_byte_array()),
        Some([Dye::White as u8].as_slice())
    );

    server.tick();
    let packets = server.packets(ana);
    assert!(packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::ActorEvent(event)
                if event.runtime_id == plain && event.event == ACTOR_EVENT_FIREWORK
        )
    }));
    assert!(packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::ActorEvent(event)
                if event.runtime_id == silent && event.event == ACTOR_EVENT_FIREWORK
        )
    }));
    assert_eq!(sounds(&packets), [("firework.blast".to_owned(), 3.0)]);

    server.ticks(MAX_FIREWORK_FLIGHT - 2);
    assert!(sounds(&server.packets(ana)).is_empty());
    server.tick();
    assert_eq!(
        sounds(&server.packets(ana)),
        [("firework.blast".to_owned(), 3.0)]
    );
}

#[test]
fn invalid_positions_and_capacity_limit_are_refused() {
    let (mut server, ana, _, _, _) = setup(move |level, _, _, _| {
        for bad in [
            [f32::NAN, SPAWN[1], SPAWN[2]],
            [SPAWN[0], f32::INFINITY, SPAWN[2]],
            [SPAWN[0], SPAWN[1], f32::NEG_INFINITY],
        ] {
            assert_eq!(level.launch_firework(Firework::default(), bad), None);
        }
        let launched: Vec<u64> = (0..MAX_PROJECTILES)
            .filter_map(|_| level.launch_firework(Firework::default(), SPAWN))
            .collect();
        assert_eq!(launched.len(), MAX_PROJECTILES);
        assert_eq!(level.launch_firework(Firework::default(), SPAWN), None);
        for id in launched {
            assert!(level.remove_projectile(id));
        }
    });
    assert_eq!(sounds(&server.packets(ana)).len(), MAX_PROJECTILES);
    server.tick();
    assert!(!server.packets(ana).iter().any(|packet| matches!(
        packet,
        GamePacket::AddActor(actor) if actor.kind == "minecraft:fireworks_rocket"
    )));
}
