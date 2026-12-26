use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use xo_command::CommandSet;
use xo_config::AccessList;
use xo_player::{
    CHAT_BURST, COMMAND_BURST, JournalEntry, Level, LevelEvent, LevelSettings, LoadedPlayer,
    MAX_CHAT_CHARACTERS, PlayerId, PlayerProfile, PlayerRecord, Zone, vanilla_commands,
};
use xo_protocol::{
    ABILITY_BUILD, ABILITY_FLYING, ABILITY_INSTANT_BUILD, ABILITY_MAY_FLY, ABILITY_NO_CLIP,
    ABILITY_OPERATOR_COMMANDS, AuthoredText, CommandOrigin, CommandParameterType, CommandRequest,
    DISCONNECT_KICKED, Disconnect, GameMode, GamePacket, INPUT_STOP_FLYING, PLAYER_EYE_HEIGHT,
    PackResponse, PlayerAuthInput, RequestChunkRadius, ResourcePackClientResponse,
    SetLocalPlayerAsInitialised, SetTitle, Skin, SpawnCatalog, Text,
};
use xo_world::World;

static CATALOG: LazyLock<SpawnCatalog> = LazyLock::new(|| match xo_vanilla::load() {
    Ok(catalog) => catalog,
    Err(err) => unreachable!("{err}"),
});

const ANA: PlayerId = 1;
const LUIS: PlayerId = 2;
const HOME: [f32; 3] = [0.5, 64.0, 0.5];

fn commands() -> CommandSet {
    match vanilla_commands() {
        Ok(commands) => commands,
        Err(err) => unreachable!("{err}"),
    }
}

struct Server {
    level: Level,
    sent: BTreeMap<PlayerId, Vec<GamePacket>>,
    kicked: Vec<(PlayerId, Disconnect)>,
}

impl Server {
    fn new(game_mode: GameMode) -> Self {
        let settings = LevelSettings {
            game_mode,
            position: HOME,
            world_name: String::new(),
            time: 1_000,
            daylight_cycle: false,
            max_chunk_radius: 4,
            max_players: 8,
        };
        let block = |name| CATALOG.blocks.default_state(name).unwrap_or_default();
        let air = block("minecraft:air");
        let mut layers = vec![air; 127];
        layers.push(block("minecraft:stone"));
        let mut level = Level::new(World::flat(air, &layers), CATALOG.clone(), settings);
        level.set_commands(commands());
        level.set_access(AccessList {
            operators: BTreeMap::from([("1".to_owned(), "Ana".to_owned())]),
            ..AccessList::default()
        });
        Self {
            level,
            sent: BTreeMap::new(),
            kicked: Vec::new(),
        }
    }

    fn playing(game_mode: GameMode) -> Self {
        let mut server = Self::new(game_mode);
        server.spawn(ANA, "Ana", LoadedPlayer::New);
        server.spawn(LUIS, "Luis Dos", LoadedPlayer::New);
        server.tick();
        server.sent.clear();
        server
    }

    fn collect(&mut self, out: Vec<(PlayerId, LevelEvent)>) {
        for (id, event) in out {
            match event {
                LevelEvent::Packets(packets) => self.sent.entry(id).or_default().extend(packets),
                LevelEvent::Kick(reason) => self.kicked.push((id, reason)),
                LevelEvent::Spawned => {}
            }
        }
    }

    fn load_columns(&mut self) {
        loop {
            let requests = self.level.take_column_requests();
            if requests.is_empty() {
                return;
            }
            let mut out = Vec::new();
            for position in requests {
                let column = self.level.world().generate(position);
                self.level.load(position, column, &mut out);
            }
            self.collect(out);
        }
    }

    fn handle(&mut self, id: PlayerId, packet: GamePacket) {
        let mut out = Vec::new();
        self.level.handle(id, packet, &mut out);
        self.collect(out);
        self.load_columns();
    }

    fn tick(&mut self) {
        let mut out = Vec::new();
        self.level.tick(&mut out);
        self.collect(out);
        self.load_columns();
    }

    fn spawn(&mut self, id: PlayerId, name: &str, loaded: LoadedPlayer) {
        let profile = PlayerProfile {
            name: name.to_owned(),
            uuid: [id as u8; 16],
            xuid: id.to_string(),
            play_fab_id: String::new(),
            skin: Arc::new(Skin::default()),
        };
        let mut out = Vec::new();
        self.level.join(id, profile, &mut out);
        for (id, _) in self.level.take_player_requests() {
            self.level.load_player(id, loaded.clone(), &mut out);
        }
        self.collect(out);
        for response in [PackResponse::HaveAllPacks, PackResponse::Completed] {
            let response = ResourcePackClientResponse { response };
            self.handle(id, GamePacket::ResourcePackClientResponse(response));
        }
        let radius = RequestChunkRadius {
            radius: 2,
            max_radius: 2,
        };
        self.handle(id, GamePacket::RequestChunkRadius(radius));
        let initialised = SetLocalPlayerAsInitialised { runtime_id: id };
        self.handle(id, GamePacket::SetLocalPlayerAsInitialised(initialised));
    }

