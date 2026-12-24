use xo_player::{Caller, Control, Module, PlayerId, Reply};
use xo_protocol::{GameMode, GamePacket};
use xo_server::api::{Access, Call, Command};
use xo_testing::TestServer;

struct Dresser;

impl Module for Dresser {
    type Player = ();

    fn commands(&self) -> Vec<Command> {
        vec![Command {
            name: "dress",
            aliases: &[],
            description: "Changes the mode and the armour at once",
            access: Access::Player,
            overloads: vec![vec![]],
        }]
    }

    fn run(
        &mut self,
        level: &mut Control<'_, Self>,
        caller: Caller,
        _: &Call,
    ) -> Result<Vec<Reply>, Reply> {
        let helmet = level.item("iron_helmet", 1);
        if let Caller::Player(id) = caller
            && let Some(mut player) = level.player(id)
        {
            player
                .set_game_mode(GameMode::Adventure)
                .set_armour(0, helmet);
        }
        Ok(Vec::new())
    }
}

fn saw_armour(server: &mut TestServer, viewer: PlayerId, target: PlayerId) -> bool {
    server.packets(viewer).iter().any(
        |packet| matches!(packet, GamePacket::MobArmourEquipment(worn) if worn.runtime_id == target),
    )
}

#[test]
fn armour_changed_together_with_the_game_mode_is_seen_by_the_others() {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    assert!(server.level_mut().install(Dresser).is_ok());
    let ana = server.join("Ana");
    let leo = server.join("Leo");
    server.ticks(20);
    assert!(server.level().sees(leo, ana));
    server.packets(leo);
    server.run(ana, "/dress");
    server.ticks(20);
    assert!(saw_armour(&mut server, leo, ana));
}
