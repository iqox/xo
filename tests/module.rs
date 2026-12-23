use std::sync::{Arc, Mutex};

use xo_player::{
    BlockBreak, BlockPlacement, ChatLine, Decision, JournalEntry, Module, PlayerProfile,
    PlayerView, Terrain,
};
use xo_protocol::{GameMode, ItemStack, StackRequest};
use xo_testing::{GROUND, TestServer};

const FLOOR: [i32; 3] = [2, GROUND, 2];
const ABOVE: [i32; 3] = [2, GROUND + 1, 2];

fn server(game_mode: GameMode) -> TestServer {
    match TestServer::new(game_mode) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    }
}

type View<'a> = PlayerView<'a, u32>;

#[derive(Default)]
struct Guard {
    refused: Vec<&'static str>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Guard {
    fn refusing(refused: &[&'static str]) -> (Self, Arc<Mutex<Vec<String>>>) {
        let asked = Arc::default();
        let guard = Self {
            refused: refused.to_vec(),
            asked: Arc::clone(&asked),
        };
        (guard, asked)
    }

    fn decide(&self, what: &'static str, detail: String) -> Decision {
        if let Ok(mut asked) = self.asked.lock() {
            asked.push(format!("{what} {detail}").trim().to_owned());
        }
        Decision::allow_if(!self.refused.contains(&what), format!("no {what}"))
    }
}

fn take(asked: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    asked
        .lock()
        .map(|mut asked| std::mem::take(&mut *asked))
        .unwrap_or_default()
}

impl Module for Guard {
    type Player = u32;

    fn may_join(&mut self, profile: &PlayerProfile) -> Decision {
        self.decide("join", profile.name.clone())
    }

    fn may_say(&mut self, player: &mut View<'_>, line: &mut ChatLine) -> Decision {
        *player.data += 1;
        line.name = format!("[{}] {}", player.data, line.name);
        self.decide("say", line.message.clone())
    }

    fn may_run(&mut self, _: &mut View<'_>, line: &str) -> Decision {
        self.decide("run", line.to_owned())
    }

    fn may_break(
        &mut self,
        _: &mut View<'_>,
        _: &Terrain<'_>,
        broken: &mut BlockBreak,
    ) -> Decision {
        self.decide("break", format!("{:?}", broken.positions))
    }

    fn may_place(
        &mut self,
        _: &mut View<'_>,
        _: &Terrain<'_>,
        placed: &BlockPlacement,
    ) -> Decision {
        self.decide("place", format!("{:?}", placed.positions))
    }

    fn may_use(&mut self, _: &mut View<'_>, _: &Terrain<'_>, position: [i32; 3]) -> Decision {
        self.decide("use", format!("{position:?}"))
    }

    fn may_drop(&mut self, _: &mut View<'_>, stack: &ItemStack) -> Decision {
        self.decide("drop", stack.count.to_string())
    }

    fn may_pick_up(&mut self, _: &mut View<'_>, stack: &ItemStack) -> Decision {
        self.decide("pick up", stack.count.to_string())
    }