    fn input(&mut self, id: PlayerId, [x, y, z]: [f32; 3], flags: u128) {
        let input = PlayerAuthInput {
            flags,
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            position: [x, y + PLAYER_EYE_HEIGHT, z],
            tick: 1,
            use_item: None,
            stack_request: None,
            block_actions: Vec::new(),
        };
        self.handle(id, GamePacket::PlayerAuthInput(Box::new(input)));
    }

    fn run(&mut self, id: PlayerId, line: &str) -> Vec<(bool, String)> {
        let request = CommandRequest {
            line: line.to_owned(),
            origin: origin(),
            is_internal: false,
        };
        self.handle(id, GamePacket::CommandRequest(Box::new(request)));
        let sent = self.sent.entry(id).or_default();
        let answers = sent.extract_if(.., |packet| matches!(packet, GamePacket::CommandOutput(_)));
        let mut lines = Vec::new();
        for answer in answers {
            if let GamePacket::CommandOutput(output) = answer {
                assert_eq!(output.origin, origin());
                lines.extend(output.messages.into_iter().map(|message| {
                    let mut text = message.text;
                    for parameter in message.parameters {
                        text.push('|');
                        text.push_str(&parameter);
                    }
                    (message.is_success, text)
                }));
            }
        }
        lines
    }

    fn console(&mut self, line: &str) -> Vec<String> {
        let mut out = Vec::new();
        let replies = self.level.run_console(line, &mut out);
        self.collect(out);
        replies.iter().map(|reply| reply.in_english()).collect()
    }

    fn take(&mut self, id: PlayerId) -> Vec<GamePacket> {
        self.sent.remove(&id).unwrap_or_default()
    }

    fn texts(&mut self, id: PlayerId) -> Vec<Text> {
        let texts = self.take(id).into_iter().filter_map(|packet| match packet {
            GamePacket::Text(text) => Some(text),
            _ => None,
        });
        texts.collect()
    }

    fn mode(&self, id: PlayerId) -> Option<GameMode> {
        self.level.player(id).map(|session| session.game_mode())
    }

    fn count(&self, id: PlayerId, name: &str) -> u16 {
        let name = format!("minecraft:{name}");
        let entry = CATALOG.items.iter().find(|entry| entry.name == name);
        let network_id = entry.map_or(0, |entry| i32::from(entry.runtime_id));
        let Some(player) = self.level.player(id) else {
            return 0;
        };
        let slots = (0..36).filter_map(|slot| player.inventory().slot(slot));
        slots
            .filter(|stack| stack.network_id == network_id)
            .map(|stack| stack.count)
            .sum()
    }
}

fn changed_operators(server: &mut Server) -> Option<BTreeMap<String, String>> {
    let changed = server.level.take_changed_access();
    changed.map(|access| access.operators)
}

fn origin() -> CommandOrigin {
    CommandOrigin {
        kind: "player".to_owned(),
        uuid: [7; 16],
        request_id: "r".to_owned(),
        player_id: 0,
    }
}

fn done(text: &str) -> Vec<(bool, String)> {
    vec![(true, text.to_owned())]
}

fn failed(text: &str) -> Vec<(bool, String)> {
    vec![(false, text.to_owned())]
}

fn translated(key: &'static str, parameters: &[&str]) -> Text {
    Text::Translation {
        key,
        parameters: parameters.iter().map(|text| (*text).to_owned()).collect(),
    }
}

fn abilities(packets: &[GamePacket]) -> Option<(u32, u8)> {
    packets.iter().rev().find_map(|packet| match packet {
        GamePacket::UpdateAbilities(update) => {
            Some((update.layers[0].values, update.player_permissions))
        }
        _ => None,
    })
}

fn listed(packets: &[GamePacket]) -> Vec<&str> {
    let list = packets.iter().rev().find_map(|packet| match packet {
        GamePacket::AvailableCommands(commands) => Some(commands),
        _ => None,
    });
    let names = list.into_iter().flatten();
    names.map(|command| command.name.as_str()).collect()
}

#[test]
fn only_operators_may_use_and_see_their_commands() {
    let mut server = Server::new(GameMode::Survival);
    server.spawn(ANA, "Ana", LoadedPlayer::New);
    server.spawn(LUIS, "Luis Dos", LoadedPlayer::New);
    let (ana, luis) = (server.take(ANA), server.take(LUIS));
    assert_eq!(listed(&luis), ["list", "ping", "tell"]);
    assert_eq!(listed(&ana).len(), 30);
    let operator = |packets| {
        abilities(packets).map(|(values, level)| (values & ABILITY_OPERATOR_COMMANDS != 0, level))
    };
    assert_eq!(operator(&ana), Some((true, 2)));
    assert_eq!(operator(&luis), Some((false, 1)));
    for line in [
        "/gamemode creative",
        "/stop",
        "/op @s",
        "/give @s stone",
        "/nope",
    ] {
        let name = line[1..].split(' ').next().unwrap_or_default();
        let unknown = format!("%commands.generic.unknown|{name}");
        assert_eq!(server.run(LUIS, line), failed(&unknown));
    }
    assert!(!server.level.take_stop());
    assert_eq!(server.mode(LUIS), Some(GameMode::Survival));
    assert_eq!(server.level.take_journal(), []);
}

