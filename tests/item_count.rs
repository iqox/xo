use std::sync::Arc;

use xo_player::{ChatLine, Combat, Control, Module, PlayerId, PlayerProfile};
use xo_protocol::{
    CONTAINER_CURSOR, CONTAINER_HOTBAR, CONTAINER_INVENTORY, CONTAINER_LEVEL_ENTITY,
    ContainerClose, GameMode, GamePacket, ItemInstance, Skin, SlotRef, StackAction, StackOutcome,
    StackRequest,
};
use xo_testing::TestServer;

const CHEST: [i32; 3] = [2, 64, 0];
const PLAYERS: [&str; 2] = ["Ana", "Luis"];
const WORLDS: [&str; 2] = ["main", "arena"];
const PLAYER_SLOTS: u32 = 36;
const STACK: u16 = 64;

struct Life {
    gives: bool,
    has_chest: bool,
}

impl Module for Life {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(Combat::default());
    }

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        if !self.has_chest {
            let chest = level.block("chest").unwrap();
            self.has_chest = level.set_block(CHEST, chest).is_ok();
        }
    }

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        let diamonds = level.item("diamond", STACK);
        let Some(mut player) = level.player(id) else {
            return;
        };
        match line.message.as_str() {
            "fill" if self.gives => {
                for _ in 0..PLAYER_SLOTS {
                    player.give(diamonds.clone().unwrap());
                }
            }
            "die" => {
                player.kill();
            }
            world => {
                player.send_to(world);
            }
        }
    }
}

fn profile(who: usize) -> PlayerProfile {
    PlayerProfile {
        name: PLAYERS[who].to_owned(),
        uuid: [u8::try_from(who).unwrap() + 1; 16],
        xuid: String::new(),
        play_fab_id: String::new(),
        skin: Arc::new(Skin::default()),
    }
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u32) -> u8 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        u8::try_from((self.0 >> 24) % u64::from(sides)).unwrap()
    }
}

struct Hands {
    chest: Vec<i32>,
    window: Option<u8>,
    accepted: u32,
}

fn session(server: &TestServer, id: PlayerId) -> Option<&xo_player::PlaySession> {
    let world = server.whereabouts(id)?;
    level(server, world).player(id)
}

fn level<'a>(server: &'a TestServer, world: &str) -> &'a xo_player::Level {
    if world == "main" {
        server.level()
    } else {
        server.world(world).unwrap()
    }
}