    fn may_move_items(&mut self, _: &mut View<'_>, request: &StackRequest) -> Decision {
        self.decide("move", request.actions.len().to_string())
    }
}

#[test]
fn breaking_and_placing_ask_before_the_world_changes() {
    let mut server = server(GameMode::Creative);
    let (guard, asked) = Guard::refusing(&["break", "place"]);
    assert_eq!(server.level_mut().install(guard), Ok(()));
    let ana = server.join("Ana");
    assert!(server.hold(ana, "stone", 1));
    server.packets(ana);
    take(&asked);

    server.break_block(ana, FLOOR);
    assert_eq!(server.block_at(FLOOR), Some("minecraft:stone"));
    assert_eq!(take(&asked), ["break [[2, 63, 2]]"]);
    assert_eq!(server.messages(ana), ["no break"]);

    server.click_block(ana, FLOOR);
    assert_eq!(server.block_at(ABOVE), Some("minecraft:air"));
    assert_eq!(take(&asked), ["place [[2, 64, 2]]"]);
    assert!(server.messages(ana).is_empty());
}

#[test]
fn impossible_actions_are_never_asked() {
    let mut server = server(GameMode::Adventure);
    let (guard, asked) = Guard::refusing(&[]);
    assert_eq!(server.level_mut().install(guard), Ok(()));
    let ana = server.join("Ana");
    server.hold(ana, "stone", 1);
    take(&asked);
    server.break_block(ana, FLOOR);
    server.click_block(ana, FLOOR);
    server.console("gamemode creative Ana");
    server.break_block(ana, [40, GROUND, 40]);
    server.break_block(ana, [2, 90, 2]);
    assert!(take(&asked).is_empty());
}

#[test]
fn both_halves_of_a_door_are_asked_for_together() {
    let mut server = server(GameMode::Creative);
    let (guard, asked) = Guard::refusing(&["break"]);
    assert_eq!(server.level_mut().install(guard), Ok(()));
    let ana = server.join("Ana");
    assert!(server.hold(ana, "wooden_door", 1));
    take(&asked);
    server.click_block(ana, FLOOR);
    assert_eq!(take(&asked), ["place [[2, 64, 2], [2, 65, 2]]"]);
    server.break_block(ana, [2, 65, 2]);
    assert_eq!(take(&asked), ["break [[2, 65, 2], [2, 64, 2]]"]);
    server.break_block(ana, ABOVE);
    assert_eq!(take(&asked), ["break [[2, 64, 2], [2, 65, 2]]"]);
    assert_eq!(server.block_at(ABOVE), Some("minecraft:wooden_door"));
    assert_eq!(server.block_at([2, 65, 2]), Some("minecraft:wooden_door"));
}

#[test]
fn a_refused_use_opens_nothing() {
    let mut server = server(GameMode::Creative);
    let (guard, asked) = Guard::refusing(&["use"]);
    assert_eq!(server.level_mut().install(guard), Ok(()));
    let ana = server.join("Ana");
    assert!(server.hold(ana, "chest", 1));
    server.click_block(ana, FLOOR);
    take(&asked);
    server.ticks(3);
    server.click_block(ana, ABOVE);
    assert_eq!(take(&asked), ["use [2, 64, 2]"]);
    assert_eq!(
        server
            .player(ana)
            .and_then(|player| player.open_container()),
        None
    );
}

#[test]
fn a_refused_drop_keeps_the_item() {
    let mut server = server(GameMode::Survival);
    let (guard, asked) = Guard::refusing(&["drop"]);
    assert_eq!(server.level_mut().install(guard), Ok(()));
    let ana = server.join("Ana");
    assert!(server.hold(ana, "stone", 5));
    take(&asked);
    server.drop_held(ana);
    assert_eq!(take(&asked), ["drop 1"]);
    assert_eq!(server.level().dropped_items().iter().count(), 0);
    let held = server
        .player(ana)
        .and_then(|player| player.inventory().held());
    assert_eq!(held.map(|held| held.count), Some(5));
}

#[test]
fn a_refused_pick_up_leaves_the_item_on_the_ground() {
    let mut server = server(GameMode::Survival);
    let (guard, asked) = Guard::refusing(&["pick up"]);
    assert_eq!(server.level_mut().install(guard), Ok(()));
    let ana = server.join("Ana");
    assert!(server.hold(ana, "stone", 5));
    server.drop_held(ana);
    server.ticks(60);
    let item = server.level().dropped_items().iter().next();
    let Some(position) = item.map(|(_, item)| item.position()) else {
        unreachable!("the item was dropped");
    };
    server.walk_to(ana, position);
    take(&asked);
    server.packets(ana);
    server.ticks(60);
    let asked = take(&asked);
    assert!(asked.len() > 5 && asked.iter().all(|asked| asked == "pick up 1"));
    assert_eq!(server.level().dropped_items().iter().count(), 1);
    assert!(server.messages(ana).len() <= 4);
}

#[test]
fn chat_can_be_changed_or_refused_and_players_keep_their_own_data() {
    let mut server = server(GameMode::Survival);
    assert_eq!(server.level_mut().install(Guard::refusing(&[]).0), Ok(()));
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.packets(luis);
    server.say(ana, "one");
    server.say(ana, "two");
    server.say(luis, "three");
    let expected = ["<[1] Ana> one", "<[2] Ana> two", "<[1] Luis> three"];
    assert_eq!(server.messages(luis), expected);
}

#[test]
fn commands_and_joining_can_be_refused() {
    let mut server = server(GameMode::Survival);
    assert_eq!(
        server.level_mut().install(Guard::refusing(&["run"]).0),
        Ok(())
    );
    let ana = server.join("Ana");
    assert_eq!(server.run(ana, "/list"), ["no run"]);

    assert_eq!(
        server.level_mut().install(Guard::refusing(&["join"]).0),
        Ok(())
    );
    let luis = server.join("Luis");
    let reason = server.kicked(luis).map(|kick| kick.message.clone());
    assert_eq!(reason.as_deref(), Some("no join"));
    assert!(server.player(luis).is_none());
}

#[test]
fn the_first_refusal_wins_and_later_modules_are_not_asked() {
    let mut server = server(GameMode::Creative);
    let (first, first_asked) = Guard::refusing(&["break"]);
    let (second, second_asked) = Guard::refusing(&[]);
    assert_eq!(server.level_mut().install(first), Ok(()));
    assert_eq!(server.level_mut().install(second), Ok(()));
    let ana = server.join("Ana");
    take(&first_asked);
    take(&second_asked);
    server.break_block(ana, FLOOR);
    assert_eq!(take(&first_asked).len(), 1);
    assert!(take(&second_asked).is_empty());
}

struct Gift;

impl Module for Gift {
    type Player = ();