#[test]
fn items_are_completed_without_their_namespace() {
    let mut server = Server::new(GameMode::Survival);
    server.spawn(ANA, "Ana", LoadedPlayer::New);
    let packets = server.take(ANA);
    let commands = packets.iter().find_map(|packet| match packet {
        GamePacket::AvailableCommands(commands) => Some(commands),
        _ => None,
    });
    let give = commands
        .into_iter()
        .flatten()
        .find(|command| command.name == "give");
    let Some(CommandParameterType::Suggested { values, .. }) =
        give.map(|command| &command.overloads[0][1].kind)
    else {
        unreachable!("give must complete its items");
    };
    assert!(values.len() > 1_000);
    assert!(values.iter().any(|name| name == "diamond_sword"));
    assert!(values.iter().all(|name| !name.starts_with("minecraft:")));
}

#[test]
fn a_game_mode_changes_what_the_player_can_do() {
    let mut server = Server::playing(GameMode::Survival);
    let own = |mode| done(&format!("%commands.gamemode.success.self|{mode}"));
    assert_eq!(server.run(ANA, "/gamemode c"), own("Creative"));
    let packets = server.take(ANA);
    assert!(packets.contains(&GamePacket::SetPlayerGameType(GameMode::Creative)));
    let flags = abilities(&packets).map(|(values, _)| values).unwrap_or(0);
    assert_ne!(flags & ABILITY_INSTANT_BUILD, 0);
    assert_eq!(server.run(ANA, "/gamemode spectator"), own("Spectator"));
    let flags = abilities(&server.take(ANA)).map(|(values, _)| values);
    let flags = flags.unwrap_or(0);
    let expected = ABILITY_MAY_FLY | ABILITY_FLYING | ABILITY_NO_CLIP;
    assert_eq!(flags & expected, expected);
    assert_eq!(flags & (ABILITY_BUILD | ABILITY_INSTANT_BUILD), 0);
    server.input(ANA, HOME, 1 << INPUT_STOP_FLYING);
    let flying = |server: &Server| server.level.player(ANA).map(|player| player.is_flying());
    assert_eq!(flying(&server), Some(true));
    assert!(abilities(&server.take(ANA)).is_some());
    assert_eq!(server.run(ANA, "/gamemode survival"), own("Survival"));
    assert_eq!(flying(&server), Some(false));
}

#[test]
fn spectators_are_not_seen() {
    let mut server = Server::playing(GameMode::Survival);
    assert!(server.level.sees(LUIS, ANA) && server.level.sees(ANA, LUIS));
    server.run(ANA, "/gamemode spectator");
    server.tick();
    assert!(!server.level.sees(LUIS, ANA) && server.level.sees(ANA, LUIS));
    server.run(ANA, "/gamemode survival");
    server.tick();
    assert!(server.level.sees(LUIS, ANA));
}

#[test]
fn the_game_mode_is_kept_only_when_it_is_not_the_usual_one() {
    let mut server = Server::playing(GameMode::Survival);
    let line = "/gamemode creative \"luis dos\"";
    assert_eq!(
        server.run(ANA, line),
        done("%commands.gamemode.success.other|Creative|Luis Dos")
    );
    assert_eq!(
        server.texts(LUIS),
        [translated("%gameMode.changed", &["Creative"])]
    );
    let record = |server: &Server| -> PlayerRecord {
        let player = server.level.player(LUIS);
        player.map(|player| player.record()).unwrap_or_default()
    };
    let kept = record(&server);
    assert_eq!(kept.game_mode, Some(GameMode::Creative));
    let bytes = kept.to_disk(&CATALOG).unwrap_or_default();
    let stored = PlayerRecord::from_disk(&bytes, &CATALOG);
    assert_eq!(
        stored.map(|stored| stored.game_mode),
        Ok(Some(GameMode::Creative))
    );
    let mut later = Server::new(GameMode::Survival);
    later.spawn(LUIS, "Luis Dos", LoadedPlayer::Saved(Box::new(kept)));
    assert_eq!(later.mode(LUIS), Some(GameMode::Creative));
    let started = later
        .take(LUIS)
        .into_iter()
        .find_map(|packet| match packet {
            GamePacket::StartGame(start) => Some(start.player_game_mode),
            _ => None,
        });
    assert_eq!(started, Some(GameMode::Creative));
    server.run(ANA, "/gamemode survival \"Luis Dos\"");
    assert_eq!(record(&server).game_mode, None);
}