fn read(server: &mut TestServer, id: PlayerId, hands: &mut Hands) {
    for packet in server.packets(id) {
        match packet {
            GamePacket::ContainerOpen(open) => hands.window = Some(open.window),
            GamePacket::ContainerClose(_) => hands.window = None,
            GamePacket::InventoryContent(content)
                if Some(content.window) == hands.window.map(u32::from) =>
            {
                hands.chest = content.items.iter().map(|item| item.stack_id).collect();
            }
            GamePacket::InventorySlot(update)
                if Some(update.window) == hands.window.map(u32::from) =>
            {
                let slot = usize::try_from(update.slot).unwrap();
                hands.chest[slot] = update.item.stack_id;
            }
            GamePacket::ItemStackResponse(responses) => {
                for response in responses {
                    let StackOutcome::Accepted(containers) = response.outcome else {
                        continue;
                    };
                    hands.accepted += 1;
                    for changed in containers {
                        if changed.container == CONTAINER_LEVEL_ENTITY {
                            for info in changed.slots {
                                hands.chest[usize::from(info.slot)] = info.stack_id;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn pick(server: &TestServer, id: PlayerId, hands: &Hands, dice: &mut Dice) -> SlotRef {
    let inventory = session(server, id).map(|session| session.inventory());
    let instances = inventory.map_or_else(Vec::new, |inventory| inventory.instances());
    let (container, slot, stack_id) = match dice.roll(4) {
        0 => {
            let cursor =
                inventory.map_or_else(ItemInstance::empty, |found| found.cursor_instance());
            (CONTAINER_CURSOR, 0, cursor.stack_id)
        }
        1 if !hands.chest.is_empty() => {
            let slot = dice.roll(6);
            (CONTAINER_LEVEL_ENTITY, slot, hands.chest[usize::from(slot)])
        }
        _ => {
            let slot = dice.roll(PLAYER_SLOTS);
            let stack_id = instances
                .get(usize::from(slot))
                .map_or(0, |item| item.stack_id);
            let container = if slot < 9 {
                CONTAINER_HOTBAR
            } else {
                CONTAINER_INVENTORY
            };
            (container, slot, stack_id)
        }
    };
    SlotRef {
        container,
        dynamic_id: None,
        slot,
        stack_id,
    }
}

fn total(server: &TestServer, ids: &[PlayerId]) -> u32 {
    let mut total = 0;
    for world in WORLDS {
        let level = level(server, world);
        total += level
            .dropped_items()
            .iter()
            .map(|(_, item)| u32::from(item.stack().count))
            .sum::<u32>();
        let chest = level.world().block_data(CHEST);
        let stored = chest.and_then(|chest| chest.get("Items")?.as_list());
        let counts = stored.unwrap_or_default().iter();
        total += counts
            .filter_map(|item| item.get("Count")?.as_i8())
            .map(|count| u32::from(count.unsigned_abs()))
            .sum::<u32>();
    }
    for id in ids {
        let items = session(server, *id).unwrap().inventory().items();
        let slots = items.slots.iter().chain(&items.armour);
        let stacks = slots.chain([&items.offhand, &items.cursor]).flatten();
        total += stacks.map(|stack| u32::from(stack.count)).sum::<u32>();
    }
    total
}

fn play(seed: u64, steps: u32) -> [u32; 3] {
    let mut dice = Dice(seed);
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    server
        .level_mut()
        .install(Life {
            gives: true,
            has_chest: false,
        })
        .unwrap();
    let arena = |level: &mut xo_player::Level| {
        level.install(Life {
            gives: false,
            has_chest: false,
        })
    };
    server
        .add_world_with("arena", GameMode::Survival, arena)
        .unwrap();
    server.start();
    let mut ids = [0, 1].map(|who| server.join_as(profile(who)));
    let mut hands = PLAYERS.map(|_| Hands {
        chest: Vec::new(),
        window: None,
        accepted: 0,
    });
    for id in ids {
        server.say(id, "fill");
    }
    for world in ["arena", "main"] {
        server.say(ids[0], world);
        server.ticks(3);
        assert!(level(&server, world).world().block_data(CHEST).is_some());
    }
    let expected = 2 * PLAYER_SLOTS * u32::from(STACK);
    let mut deaths = 0;
    let mut travels = 0;
    for step in 0..steps {
        let who = usize::from(dice.roll(2));
        let id = ids[who];
        read(&mut server, id, &mut hands[who]);
        match dice.roll(40) {
            0 => {
                server.say(id, "die");
                deaths += 1;
            }
            1..=3 => server.respawn(id),
            4 => {
                let world = WORLDS[usize::from(dice.roll(2))];
                let before = server.whereabouts(id).map(str::to_owned);
                server.say(id, world);
                server.ticks(3);
                travels += u32::from(server.whereabouts(id) != before.as_deref());
            }
            5 => {
                server.leave(id);
                ids[who] = server.join_as(profile(who));
                hands[who].window = None;
                hands[who].chest.clear();
            }
            6..=8 => server.drop_held(id),
            9 => {
                if let Some(window) = hands[who].window {
                    let close = ContainerClose {
                        window,
                        container_type: 0,
                        server_side: false,
                    };
                    server.send(id, GamePacket::ContainerClose(close));
                }
            }
            10..=14 => {
                server.click_block(id, CHEST);
                server.tick();
            }
            15..=20 => server.tick(),
            action => {
                let source = pick(&server, id, &hands[who], &mut dice);
                let destination = pick(&server, id, &hands[who], &mut dice);
                let count = dice.roll(u32::from(STACK)) + 1;
                let action = match action {
                    21 => StackAction::Swap {
                        source,
                        destination,
                    },
                    22 => StackAction::Drop { count, source },
                    23..=27 => StackAction::Take {
                        count: 64,
                        source,
                        destination,
                    },
                    _ => StackAction::Take {
                        count,
                        source,
                        destination,
                    },
                };
                let request = StackRequest {
                    id: -1 - 2 * i32::try_from(step).unwrap(),
                    actions: vec![action],
                };
                server.send(id, GamePacket::ItemStackRequest(vec![request]));
            }
        }
        assert_eq!(total(&server, &ids), expected, "seed {seed}, step {step}");
    }
    [hands[0].accepted + hands[1].accepted, deaths, travels]
}

#[test]
fn items_never_appear_or_vanish_whatever_players_do() {
    let mut totals = [0; 3];
    for seed in 1..=12 {
        let counts = play(seed * 0x9e37_79b9, 2_500);
        for (total, count) in totals.iter_mut().zip(counts) {
            *total += count;
        }
    }
    assert!(totals[0] > 500, "too few accepted requests: {totals:?}");
    assert!(totals[1] > 100, "too few deaths: {totals:?}");
    assert!(totals[2] > 100, "too few travels: {totals:?}");
}