    fn may_break(
        &mut self,
        _: &mut PlayerView<'_, ()>,
        _: &Terrain<'_>,
        broken: &mut BlockBreak,
    ) -> Decision {
        for stack in &mut broken.drops {
            stack.count = 3;
        }
        Decision::Allow
    }
}

#[test]
fn drops_can_be_changed() {
    let mut server = server(GameMode::Survival);
    assert_eq!(server.level_mut().install(Gift), Ok(()));
    let ana = server.join("Ana");
    server.console("gamemode creative Ana");
    assert!(server.hold(ana, "torch", 1));
    server.click_block(ana, FLOOR);
    assert_eq!(server.block_at(ABOVE), Some("minecraft:torch"));
    server.console("gamemode survival Ana");
    server.break_block(ana, ABOVE);
    assert_eq!(server.block_at(ABOVE), Some("minecraft:air"));
    let counts: Vec<u16> = server
        .level()
        .dropped_items()
        .iter()
        .map(|(_, item)| item.stack().count)
        .collect();
    assert_eq!(counts, [3]);
}

struct Broken;

impl Module for Broken {
    type Player = ();

    fn may_break(
        &mut self,
        _: &mut PlayerView<'_, ()>,
        _: &Terrain<'_>,
        broken: &mut BlockBreak,
    ) -> Decision {
        let missing = broken.positions.len();
        let _ = broken.positions[missing];
        Decision::Allow
    }
}

#[test]
fn a_module_that_panics_refuses_and_stops_the_server() {
    let mut server = server(GameMode::Creative);
    assert_eq!(server.level_mut().install(Broken), Ok(()));
    let ana = server.join("Ana");
    assert!(!server.level_mut().take_stop());
    server.break_block(ana, FLOOR);
    server.break_block(ana, FLOOR);
    assert_eq!(server.block_at(FLOOR), Some("minecraft:stone"));
    assert!(server.level_mut().take_stop());
    let failures: Vec<JournalEntry> = server.level_mut().take_journal();
    let name = "module::Broken";
    assert_eq!(failures, [JournalEntry::ModuleFailed { name }]);
    assert_eq!(server.level().len(), 1);
}
