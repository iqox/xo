use xo_player::{Control, FIRST_LIGHTNING_ID, Module, PlayerId, Weather};
use xo_protocol::{GameMode, GamePacket, INPUT_START_SNEAKING, INPUT_STOP_SNEAKING};
use xo_testing::{SPAWN, TestServer};

struct Sky;

impl Module for Sky {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_weather(Weather::Rain);
    }

    fn sneaked(&mut self, level: &mut Control<'_, Self>, _: PlayerId, _: bool) {
        level.show_lightning([f32::NAN; 3]);
        level.show_lightning([9_000.0, 64.0, 0.0]);
        level.show_lightning(SPAWN);
    }

    fn held(&mut self, level: &mut Control<'_, Self>, _: PlayerId, hotbar_slot: u8) {
        level.set_weather(if hotbar_slot == 1 {
            Weather::Thunder
        } else {
            Weather::Clear
        });
    }
}

fn events(server: &mut TestServer, id: PlayerId) -> Vec<i32> {
    let packets = server.packets(id).into_iter();
    packets
        .filter_map(|packet| match packet {
            GamePacket::WorldEvent(event) if (3001..=3004).contains(&event.event) => {
                Some(event.event)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_weather_is_shown_on_entering_and_when_it_changes() {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    assert_eq!(server.level_mut().install(Sky), Ok(()));
    server.start();
    let ana = server.join("Ana");
    server.ticks(5);
    assert_eq!(events(&mut server, ana), [3001, 3004]);
    for (slot, weather, expected) in [
        (1, Weather::Thunder, [3001, 3002]),
        (2, Weather::Clear, [3003, 3004]),
    ] {
        server.select(ana, slot);
        server.ticks(2);
        assert_eq!(server.level().weather(), weather);
        assert_eq!(events(&mut server, ana), expected);
    }
    server.select(ana, 3);
    server.ticks(2);
    assert!(events(&mut server, ana).is_empty());
}

#[test]
fn lightning_is_seen_only_by_those_who_are_near() {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    assert_eq!(server.level_mut().install(Sky), Ok(()));
    let (ana, leo) = (server.join("Ana"), server.join("Leo"));
    server.ticks(20);
    server.packets(leo);
    for (flag, id) in [
        (INPUT_START_SNEAKING, FIRST_LIGHTNING_ID + 1),
        (INPUT_STOP_SNEAKING, FIRST_LIGHTNING_ID + 3),
    ] {
        server.input(ana, |input| input.flags |= 1 << flag);
        server.tick();
        let packets = server.packets(leo).into_iter();
        let bolts: Vec<(u64, [f32; 3])> = packets
            .filter_map(|packet| match packet {
                GamePacket::AddActor(actor) if actor.kind == "minecraft:lightning_bolt" => {
                    Some((actor.runtime_id, actor.position))
                }
                _ => None,
            })
            .collect();
        assert_eq!(bolts, [(id, SPAWN)]);
    }
}