#[test]
fn gives_items_and_drops_what_does_not_fit() {
    let mut server = Server::playing(GameMode::Survival);
    assert_eq!(
        server.run(ANA, "/give @s minecraft:stone 100"),
        done("%commands.give.success|stone|100|Ana")
    );
    assert_eq!(server.count(ANA, "stone"), 100);
    assert_eq!(
        server.run(ANA, "/give @a diamond_sword"),
        vec![
            (
                true,
                "%commands.give.success|diamond_sword|1|Ana".to_owned()
            ),
            (
                true,
                "%commands.give.success|diamond_sword|1|Luis Dos".to_owned()
            ),
        ]
    );
    server.tick();
    let resent = |packet: &GamePacket| matches!(packet, GamePacket::InventoryContent(_));
    assert!(server.take(LUIS).iter().any(resent));
    server.run(ANA, "/give @s diamond_sword 40");
    assert_eq!(server.count(ANA, "diamond_sword"), 34);
    assert_eq!(server.level.dropped_items().iter().count(), 7);
    assert_eq!(
        server.run(ANA, "/give @s nothing"),
        failed("There is no such item with name nothing")
    );
    assert_eq!(
        server.run(ANA, "/give @s stone 2305"),
        failed("%commands.generic.num.tooBig|2305|2304")
    );
}

#[test]
fn teleports_and_waits_for_the_client_to_arrive() {
    let mut server = Server::playing(GameMode::Survival);
    let position = |server: &Server, id| server.level.player(id).map(|player| player.position());
    assert_eq!(
        server.run(ANA, "/tp 100 70 -200.25"),
        done("%commands.tp.success.coordinates|Ana|100.50|70.00|-200.25")
    );
    let there = [100.5, 70.0, -200.25];
    assert_eq!(position(&server, ANA), Some(there));
    let moved = server
        .take(ANA)
        .into_iter()
        .find_map(|packet| match packet {
            GamePacket::MovePlayer(movement) => Some(movement.position),
            _ => None,
        });
    assert_eq!(moved, Some([100.5, 70.0 + PLAYER_EYE_HEIGHT, -200.25]));
    server.input(ANA, HOME, 0);
    assert_eq!(position(&server, ANA), Some(there));
    server.input(ANA, [100.5, 69.9, -200.25], 0);
    assert_eq!(position(&server, ANA), Some([100.5, 69.9, -200.25]));
    server.tick();
    let chunks = server
        .take(ANA)
        .into_iter()
        .filter(|packet| matches!(packet, GamePacket::LevelChunk(chunk) if chunk.x > 3));
    assert!(chunks.count() > 0);
    assert_eq!(
        server.run(ANA, "/tp \"Luis Dos\" @s"),
        done("%commands.tp.success|Luis Dos|Ana")
    );
    assert_eq!(position(&server, LUIS), position(&server, ANA));
    server.run(ANA, "/tp ~1 ~ ~-1");
    assert_eq!(position(&server, ANA), Some([101.5, 69.9, -201.25]));
    for line in ["/tp 0 -65 0", "/tp 0 5000 0", "/tp 40000000 64 0"] {
        let refused = failed("%commands.tp.outOfWorld");
        assert_eq!(server.run(ANA, line), refused, "{line}");
    }
    let crowded = failed("%commands.generic.tooManyTargets");
    assert_eq!(server.run(ANA, "/tp @a"), crowded);
}

#[test]
fn time_is_set_added_and_told() {
    let mut server = Server::playing(GameMode::Survival);
    assert_eq!(
        server.run(ANA, "/time set night"),
        done("%commands.time.set|13000")
    );
    for id in [ANA, LUIS] {
        assert_eq!(server.take(id), [GamePacket::SetTime(13_000)]);
    }
    assert_eq!(
        server.run(ANA, "/time add 12000"),
        done("%commands.time.added|12000")
    );
    assert_eq!(server.level.time(), 25_000);
    assert_eq!(
        server.run(ANA, "/time query day"),
        done("%commands.time.query.day|1")
    );
    assert_eq!(
        server.run(ANA, "/time query daytime"),
        done("%commands.time.query.daytime|1000")
    );
    assert_eq!(server.run(ANA, "/time set 7"), done("%commands.time.set|7"));
    assert!(server.level.is_saving());
}

#[test]
fn private_messages_reach_only_their_target() {
    let mut server = Server::playing(GameMode::Survival);
    assert_eq!(
        server.run(LUIS, "/w ana §chola  \"tú\""),
        done("%commands.message.display.outgoing|Ana|hola  \"tú\"")
    );
    let whisper = Text::Whisper(AuthoredText {
        name: "Luis Dos".to_owned(),
        xuid: "2".to_owned(),
        message: "hola  \"tú\"".to_owned(),
    });
    assert_eq!(server.texts(ANA), [whisper]);
    assert_eq!(server.texts(LUIS), []);
    assert_eq!(
        server.run(LUIS, "/tell @s x"),
        failed("%commands.message.sameTarget")
    );
    assert_eq!(
        server.run(LUIS, "/tell Eva x"),
        failed("%commands.generic.player.notFound")
    );
    assert_eq!(server.level.take_journal(), []);
}

