use xo_player::{ChatLine, Control, Decision, Module, PlayerId, PlayerView};
use xo_protocol::{
    CONTAINER_CURSOR, CONTAINER_HOTBAR, ContainerClose, GameMode, GamePacket, ItemStack, SlotRef,
    StackAction, StackRequest,
};
use xo_testing::{GROUND, SPAWN, TestServer};

type Act = fn(&mut Control<'_, Script>, PlayerId);

struct Script {
    acts: Vec<Act>,
    refuses: bool,
    dropped: u32,
    clicked: Vec<(PlayerId, PlayerId)>,
}

impl Module for Script {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        let act = line.message.parse().ok();
        if let Some(act) = act.and_then(|act: usize| self.acts.get(act)) {
            act(level, id);
        }
        if line.message == "clicked" {
            level.tell(id, format!("{:?}", self.clicked));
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

    fn clicked_player(&mut self, _: &mut Control<'_, Self>, id: PlayerId, other: PlayerId) {
        self.clicked.push((id, other));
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
        clicked: Vec::new(),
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

fn dress(level: &mut Control<'_, Script>, id: PlayerId) {
    let plate = level.item("iron_chestplate", 1);
    if let Some(mut player) = level.player(id) {
        player.set_item(0, plate).hold(0);
    }
}

#[test]
fn armour_put_on_with_a_click_asks_like_any_other_move() {
    for refuses in [false, true] {
        let (mut server, ana) = server(refuses, &[dress]);
        act(&mut server, ana, 0);
        server.click_air(ana);
        assert_eq!(count(&server, ana, 0), u16::from(refuses));
    }
}

fn fill_slots(level: &mut Control<'_, Script>, id: PlayerId) {
    let stone = level.item("stone", 64);
    if let Some(mut player) = level.player(id) {
        for slot in 0..36 {
            player.set_item(slot, stone.clone());
        }
    }
}

fn lift(server: &mut TestServer, id: PlayerId) {
    let slot = |container| SlotRef {
        container,
        dynamic_id: None,
        slot: 0,
        stack_id: 0,
    };
    let source = server
        .player(id)
        .map_or(0, |player| player.inventory().instances()[0].stack_id);
    let take = StackAction::Take {
        count: 64,
        source: SlotRef {
            stack_id: source,
            ..slot(CONTAINER_HOTBAR)
        },
        destination: slot(CONTAINER_CURSOR),
    };
    let request = StackRequest {
        id: -1,
        actions: vec![take],
    };
    server.send(id, GamePacket::ItemStackRequest(vec![request]));
}

#[test]
fn an_item_left_on_the_cursor_asks_before_it_is_dropped() {
    for (is_locked, on_ground) in [(false, 1), (true, 0)] {
        let (mut server, ana) = server(
            false,
            &[fill_slots, |level, _| {
                level.after(1, |script, _| script.refuses = true);
            }],
        );
        act(&mut server, ana, 0);
        lift(&mut server, ana);
        let cursor = |server: &TestServer| {
            let player = server.player(ana);
            player.is_some_and(|player| player.inventory().cursor().is_some())
        };
        assert!(cursor(&server));
        act(&mut server, ana, 0);
        if is_locked {
            act(&mut server, ana, 1);
        }
        let close = ContainerClose {
            window: 0,
            container_type: 0,
            server_side: false,
        };
        server.send(ana, GamePacket::ContainerClose(close));
        assert_eq!(server.level().dropped_items().iter().count(), on_ground);
        assert_eq!(cursor(&server), is_locked);
        server.messages(ana);
        server.say(ana, "dropped");
        let told = format!("dropped {on_ground}");
        assert!(server.messages(ana).contains(&told));
    }
}

#[test]
fn replacing_an_open_container_closes_it() {
    let (mut server, ana) = server(
        false,
        &[|level, _| {
            let barrel = level.block("barrel").unwrap_or_default();
            assert_eq!(level.set_block([1, GROUND + 1, 1], barrel), Ok(()));
        }],
    );
    act(&mut server, ana, 0);
    let place = [1, GROUND + 1, 1];
    server.click_block(ana, place);
    let open = |server: &TestServer| {
        server
            .player(ana)
            .and_then(|player| player.open_container())
    };
    assert_eq!(open(&server), Some(place));
    act(&mut server, ana, 0);
    assert_eq!(open(&server), None);
}

#[test]
fn a_price_is_taken_from_several_slots_or_not_at_all() {
    let (mut server, ana) = server(
        false,
        &[
            |level, id| {
                let gold = level.item("gold_ingot", 40);
                if let Some(mut player) = level.player(id) {
                    player.set_item(3, gold.clone()).set_item(20, gold);
                }
            },
            |level, id| {
                if let Some(mut player) = level.player(id) {
                    assert_eq!(player.count_item("gold_ingot"), 80);
                    assert!(!player.take_item("gold_ingot", 81));
                    assert!(!player.take_item("no_such_item", 1));
                    assert_eq!(player.count_item("gold_ingot"), 80);
                    assert!(player.take_item("gold_ingot", 50));
                }
            },
        ],
    );
    act(&mut server, ana, 0);
    act(&mut server, ana, 1);
    assert_eq!([3, 20].map(|slot| count(&server, ana, slot)), [0, 30]);
}

#[test]
fn a_click_on_a_player_is_told_once_and_only_from_near() {
    let (mut server, ana) = server(false, &[]);
    let leo = server.join("Leo");
    server.ticks(20);
    let clicks = |server: &mut TestServer| {
        server.messages(ana);
        server.say(ana, "clicked");
        server.messages(ana).pop().unwrap_or_default()
    };
    server.click_player(ana, leo);
    server.click_player(ana, leo);
    let once = format!("{:?}", [(ana, leo)]);
    assert_eq!(clicks(&mut server), once);
    let [x, y, z] = SPAWN;
    for step in 1..=6_u16 {
        server.walk_to(ana, [x + 2.0 * f32::from(step), y, z]);
        server.tick();
    }
    server.ticks(20);
    server.click_player(ana, leo);
    assert_eq!(clicks(&mut server), once);
}

#[test]
fn a_plant_clicked_with_the_same_plant_costs_nothing() {
    const PLACE: [i32; 3] = [2, GROUND + 1, 2];
    let (mut server, ana) = server(
        false,
        &[|level, id| {
            let grass = level.block("short_grass").unwrap_or_default();
            assert_eq!(level.set_block(PLACE, grass), Ok(()));
            let dirt = level.block("dirt").unwrap_or_default();
            assert_eq!(level.set_block([3, GROUND, 2], dirt), Ok(()));
            let grass = level.item("short_grass", 5);
            if let Some(mut player) = level.player(id) {
                player.set_item(0, grass).hold(0);
            }
        }],
    );
    act(&mut server, ana, 0);
    server.click_block(ana, PLACE);
    assert_eq!(count(&server, ana, 0), 5);
    server.click_block(ana, [3, GROUND, 2]);
    assert_eq!(count(&server, ana, 0), 4);
}
