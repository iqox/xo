use std::sync::{Arc, Mutex};

use xo_player::{
    BlockBreak, BlockPlacement, ChatLine, Click, Control, EditError, Module, PlayerId,
    PlayerProfile,
};
use xo_protocol::{
    BASE_WALK_SPEED, DISCONNECT_KICKED, Disconnect, GameMode, GamePacket, INPUT_START_FLYING,
    INPUT_START_JUMPING, INPUT_START_SNEAKING, INPUT_START_SPRINTING, INPUT_STOP_SNEAKING,
    ItemStack, Text,
};
use xo_testing::{GROUND, SPAWN, TestServer};
use xo_world::WorldError;

const FLOOR: [i32; 3] = [2, GROUND, 2];
const ABOVE: [i32; 3] = [2, GROUND + 1, 2];

type Log = Arc<Mutex<Vec<String>>>;

fn server(game_mode: GameMode) -> TestServer {
    match TestServer::new(game_mode) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    }
}

fn take(log: &Log) -> Vec<String> {
    log.lock()
        .map(|mut log| std::mem::take(&mut *log))
        .unwrap_or_default()
}

struct Recorder(Log);

impl Recorder {
    fn note(&self, fact: impl Into<String>) {
        if let Ok(mut log) = self.0.lock() {
            log.push(fact.into());
        }
    }
}

impl Module for Recorder {
    type Player = u32;

    fn started(&mut self, _: &mut Control<'_, Self>) {
        self.note("started");
    }

    fn stopping(&mut self, level: &mut Control<'_, Self>) {
        self.note(format!("stopping with {}", level.players().len()));
    }

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        if let Some(count) = level.data(id) {
            *count += 7;
        }
        self.note("joined");
    }

    fn left(&mut self, level: &mut Control<'_, Self>, id: PlayerId, profile: &PlayerProfile) {
        let kept = level.data(id).copied();
        self.note(format!("left {} {kept:?}", profile.name));
    }

    fn said(&mut self, _: &mut Control<'_, Self>, _: PlayerId, line: &ChatLine) {
        self.note(format!("said {}", line.message));
    }

    fn moved(&mut self, level: &mut Control<'_, Self>, id: PlayerId, from: [f32; 3]) {
        let to = level
            .player(id)
            .map(|player| player.session().map(|session| session.position()));
        self.note(format!(
            "moved {from:?} {:?}",
            to.flatten().unwrap_or_default()
        ));
    }

    fn jumped(&mut self, _: &mut Control<'_, Self>, _: PlayerId) {
        self.note("jumped");
    }

    fn sneaked(&mut self, _: &mut Control<'_, Self>, _: PlayerId, is_sneaking: bool) {
        self.note(format!("sneaked {is_sneaking}"));
    }

    fn sprinted(&mut self, _: &mut Control<'_, Self>, _: PlayerId, is_sprinting: bool) {
        self.note(format!("sprinted {is_sprinting}"));
    }

    fn flew(&mut self, _: &mut Control<'_, Self>, _: PlayerId, is_flying: bool) {
        self.note(format!("flew {is_flying}"));
    }

    fn held(&mut self, _: &mut Control<'_, Self>, _: PlayerId, hotbar_slot: u8) {
        self.note(format!("held {hotbar_slot}"));
    }

    fn changed_mode(&mut self, _: &mut Control<'_, Self>, _: PlayerId, mode: GameMode) {
        self.note(format!("mode {mode:?}"));
    }

    fn clicked(&mut self, _: &mut Control<'_, Self>, _: PlayerId, click: Click) {
        self.note(format!("clicked {:?}", click.block));
    }

    fn broke(&mut self, level: &mut Control<'_, Self>, _: PlayerId, broken: &BlockBreak) {
        let now = level.world().block(broken.position);
        let is_gone = now == level.block("air");
        self.note(format!("broke {:?} gone {is_gone}", broken.positions));
    }

    fn placed(&mut self, level: &mut Control<'_, Self>, _: PlayerId, placed: &BlockPlacement) {
        let is_there = level.world().block(placed.position) == Some(placed.block);
        self.note(format!("placed {:?} there {is_there}", placed.positions));
    }

    fn dropped(&mut self, _: &mut Control<'_, Self>, _: PlayerId, stack: &ItemStack) {
        self.note(format!("dropped {}", stack.count));
    }

    fn picked_up(&mut self, _: &mut Control<'_, Self>, _: PlayerId, stack: &ItemStack) {
        self.note(format!("picked up {}", stack.count));
    }

    fn opened(&mut self, _: &mut Control<'_, Self>, _: PlayerId, position: [i32; 3]) {
        self.note(format!("opened {position:?}"));
    }

    fn closed(&mut self, _: &mut Control<'_, Self>, _: PlayerId, position: [i32; 3]) {
        self.note(format!("closed {position:?}"));
    }
}