#[test]
fn private_messages_share_the_limits_of_the_chat() {
    let mut server = Server::playing(GameMode::Survival);
    for _ in 0..CHAT_BURST {
        assert!(server.run(LUIS, "/tell Ana x")[0].0);
    }
    let refused = failed("You are sending messages too fast.");
    assert_eq!(server.run(LUIS, "/tell @a x"), refused);
    assert_eq!(server.texts(ANA).len(), CHAT_BURST as usize);
    for _ in 0..20 {
        server.tick();
    }
    let invalid = failed("%commands.generic.invalidMessage");
    let long = format!("/tell Ana {}", "ñ".repeat(MAX_CHAT_CHARACTERS + 1));
    assert_eq!(server.run(LUIS, &long), invalid);
    assert_eq!(server.run(LUIS, "/tell Ana §a"), invalid);
    assert!(server.run(LUIS, "/tell Ana x")[0].0);
    assert_eq!(server.texts(ANA).len(), 1);
}

#[test]
fn a_kick_carries_its_reason() {
    let mut server = Server::playing(GameMode::Survival);
    assert_eq!(
        server.run(ANA, "/kick \"Luis Dos\" por §4spam"),
        done("%commands.kick.success.reason|Luis Dos|por spam")
    );
    assert_eq!(
        server.kicked,
        [(LUIS, Disconnect::new(DISCONNECT_KICKED, "por spam"))]
    );
    assert_eq!(server.level.len(), 1);
    assert_eq!(
        server.texts(ANA),
        [translated("§e%multiplayer.player.left", &["Luis Dos"])]
    );
    let ran = JournalEntry::Ran {
        name: "Ana".to_owned(),
        line: "/kick \"Luis Dos\" por spam".to_owned(),
    };
    assert_eq!(server.level.take_journal(), [ran]);
    server.run(ANA, "/kick @s");
    assert_eq!(server.kicked[1].1.message, "You were kicked from the game");
    assert!(server.level.is_empty());
}

#[test]
fn operators_are_named_by_their_account() {
    let mut server = Server::playing(GameMode::Survival);
    assert_eq!(changed_operators(&mut server), None);
    assert_eq!(
        server.console("op luis dos"),
        [
            "Syntax error: \"op luis >>dos<<\"",
            "Usage: /op <player: target>"
        ]
    );
    assert_eq!(server.console("op \"luis dos\""), ["Opped: Luis Dos"]);
    let both = BTreeMap::from([
        ("1".to_owned(), "Ana".to_owned()),
        ("2".to_owned(), "Luis Dos".to_owned()),
    ]);
    assert_eq!(changed_operators(&mut server), Some(both));
    assert_eq!(changed_operators(&mut server), None);
    let packets = server.take(LUIS);
    assert_eq!(listed(&packets).len(), 30);
    assert_eq!(abilities(&packets).map(|(_, level)| level), Some(2));
    assert_eq!(
        server.console("op \"Luis Dos\""),
        ["Could not op: Luis Dos"]
    );
    assert_eq!(
        server.run(LUIS, "/deop Ana"),
        done("%commands.deop.success|Ana")
    );
    assert_eq!(listed(&server.take(ANA)), ["list", "ping", "tell"]);
    server.level.leave(LUIS, &mut Vec::new());
    assert_eq!(server.console("deop \"LUIS DOS\""), ["De-opped: Luis Dos"]);
    assert_eq!(changed_operators(&mut server), Some(BTreeMap::new()));
    assert_eq!(server.console("deop Eva"), ["That player cannot be found"]);
}

#[test]
fn nobody_is_an_operator_without_verified_accounts() {
    let settings = LevelSettings {
        game_mode: GameMode::Survival,
        position: HOME,
        world_name: String::new(),
        time: 0,
        daylight_cycle: false,
        max_chunk_radius: 4,
        max_players: 8,
    };
    let mut server = Server::new(GameMode::Survival);
    server.level = Level::new(World::flat(0, &[]), CATALOG.clone(), settings);
    server.level.set_commands(commands());
    server.spawn(ANA, "Ana", LoadedPlayer::New);
    assert_eq!(server.console("op Ana"), ["Could not op: Ana"]);
    assert_eq!(changed_operators(&mut server), None);
    assert_eq!(
        server.run(ANA, "/stop"),
        failed("%commands.generic.unknown|stop")
    );
}

#[test]
fn the_console_runs_everything_but_has_no_place() {
    let mut server = Server::playing(GameMode::Survival);
    assert_eq!(
        server.console("list"),
        ["There are 2/8 players online:", "Ana, Luis Dos"]
    );
    assert_eq!(server.console("say hola"), ["[Server] hola"]);
    let announced = translated("%chat.type.announcement", &["Server", "hola"]);
    assert_eq!(server.texts(ANA), std::slice::from_ref(&announced));
    assert_eq!(server.texts(LUIS), [announced]);
    assert_eq!(
        server.console("tell Ana hola"),
        ["You whisper to Ana: hola"]
    );
    let whispered = translated("%commands.message.display.incoming", &["Server", "hola"]);
    assert_eq!(server.texts(ANA), [whispered]);
    assert_eq!(
        server.console("gamemode creative"),
        ["No targets matched selector"]
    );
    assert_eq!(server.console("tp Ana ~ ~10 ~").len(), 1);
    assert_eq!(
        server.console("list now"),
        ["Syntax error: \"list >>now<<\"", "Usage: /list"]
    );
    let told = server.console("give");
    assert!(
        told.len() > 1 && told[1].starts_with("Usage: /give <"),
        "{told:?}"
    );
    assert_eq!(server.console("nothing").len(), 1);
    assert_eq!(server.console("stop"), ["Stopping the server"]);
    assert!(server.level.take_stop());
    assert!(!server.level.take_stop());
}

