use serde_json::Value;
use xo_player::{
    Control, MAX_PARTICLE_NAME_BYTES, MAX_PARTICLE_VARIABLES, Module, Particle, PlayerId,
};
use xo_protocol::{
    GameMode, GamePacket, SpawnParticle, WORLD_EVENT_DESTROY_BLOCK_SILENTLY, WORLD_EVENT_PARTICLE,
    WORLD_EVENT_SPLASH, WorldEvent,
};
use xo_testing::{SPAWN, TestServer};

type Act = Box<dyn FnOnce(&mut Control<'_, Emitter>) + Send>;

struct Emitter {
    act: Option<Act>,
}

impl Module for Emitter {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        if let Some(act) = self.act.take() {
            act(level);
        }
    }
}

fn setup(
    act: impl FnOnce(&mut Control<'_, Emitter>, PlayerId, PlayerId, PlayerId) + Send + 'static,
) -> (TestServer, PlayerId, PlayerId, PlayerId) {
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
    let module = Emitter {
        act: Some(Box::new(move |level| act(level, ana, bea, leo))),
    };
    assert_eq!(server.level_mut().install(module), Ok(()));
    server.start();
    (server, ana, bea, leo)
}

fn spawned(packets: &[GamePacket]) -> Vec<&SpawnParticle> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            GamePacket::SpawnParticle(particle) => Some(particle),
            _ => None,
        })
        .collect()
}

fn world_events(packets: &[GamePacket]) -> Vec<WorldEvent> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            GamePacket::WorldEvent(event) => Some(*event),
            _ => None,
        })
        .collect()
}

#[test]
fn named_particles_reach_everyone_nearby_or_one_player() {
    let place = [1.5, 66.0, 2.5];
    let (mut server, ana, bea, leo) = setup(move |level, ana, _, _| {
        level.show_particle("minecraft:heart_particle", SPAWN);
        if let Some(mut player) = level.player(ana) {
            player.show_particle("minecraft:flame_particle", place);
        }
    });

    assert_eq!(
        spawned(&server.packets(ana)),
        [
            &SpawnParticle {
                name: "minecraft:heart_particle".to_owned(),
                position: SPAWN,
                variables: None,
            },
            &SpawnParticle {
                name: "minecraft:flame_particle".to_owned(),
                position: place,
                variables: None,
            },
        ]
    );
    assert_eq!(
        spawned(&server.packets(bea)),
        [&SpawnParticle {
            name: "minecraft:heart_particle".to_owned(),
            position: SPAWN,
            variables: None,
        }]
    );
    assert!(server.packets(leo).is_empty());
}

#[test]
fn effects_carry_variables_and_builtin_world_events() {
    let (mut server, ana, bea, leo) = setup(move |level, ana, _, _| {
        let stone = level.block("stone").unwrap();
        let spark = Particle::named("custom:spark")
            .number("size", 2.5)
            .vector("dir", [0.0, 1.0, 0.0])
            .colour("tint", [255, 0, 0]);
        level.show_effect(&spark, SPAWN);
        level.show_effect(&Particle::dust([10, 20, 30]), SPAWN);
        level.show_effect(&Particle::flame([40, 50, 60]), SPAWN);
        level.show_effect(&Particle::potion([70, 80, 90]), SPAWN);
        level.show_effect(&Particle::splash([100, 110, 120]), SPAWN);
        if let Some(mut player) = level.player(ana) {
            player.show_effect(&Particle::broken_block(stone), SPAWN);
        }
    });

    let ana_packets = server.packets(ana);
    let ana_particles = spawned(&ana_packets);
    assert_eq!(ana_particles.len(), 1);
    assert_eq!(ana_particles[0].name, "custom:spark");
    let raw = ana_particles[0].variables.as_deref().unwrap();
    let parsed: Value = serde_json::from_str(raw).unwrap();
    let vars = parsed.as_array().unwrap();
    assert_eq!(vars.len(), 3);
    assert_eq!(vars[0]["name"], "variable.size");
    assert_eq!(vars[0]["value"]["type"], "float");
    assert_eq!(vars[0]["value"]["value"], 2.5);
    assert_eq!(vars[1]["name"], "variable.dir");
    assert_eq!(vars[1]["value"]["type"], "member_array");
    assert_eq!(vars[1]["value"]["value"][1]["name"], ".y");
    assert_eq!(vars[1]["value"]["value"][1]["value"]["value"], 1.0);
    assert_eq!(vars[2]["name"], "variable.tint");
    assert_eq!(vars[2]["value"]["value"][0]["name"], ".r");
    assert_eq!(vars[2]["value"]["value"][0]["value"]["value"], 1.0);
    assert_eq!(vars[2]["value"]["value"][1]["value"]["value"], 0.0);

    let stone = server.level().block("stone").unwrap();
    assert_eq!(
        world_events(&ana_packets),
        [
            WorldEvent {
                event: WORLD_EVENT_PARTICLE | 33,
                position: SPAWN,
                data: i32::from_be_bytes([u8::MAX, 10, 20, 30]),
            },
            WorldEvent {
                event: WORLD_EVENT_PARTICLE | 57,
                position: SPAWN,
                data: i32::from_be_bytes([u8::MAX, 40, 50, 60]),
            },
            WorldEvent {
                event: WORLD_EVENT_PARTICLE | 34,
                position: SPAWN,
                data: i32::from_be_bytes([u8::MAX, 70, 80, 90]),
            },
            WorldEvent {
                event: WORLD_EVENT_SPLASH,
                position: SPAWN,
                data: i32::from_be_bytes([u8::MAX, 100, 110, 120]),
            },
            WorldEvent {
                event: WORLD_EVENT_DESTROY_BLOCK_SILENTLY,
                position: SPAWN,
                data: stone.cast_signed(),
            },
        ]
    );
    assert_eq!(world_events(&server.packets(bea)).len(), 4);
    assert!(server.packets(leo).is_empty());
}