fn recorded(game_mode: GameMode) -> (TestServer, PlayerId, Log) {
    let mut server = server(game_mode);
    let log = Log::default();
    assert_eq!(
        server.level_mut().install(Recorder(Arc::clone(&log))),
        Ok(())
    );
    let ana = server.join("Ana");
    assert_eq!(take(&log), ["joined"]);
    (server, ana, log)
}

#[test]
fn movement_and_poses_are_told_once() {
    let (mut server, ana, log) = recorded(GameMode::Creative);
    server.tick();
    assert!(take(&log).is_empty());
    server.walk_to(ana, [0.7, 64.0, 0.5]);
    server.walk_to(ana, [0.9, 64.0, 0.5]);
    server.ticks(3);
    assert_eq!(take(&log), ["moved [0.5, 64.0, 0.5] [0.9, 64.0, 0.5]"]);
    for flag in [
        INPUT_START_JUMPING,
        INPUT_START_SNEAKING,
        INPUT_START_SNEAKING,
        INPUT_STOP_SNEAKING,
        INPUT_START_SPRINTING,
        INPUT_START_FLYING,
        INPUT_START_FLYING,
    ] {
        server.press(ana, flag);
    }
    let expected = [
        "jumped",
        "sneaked true",
        "sneaked false",
        "sprinted true",
        "flew true",
    ];
    assert_eq!(take(&log), expected);
}

#[test]
fn blocks_are_told_when_the_world_has_changed() {
    let (mut server, ana, log) = recorded(GameMode::Creative);
    assert!(server.hold(ana, "wooden_door", 1));
    take(&log);
    server.click_block(ana, FLOOR);
    let expected = [
        "clicked Some([2, 63, 2])",
        "placed [[2, 64, 2], [2, 65, 2]] there true",
    ];
    assert_eq!(take(&log), expected);
    server.break_block(ana, ABOVE);
    assert_eq!(take(&log), ["broke [[2, 64, 2], [2, 65, 2]] gone true"]);
    server.break_block(ana, ABOVE);
    server.break_block(ana, [90, GROUND, 90]);
    assert!(take(&log).is_empty());
}

#[test]
fn a_block_mined_in_survival_is_told_at_the_end() {
    let (mut server, ana, log) = recorded(GameMode::Creative);
    assert!(server.hold(ana, "torch", 1));
    server.click_block(ana, FLOOR);
    server.console("gamemode survival Ana");
    take(&log);
    server.break_block(ana, ABOVE);
    let told = take(&log);
    assert_eq!(told, ["broke [[2, 64, 2]] gone true"]);
}

#[test]
fn a_chest_is_told_when_it_opens_and_when_its_player_leaves() {
    let (mut server, ana, log) = recorded(GameMode::Creative);
    assert!(server.hold(ana, "chest", 1));
    server.click_block(ana, FLOOR);
    server.ticks(5);
    take(&log);
    server.click_block(ana, ABOVE);
    assert_eq!(
        take(&log),
        ["clicked Some([2, 64, 2])", "opened [2, 64, 2]"]
    );
    server.leave(ana);
    assert_eq!(take(&log), ["closed [2, 64, 2]", "left Ana Some(7)"]);
}