#[test]
fn help_shows_only_what_the_caller_may_use() {
    let mut server = Server::playing(GameMode::Survival);
    let lines = server.run(LUIS, "/help");
    assert_eq!(lines.len(), 4);
    assert_eq!(server.run(ANA, "/?").len(), 31);
    let lines = server.run(LUIS, "/help tell");
    assert_eq!(lines[1].1, "/tell <player: target> <message: text>");
    assert_eq!(
        server.run(LUIS, "/help stop"),
        failed("%commands.generic.unknown|stop")
    );
}

#[test]
fn commands_have_a_limit_of_their_own() {
    let mut server = Server::playing(GameMode::Survival);
    for _ in 0..COMMAND_BURST {
        assert_eq!(server.run(LUIS, "/list").len(), 2);
    }
    let refused = failed("You are sending messages too fast.");
    assert_eq!(server.run(LUIS, "/list"), refused);
    for _ in 0..10 {
        server.tick();
    }
    assert_eq!(server.run(LUIS, "/list").len(), 2);
    assert_eq!(server.run(LUIS, "/list"), refused);
}

#[test]
fn everyone_may_ask_for_a_ping() {
    let mut server = Server::playing(GameMode::Survival);
    let unknown = "The ping of Ana has not been measured yet".to_owned();
    assert_eq!(server.run(ANA, "/ping"), [(false, unknown)]);
    server.level.set_ping(ANA, Duration::from_micros(47_900));
    server.level.set_ping(LUIS, Duration::from_micros(300));
    assert_eq!(server.level.ping(ANA), Some(Duration::from_micros(47_900)));
    assert_eq!(
        server.run(ANA, "/ping"),
        [(true, "Your ping is 47 ms".to_owned())]
    );
    assert_eq!(
        server.run(LUIS, "/ping Ana"),
        [(true, "The ping of Ana is 47 ms".to_owned())]
    );
    assert_eq!(server.console("ping Ana"), ["The ping of Ana is 47 ms"]);
    assert_eq!(
        server.run(ANA, "/ping @a"),
        [
            (true, "Your ping is 47 ms".to_owned()),
            (true, "The ping of Luis Dos is 0 ms".to_owned())
        ]
    );
    assert_eq!(server.console("ping"), ["No targets matched selector"]);
}

#[test]
fn an_operator_clears_items_and_says_how_many() {
    let mut server = Server::playing(GameMode::Survival);
    server.run(ANA, "/give @s stone 100");
    server.run(ANA, "/give \"Luis Dos\" stone 3");
    assert_eq!(
        server.run(ANA, "/clear"),
        done("%commands.clear.success|Ana|100")
    );
    assert_eq!(server.count(ANA, "stone"), 0);
    assert_eq!(server.count(LUIS, "stone"), 3);
    assert_eq!(
        server.run(ANA, "/clear"),
        failed("%commands.clear.failure.no.items|Ana")
    );
    assert_eq!(server.console("clear"), ["No targets matched selector"]);
    assert_eq!(server.run(LUIS, "/clear Ana").len(), 1);
}

#[test]
fn an_operator_kills_a_player() {
    let mut server = Server::playing(GameMode::Survival);
    assert_eq!(server.console("kill Ana"), ["Killed Ana"]);
    let is_alive = |server: &Server, id| server.level.player(id).is_some_and(|it| it.is_alive());
    assert!(!is_alive(&server, ANA));
    assert!(is_alive(&server, LUIS));
}

#[test]
fn an_operator_changes_the_weather() {
    let mut server = Server::playing(GameMode::Survival);
    let is_weather = |packet: &GamePacket| matches!(packet, GamePacket::WorldEvent(_));
    assert_eq!(
        server.console("weather thunder"),
        ["Changing to rain and thunder"]
    );
    assert_eq!(
        server.take(LUIS).iter().filter(|it| is_weather(it)).count(),
        2
    );
    server.console("weather thunder");
    assert!(!server.take(LUIS).iter().any(is_weather));
    assert_eq!(server.run(ANA, "/weather snow").len(), 1);
}

#[test]
fn an_operator_gives_and_takes_effects() {
    let mut server = Server::playing(GameMode::Survival);
    assert_eq!(
        server.run(ANA, "/effect @s speed 10 1"),
        done("%commands.effect.success|speed|1|Ana|10")
    );
    let shown = server.take(ANA);
    let given = shown.iter().find_map(|packet| match packet {
        GamePacket::MobEffect(effect) => Some((effect.effect, effect.amplifier, effect.ticks)),
        _ => None,
    });
    assert_eq!(given, Some((1, 1, 200)));
    assert_eq!(
        server.run(ANA, "/effect @s haste 0"),
        failed("%commands.effect.failure.notActive|haste|Ana")
    );
    assert_eq!(
        server.console("effect Ana night_vision"),
        ["Gave night_vision * 0 to Ana for 30 seconds"]
    );
    assert_eq!(
        server.run(ANA, "/effect @s speed 0"),
        done("%commands.effect.success.removed|speed|Ana")
    );
    assert_eq!(
        server.console("effect Ana clear"),
        ["Took all effects from Ana"]
    );
    assert_eq!(
        server.run(ANA, "/effect @s clear"),
        failed("%commands.effect.failure.notActive.all|Ana")
    );
    assert_eq!(server.run(ANA, "/effect @s flying").len(), 1);
}