#[test]
fn invalid_identifiers_positions_blocks_and_variables_are_ignored() {
    let long = "a".repeat(MAX_PARTICLE_NAME_BYTES + 1);
    let long_for_player = long.clone();
    let (mut server, ana, bea, _) = setup(move |level, ana, _, _| {
        level.show_particle("", SPAWN);
        level.show_particle(&long, SPAWN);
        level.show_particle("minecraft:heart_particle", [f32::NAN, 64.0, 0.0]);
        level.show_particle("minecraft:heart_particle", [0.0, f32::INFINITY, 0.0]);

        level.show_effect(&Particle::named(""), SPAWN);
        level.show_effect(&Particle::named(long.clone()), SPAWN);
        level.show_effect(&Particle::dust([1, 2, 3]), [0.0, 64.0, f32::NEG_INFINITY]);
        level.show_effect(&Particle::broken_block(1), SPAWN);
        level.show_effect(&Particle::broken_block(u32::MAX), SPAWN);

        if let Some(mut player) = level.player(ana) {
            player.show_particle("", SPAWN);
            player.show_particle(&long_for_player, SPAWN);
            player.show_particle("minecraft:heart_particle", [f32::NAN, 64.0, 0.0]);
            player.show_effect(&Particle::named(""), SPAWN);
            player.show_effect(&Particle::named(long.clone()), SPAWN);
            player.show_effect(&Particle::splash([1, 2, 3]), [0.0, f32::NAN, 0.0]);
            player.show_effect(&Particle::broken_block(1), SPAWN);

            let rejected_vars = Particle::named("custom:filtered")
                .number("", 1.0)
                .number("bad name", 1.0)
                .number(&long, 1.0)
                .number("nan", f32::NAN)
                .number("inf", f32::INFINITY)
                .vector("bad_vec", [0.0, f32::NEG_INFINITY, 0.0]);
            player.show_effect(&rejected_vars, SPAWN);

            let mut capped = Particle::named("custom:capped");
            let limit = u16::try_from(MAX_PARTICLE_VARIABLES).unwrap();
            for index in 0..(limit + 4) {
                capped = capped.number(&format!("v_{index}"), f32::from(index));
            }
            player.show_effect(&capped, SPAWN);
        }
    });

    let packets = server.packets(ana);
    assert!(world_events(&packets).is_empty());
    let particles = spawned(&packets);
    assert_eq!(particles.len(), 2);
    assert_eq!(particles[0].name, "custom:filtered");
    assert_eq!(particles[0].variables, None);
    assert_eq!(particles[1].name, "custom:capped");
    let parsed: Value = serde_json::from_str(particles[1].variables.as_deref().unwrap()).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), MAX_PARTICLE_VARIABLES);
    assert!(server.packets(bea).is_empty());
}