#[test]
fn stopping_comes_before_everyone_leaves() {
    let (mut server, _, log) = recorded(GameMode::Creative);
    let mut out = Vec::new();
    let reason = Disconnect::new(DISCONNECT_KICKED, "Closed");
    server.level_mut().start(&mut out);
    server.level_mut().close(&reason, &mut out);
    let expected = ["started", "stopping with 1", "left Ana Some(7)"];
    assert_eq!(take(&log), expected);
}

#[test]
fn items_and_chat_are_told() {
    let (mut server, ana, log) = recorded(GameMode::Survival);
    assert!(server.hold(ana, "stone", 5));
    server.select(ana, 3);
    server.select(ana, 3);
    server.select(ana, 0);
    assert_eq!(take(&log), ["held 3", "held 0"]);
    server.drop_held(ana);
    server.say(ana, "hello");
    server.console("gamemode survival Ana");
    server.console("gamemode adventure Ana");
    assert_eq!(take(&log), ["dropped 1", "said hello", "mode Adventure"]);
    server.ticks(60);
    let item = server.level().dropped_items().iter().next();
    let position = item.map(|(_, item)| item.position());
    server.walk_to(ana, position.unwrap_or(SPAWN));
    take(&log);
    server.ticks(5);
    let told = take(&log);
    let picked = told.iter().filter(|fact| *fact == "picked up 1").count();
    assert_eq!(picked, 1, "{told:?}");
}

type Act = Box<dyn FnMut(&mut Control<'_, Script>, PlayerId) + Send>;

struct Script(Act);

impl Module for Script {
    type Player = u32;

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &ChatLine) {
        (self.0)(level, id);
    }
}

