use xo_player::{Control, Module, PlayerId, Weather};
use xo_protocol::{GameMode, GamePacket};
use xo_testing::TestServer;

struct Sky;

impl Module for Sky {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_weather(Weather::Rain);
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