#[test]
fn an_operator_moves_the_spawn_of_the_world() {
    let mut server = Server::playing(GameMode::Survival);
    assert_eq!(
        server.run(ANA, "/setworldspawn 9 70 -3"),
        done("%commands.setworldspawn.success|9|70|-3")
    );
    let compass = GamePacket::SetSpawnPosition([9, 70, -3]);
    assert!(server.take(LUIS).contains(&compass));
    assert_eq!(server.level.spawn(), [9.5, 70.0, -2.5]);
    let unsaved = server.level.take_unsaved();
    assert_eq!(unsaved.and_then(|level| level.spawn), Some([9, 70, -3]));
    server.console("kill Ana");
    let place = server
        .level
        .player(ANA)
        .map(|session| session.record().position);
    assert_eq!(place, Some([9.5, 70.0, -2.5]));
    assert_eq!(
        server.run(ANA, "/setworldspawn 0 500 0"),
        failed("%commands.setblock.outOfWorld")
    );
    assert_eq!(
        server.run(ANA, "/setworldspawn 0 -900 0"),
        failed("%commands.setblock.outOfWorld")
    );
    assert_eq!(server.run(LUIS, "/setworldspawn 0 64 0").len(), 1);
    assert_eq!(server.level.spawn(), [9.5, 70.0, -2.5]);
}

#[test]
fn a_spawn_point_is_kept_for_its_own_world() {
    for (id, place) in [(LUIS, [5.5, 64.0, 6.5]), (ANA, HOME)] {
        let mut server = Server::playing(GameMode::Survival);
        assert_eq!(
            server.run(ANA, "/spawnpoint \"Luis Dos\" 5 64 6"),
            done("%commands.spawnpoint.success.single|Luis Dos|5|64|6")
        );
        assert_eq!(
            server.run(ANA, "/spawnpoint"),
            done("%commands.spawnpoint.success.single|Ana|0|64|0")
        );
        assert_eq!(
            server.console("spawnpoint"),
            ["No targets matched selector"]
        );
        server.console("setworldspawn 40 64 40");
        let mut out = Vec::new();
        server.level.leave(id, &mut out);
        let unsaved = server.level.take_unsaved();
        let players = unsaved.map(|level| level.players).unwrap_or_default();
        let Some(player) = players.first() else {
            unreachable!("the player was not saved");
        };
        let mut record = player.record.clone();
        server.level.finish_save(&[], &[player.saved()]);
        server.level.request_save();
        server.spawn(id, "Back", LoadedPlayer::Saved(Box::new(record.clone())));
        server.console("kill Back");
        let died = |server: &Server| {
            let session = server.level.player(id);
            session.map(|session| session.record().position)
        };
        assert_eq!(died(&server), Some(place));
        server.level.leave(id, &mut out);
        if let Some(home) = &mut record.home {
            home.world = home.world.copy(1);
        }
        server.spawn(id + 10, "Other", LoadedPlayer::Saved(Box::new(record)));
        server.console("kill Other");
        let session = server.level.player(id + 10);
        let place = session.map(|session| session.record().position);
        assert_eq!(place, Some([40.5, 64.0, 40.5]));
    }
}

#[test]
fn an_operator_enchants_what_a_player_holds() {
    let mut server = Server::playing(GameMode::Survival);
    let held = |server: &Server| {
        let session = server.level.player(ANA)?;
        let item = session.inventory().held()?.clone();
        Some(item.nbt?.get("ench")?.as_list()?.to_vec())
    };
    assert_eq!(
        server.run(ANA, "/enchant @s sharpness"),
        failed("%commands.enchant.noItem|Ana")
    );
    server.run(ANA, "/give @s diamond_sword");
    for (line, answer) in [
        (
            "sharpness 6",
            failed("%commands.enchant.invalidLevel|sharpness|6"),
        ),
        (
            "sharpness 300",
            failed("%commands.enchant.invalidLevel|sharpness|300"),
        ),
        (
            "power 1",
            failed("%commands.enchant.cantEnchant|diamond_sword"),
        ),
        ("sharpness 5", done("%commands.enchant.success|Ana")),
        ("sharpness 2", done("%commands.enchant.success|Ana")),
        (
            "smite 1",
            failed("%commands.enchant.cantCombine|smite|sharpness"),
        ),
        ("unbreaking 3", done("%commands.enchant.success|Ana")),
    ] {
        assert_eq!(server.run(ANA, &format!("/enchant @s {line}")), answer);
    }
    let enchantments = held(&server).unwrap_or_default();
    let read = |name: &str| -> Vec<Option<i16>> {
        let numbers = enchantments.iter().map(|one| one.get(name)?.as_i16());
        numbers.collect()
    };
    assert_eq!(read("id"), [Some(9), Some(17)]);
    assert_eq!(read("lvl"), [Some(2), Some(3)]);
    assert_eq!(server.run(ANA, "/enchant @s sharpness 0").len(), 1);
    assert_eq!(server.run(ANA, "/enchant @s speed").len(), 1);
}