fn scripted(
    game_mode: GameMode,
    act: impl FnMut(&mut Control<'_, Script>, PlayerId) + Send + 'static,
) -> (TestServer, PlayerId) {
    let mut server = server(game_mode);
    assert_eq!(server.level_mut().install(Script(Box::new(act))), Ok(()));
    let ana = server.join("Ana");
    server.packets(ana);
    (server, ana)
}

#[test]
fn a_module_changes_players() {
    let (mut server, ana) = scripted(GameMode::Survival, |level, id| {
        let Some(sword) = level.item("diamond_sword", 1) else {
            return;
        };
        let stone = level.item("minecraft:stone", 200);
        let Some(mut player) = level.player(id) else {
            return;
        };
        assert!(player.teleport([8.5, 64.0, 8.5]));
        assert!(!player.teleport([f32::NAN, 64.0, 0.0]));
        player
            .clear_items()
            .set_game_mode(GameMode::Adventure)
            .allow_flight(true)
            .set_walk_speed(0.2)
            .set_walk_speed(f32::NAN)
            .set_item(4, Some(sword))
            .set_item(900, None)
            .hold(4)
            .tell("Ready");
        if let Some(stone) = stone {
            assert_eq!(player.give(stone), 200);
        }
    });
    assert!(server.hold(ana, "dirt", 9));
    server.packets(ana);
    server.say(ana, "go");
    let Some(session) = server.player(ana) else {
        unreachable!("Ana is playing");
    };
    assert_eq!(session.position(), [8.5, 64.0, 8.5]);
    assert_eq!(session.game_mode(), GameMode::Adventure);
    assert_eq!(session.inventory().held_slot(), 4);
    assert_eq!(session.inventory().held().map(|held| held.count), Some(1));
    let stone = server
        .level()
        .item("stone", 1)
        .map(|stone| stone.network_id);
    let total: u16 = (0..36)
        .filter_map(|slot| session.inventory().slot(slot))
        .filter(|held| Some(held.network_id) == stone)
        .map(|held| held.count)
        .sum();
    assert_eq!(total, 200);
    let packets = server.packets(ana);
    let speeds: Vec<[f32; 2]> = packets
        .iter()
        .filter_map(|packet| match packet {
            GamePacket::UpdateAttributes(update) => {
                let speed = &update.attributes[0];
                Some([speed.value, speed.default])
            }
            _ => None,
        })
        .collect();
    assert_eq!(speeds, [[0.2; 2]]);
    let ability_speeds = packets.iter().filter_map(|packet| match packet {
        GamePacket::UpdateAbilities(update) => Some(update.layers[0].walk_speed),
        _ => None,
    });
    assert!(
        ability_speeds
            .into_iter()
            .all(|speed| speed == BASE_WALK_SPEED)
    );
    let is_told = |packet: &GamePacket| *packet == GamePacket::Text(Text::System("Ready".into()));
    assert!(packets.iter().any(is_told));
    server.press(ana, INPUT_START_FLYING);
    assert_eq!(
        server.player(ana).map(|player| player.is_flying()),
        Some(true)
    );
}

#[test]
fn a_module_changes_the_world() {
    let results: Arc<Mutex<Vec<Result<(), EditError>>>> = Arc::default();
    let kept = Arc::clone(&results);
    let (mut server, ana) = scripted(GameMode::Survival, move |level, _| {
        let chest = level.block("chest").unwrap_or_default();
        let air = level.block("air").unwrap_or_default();
        let item = level.item("apple", 2);
        let made = vec![
            level.set_block(ABOVE, chest),
            level.set_block(FLOOR, air),
            level.set_block([2, 900, 2], air),
            level.set_block([9_000, 64, 2], air),
            level.set_block(FLOOR, u32::MAX),
        ];
        if let Ok(mut results) = kept.lock() {
            *results = made;
        }
        if let Some(item) = item {
            assert!(level.drop_item([5, 70, 5], item));
        }
        level.set_time(13_000);
        level.broadcast("Changed");
    });
    let luis = server.join("Luis");
    server.packets(luis);
    server.say(ana, "go");
    assert_eq!(server.block_at(ABOVE), Some("minecraft:chest"));
    assert_eq!(server.block_at(FLOOR), Some("minecraft:air"));
    assert!(server.level().world().block_data(ABOVE).is_some());
    assert_eq!(server.level().dropped_items().iter().count(), 1);
    assert_eq!(server.level().time(), 13_000);
    server.tick();
    let updates = server.packets(luis);
    let is_update = |packet: &&GamePacket| matches!(packet, GamePacket::UpdateBlock(_));
    assert!(updates.iter().filter(is_update).count() >= 2);
    let results = results.lock().map(|results| results.clone());
    let expected = [
        Ok(()),
        Ok(()),
        Err(EditError::World(WorldError::OutOfBounds([2, 900, 2]))),
        Err(EditError::World(WorldError::NotLoaded([562, 0]))),
        Err(EditError::UnknownBlock(u32::MAX)),
    ];
    assert_eq!(results.unwrap_or_default(), expected);
}

struct Bouncer;

impl Module for Bouncer {
    type Player = ();

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        if let Some(mut player) = level.player(id) {
            player.kick("Not today");
        }
        assert!(level.player(id).is_none());
        level.tell(id, "nobody hears this");
    }
}

#[test]
fn a_kick_inside_a_fact_reaches_the_other_modules() {
    let mut server = server(GameMode::Survival);
    let log = Log::default();
    assert_eq!(server.level_mut().install(Bouncer), Ok(()));
    assert_eq!(
        server.level_mut().install(Recorder(Arc::clone(&log))),
        Ok(())
    );
    let ana = server.join("Ana");
    server.ticks(2);
    let reason = server.kicked(ana).map(|kick| kick.message.clone());
    assert_eq!(reason.as_deref(), Some("Not today"));
    assert_eq!(take(&log), ["joined", "left Ana None"]);
}

#[test]
fn a_module_that_answers_itself_does_not_loop() {
    struct Echo;
    impl Module for Echo {
        type Player = ();

        fn changed_mode(&mut self, level: &mut Control<'_, Self>, id: PlayerId, mode: GameMode) {
            let next = match mode {
                GameMode::Creative => GameMode::Survival,
                _ => GameMode::Creative,
            };
            if let Some(mut player) = level.player(id) {
                player.set_game_mode(next);
            }
        }
    }
    let mut server = server(GameMode::Survival);
    assert_eq!(server.level_mut().install(Echo), Ok(()));
    let ana = server.join("Ana");
    server.console("gamemode creative Ana");
    server.ticks(20);
    assert!(server.player(ana).is_some());
}
