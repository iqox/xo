use xo_player::{ChatLine, Control, Decision, Module, PlayerId, PlayerView};
use xo_protocol::{GameMode, ItemStack, StackRequest};
use xo_testing::{GROUND, TestServer};

type Act = fn(&mut Control<'_, Script>, PlayerId);

struct Script {
    acts: Vec<Act>,
    refuses: bool,
    dropped: u32,
}

impl Module for Script {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        let act = line.message.parse().ok();
        if let Some(act) = act.and_then(|act: usize| self.acts.get(act)) {
            act(level, id);
        }
        if line.message == "dropped" {
            level.tell(id, format!("dropped {}", self.dropped));
        }
    }

    fn may_move_items(&mut self, _: &mut PlayerView<'_, ()>, _: &StackRequest) -> Decision {
        Decision::allow_if(!self.refuses, "")
    }

    fn may_drop(&mut self, _: &mut PlayerView<'_, ()>, _: &ItemStack) -> Decision {
        Decision::allow_if(!self.refuses, "")
    }

    fn dropped(&mut self, _: &mut Control<'_, Self>, _: PlayerId, _: &ItemStack) {
        self.dropped += 1;
    }
}

fn server(refuses: bool, acts: &[Act]) -> (TestServer, PlayerId) {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    let script = Script {
        acts: acts.to_vec(),
        refuses,
        dropped: 0,
    };
    assert!(server.level_mut().install(script).is_ok());
    server.start();
    let ana = server.join("Ana");
    server.ticks(20);
    (server, ana)
}

fn act(server: &mut TestServer, id: PlayerId, number: usize) {
    server.say(id, &number.to_string());
    server.ticks(20);
}

fn count(server: &TestServer, id: PlayerId, slot: usize) -> u16 {
    let items = server.player(id).map(|player| player.inventory().items());
    let item = items.and_then(|items| items.slots.into_iter().nth(slot).flatten());
    item.map_or(0, |item| item.count)
}

#[test]
fn a_module_cannot_set_more_items_than_fit_in_a_slot() {
    let (mut server, ana) = server(
        false,
        &[|level, id| {
            let (stone, pearl) = (level.item("stone", 300), level.item("ender_pearl", 300));
            let sword = level.item("iron_sword", 2);
            if let Some(mut player) = level.player(id) {
                player.set_item(0, stone).set_item(1, pearl);
                player.set_item(2, sword);
            }
        }],
    );
    act(&mut server, ana, 0);
    let counts = [0, 1, 2].map(|slot| count(&server, ana, slot));
    assert_eq!(counts, [64, 16, 1]);
}

#[test]
fn a_large_drop_falls_as_several_piles() {
    let (mut server, _) = server(
        false,
        &[|level, _| {
            let stone = level.item("stone", 150);
            assert!(stone.is_some_and(|stone| level.drop_item([40, GROUND + 1, 0], stone)));
            let far = level.item("stone", 0);
            assert!(far.is_some_and(|none| !level.drop_item([40, GROUND + 1, 0], none)));
        }],
    );
    let ana = server.join("Leo");
    server.ticks(20);
    act(&mut server, ana, 0);
    let mut counts: Vec<u16> = server
        .level()
        .dropped_items()
        .iter()
        .map(|(_, item)| item.stack().count)
        .collect();
    counts.sort_unstable();
    assert_eq!(counts, [22, 64, 64]);
}