#[test]
fn an_operator_shows_titles() {
    let mut server = Server::playing(GameMode::Survival);
    for (line, title) in [
        ("title Hello all", SetTitle::Title("Hello all".to_owned())),
        ("subtitle §cGo", SetTitle::Subtitle("§cGo".to_owned())),
        ("actionbar 3", SetTitle::ActionBar("3".to_owned())),
        ("clear", SetTitle::Clear),
        ("reset", SetTitle::Reset),
        (
            "times 1 20 3",
            SetTitle::Times {
                fade_in: 1,
                stay: 20,
                fade_out: 3,
            },
        ),
    ] {
        assert_eq!(
            server.run(ANA, &format!("/title @a {line}")),
            done("%commands.title.success")
        );
        let title = GamePacket::SetTitle(title);
        assert_eq!(server.take(LUIS), std::slice::from_ref(&title));
        assert_eq!(server.take(ANA), [title]);
    }
    assert_eq!(server.run(ANA, "/title @a title").len(), 1);
    assert_eq!(server.run(ANA, "/title @a times 1 2").len(), 1);
}

#[test]
fn an_operator_plays_sounds_that_can_be_heard() {
    let mut server = Server::playing(GameMode::Survival);
    assert_eq!(
        server.run(ANA, "/playsound random.orb \"Luis Dos\" ~ ~2 ~ 2 0.5"),
        done("%commands.playsound.success|random.orb|Luis Dos")
    );
    let played = |server: &mut Server| {
        let sent = server.take(LUIS);
        sent.into_iter().find_map(|packet| match packet {
            GamePacket::PlaySound(sound) => Some(sound),
            _ => None,
        })
    };
    let sound = played(&mut server);
    assert!(sound.is_some_and(|sound| {
        (sound.name.as_str(), sound.volume, sound.pitch) == ("random.orb", 2.0, 0.5)
            && sound.position == [0.5, 66.0, 0.5]
    }));
    assert_eq!(
        server.run(ANA, "/playsound random.orb \"Luis Dos\" 100 64 0"),
        failed("%commands.playsound.playerTooFar|Luis Dos")
    );
    assert!(played(&mut server).is_none());
    assert_eq!(server.run(ANA, "/playsound random.orb").len(), 1);
    assert_eq!(server.run(ANA, "/playsound a @s ~ ~ ~ loud").len(), 1);
}

#[test]
fn an_operator_fills_a_bounded_zone() {
    let mut server = Server::playing(GameMode::Survival);
    let count = |server: &Server, name: &str| {
        let block = CATALOG.blocks.default_state(&format!("minecraft:{name}"));
        let zone = Zone::between([0, 80, 0], [4, 84, 4]);
        let blocks = zone
            .blocks()
            .map(|position| server.level.world().block(position));
        blocks.filter(|found| *found == block).count()
    };
    let mut fill = |rest: &str, answer: Vec<(bool, String)>, wool: usize, glass: usize| {
        assert_eq!(
            server.run(ANA, &format!("/fill 0 80 0 4 84 4 {rest}")),
            answer
        );
        let found = [count(&server, "white_wool"), count(&server, "glass")];
        assert_eq!(found, [wool, glass], "{rest}");
    };
    let filled = |blocks: usize| done(&format!("%commands.fill.success|{blocks}"));
    fill("white_wool outline", filled(98), 98, 0);
    fill("glass keep", filled(27), 98, 27);
    fill("glass keep", failed("%commands.fill.failed"), 98, 27);
    fill("glass replace white_wool", filled(98), 0, 125);
    fill("white_wool hollow", filled(125), 98, 0);
    fill("minecraft:glass", filled(125), 0, 125);
    fill(
        "cheese",
        failed("%commands.setblock.notFound|cheese"),
        0,
        125,
    );
    fill(
        "stone replace cheese",
        failed("%commands.setblock.notFound|cheese"),
        0,
        125,
    );
    fill("air replace", filled(125), 0, 0);
    for _ in 0..100 {
        server.tick();
    }
    assert_eq!(
        server.run(ANA, "/fill 0 80 0 31 111 32 stone"),
        failed("%commands.fill.tooManyBlocks|33792|32768")
    );
    for line in [
        "/fill 0 320 0 0 319 0 stone",
        "/fill 9000 80 0 9000 80 0 stone",
    ] {
        assert_eq!(server.run(ANA, line), failed("%commands.fill.outOfWorld"));
    }
    let far = "/fill -30000000 -64 -30000000 30000000 319 30000000 stone";
    assert_eq!(server.run(ANA, far).len(), 1);
}
