use std::net::IpAddr;
use std::path::{Path, PathBuf};

use xo_config::{
    ConfigError, DEFAULT_FILE, GameplayConfig, LandConfig, MAX_PEER_PORTS, PacksConfig,
    ServerConfig, WorldName,
};
use xo_protocol::GameMode;

fn parse(source: &str) -> ServerConfig {
    match ServerConfig::parse(source) {
        Ok(config) => config,
        Err(err) => unreachable!("{err}"),
    }
}

fn refused(source: &str) -> String {
    match ServerConfig::parse(source) {
        Ok(config) => unreachable!("{config:?}"),
        Err(err) => err.to_string(),
    }
}

#[test]
fn the_default_file_holds_the_default_values() {
    let config = parse(DEFAULT_FILE);
    assert_eq!(config, parse(""));
    assert_eq!(config.name, "A xo server");
    assert_eq!((config.port, config.max_players), (19_132, 20));
    assert_eq!(config.listen_address, None);
    assert_eq!(config.public_address, None);
    assert_eq!(config.peer_ports, None);
    assert!(config.require_xbox_auth);
    assert!(config.lan);
    assert_eq!(config.max_connections_per_address, 8);
    assert_eq!(config.max_copies, 128);
    assert_eq!(config.world_file, Path::new("world.redb"));
    assert_eq!(config.game_mode, GameMode::Creative);
    assert_eq!(config.max_chunk_radius, 8);
    assert_eq!((config.backup_minutes, config.backups_kept), (360, 10));
    assert_eq!(config.logs_kept, 14);
}

#[test]
fn the_default_file_names_every_option() {
    for option in DEFAULT_FILE.lines().filter(|line| line.contains(" = ")) {
        let missing = DEFAULT_FILE.replace(option, "");
        assert_eq!(parse(&missing), parse(DEFAULT_FILE), "{option}");
    }
    let options = DEFAULT_FILE
        .lines()
        .filter(|line| !line.starts_with('#') && line.contains(" = "));
    assert_eq!(options.count(), 35);
}

#[test]
fn every_option_can_be_changed() {
    let config = parse(
        r#"
        [server]
        name = "\u00a7aCasa; de Ana"
        description = ""
        port = 65535
        listen_address = "127.0.0.1"
        public_address = "203.0.113.10"
        peer_ports = "20000-20099"
        max_players = 256
        xbox_auth = false
        lan = false
        max_connections_per_address = 1
        max_copies = 0
        [world]
        file = "worlds/ana.redb"
        game_mode = "spectator"
        generator = "sky"
        seed = 3
        [gameplay]
        combat = false
        plants = false
        [view]
        max_chunk_radius = 12
        [backups]
        interval = 0
        keep = 1000
        [logs]
        keep = 0
        [packs]
        required = true
        order = ["b.zip"]
        [packs.urls]
        "b.zip" = "http:\u002f/example.com/b.zip"
        "#,
    );
    let expected = ServerConfig {
        name: "\u{a7}aCasa; de Ana".to_owned(),
        description: String::new(),
        port: 65_535,
        listen_address: Some("127.0.0.1".parse().unwrap()),
        public_address: Some("203.0.113.10".parse().unwrap()),
        peer_ports: Some(20_000..=20_099),
        max_players: 256,
        worlds: Vec::new(),
        require_xbox_auth: false,
        lan: false,
        max_connections_per_address: 1,
        max_copies: 0,
        world_file: "worlds/ana.redb".into(),
        game_mode: GameMode::Spectator,
        land: LandConfig {
            generator: Some("sky".to_owned()),
            seed: Some(3),
        },
        gameplay: GameplayConfig {
            combat: false,
            plants: false,
            ..GameplayConfig::default()
        },
        max_chunk_radius: 12,
        backup_minutes: 0,
        backups_kept: 1_000,
        logs_kept: 0,
        packs: PacksConfig {
            is_required: true,
            order: vec!["b.zip".to_owned()],
            addresses: [("b.zip".to_owned(), "http:\x2f/example.com/b.zip".to_owned())].into(),
        },
    };
    assert_eq!(config, expected);
}

#[test]
fn listen_address_is_validated() {
    assert_eq!(
        parse("[server]\nlisten_address = \"127.0.0.1\"").listen_address,
        Some("127.0.0.1".parse::<IpAddr>().unwrap())
    );
    assert_eq!(
        parse("[server]\nlisten_address = \"::1\"").listen_address,
        Some("::1".parse::<IpAddr>().unwrap())
    );
    assert_eq!(
        parse("[server]\nlisten_address = \"2001:db8::1\"").listen_address,
        Some("2001:db8::1".parse::<IpAddr>().unwrap())
    );
    assert_eq!(
        parse("[server]\nlisten_address = \"::ffff:127.0.0.1\"").listen_address,
        Some("127.0.0.1".parse::<IpAddr>().unwrap())
    );
    for bad in [
        "localhost",
        "127.0.0.1:19132",
        "0.0.0.0",
        "::",
        "224.0.0.1",
        "255.255.255.255",
    ] {
        assert_eq!(
            ServerConfig::parse(&format!("[server]\nlisten_address = \"{bad}\"")),
            Err(ConfigError::InvalidListenAddress(bad.to_owned())),
            "{bad}"
        );
    }
    assert_eq!(
        refused("[server]\nlisten_address = \"localhost\""),
        "`server.listen_address` is \"localhost\", but it must be an IPv4 or IPv6 address, not a name"
    );
}

#[test]
fn public_address_and_peer_ports_are_validated() {
    assert_eq!(
        parse("[server]\npublic_address = \"2001:db8::1\"").public_address,
        Some("2001:db8::1".parse::<IpAddr>().unwrap())
    );
    for bad in [
        "play.example.com",
        "203.0.113.10:19132",
        "0.0.0.0",
        "::",
        "224.0.0.1",
        "255.255.255.255",
    ] {
        assert_eq!(
            ServerConfig::parse(&format!("[server]\npublic_address = \"{bad}\"")),
            Err(ConfigError::InvalidPublicAddress(bad.to_owned())),
            "{bad}"
        );
    }

    assert_eq!(
        parse("[server]\npeer_ports = \"20000-20000\"").peer_ports,
        Some(20_000..=20_000)
    );
    let max_end = 20_000 + u16::try_from(MAX_PEER_PORTS - 1).unwrap();
    assert_eq!(
        parse(&format!("[server]\npeer_ports = \"20000-{max_end}\"")).peer_ports,
        Some(20_000..=max_end)
    );

    for bad in [
        "20000",
        "20000-20010-20020",
        "0-10",
        "+20000-20010",
        "20000-65536",
    ] {
        assert_eq!(
            ServerConfig::parse(&format!("[server]\npeer_ports = \"{bad}\"")),
            Err(ConfigError::InvalidPeerPorts(bad.to_owned())),
            "{bad}"
        );
    }
    assert_eq!(
        ServerConfig::parse("[server]\npeer_ports = \"20099-20000\""),
        Err(ConfigError::PeerPortsOrder {
            start: 20_099,
            end: 20_000
        })
    );
    let too_wide = max_end + 1;
    assert_eq!(
        ServerConfig::parse(&format!("[server]\npeer_ports = \"20000-{too_wide}\"")),
        Err(ConfigError::TooManyPeerPorts {
            count: MAX_PEER_PORTS + 1,
            max: MAX_PEER_PORTS
        })
    );
    assert_eq!(
        ServerConfig::parse("[server]\npeer_ports = \"19100-19200\""),
        Err(ConfigError::PeerPortsContainServerPort(19_132))
    );
    assert_eq!(
        ServerConfig::parse("[server]\nport = 20050\npeer_ports = \"20000-20099\""),
        Err(ConfigError::PeerPortsContainServerPort(20_050))
    );
}

#[test]
fn files_saved_by_windows_editors_are_read() {
    let unix = DEFAULT_FILE.replace("\r\n", "\n");
    let windows = format!("\u{feff}{}", unix.replace('\n', "\r\n"));
    assert_eq!(parse(&unix), parse(""));
    assert_eq!(parse(&windows), parse(""));
}

#[test]
fn values_out_of_range_name_the_option_and_the_limits() {
    let cases = [
        ("[server]\nport", "server.port", [0, 65_536], 1, 65_535),
        (
            "[server]\nmax_players",
            "server.max_players",
            [0, 257],
            1,
            256,
        ),
        (
            "[server]\nmax_connections_per_address",
            "server.max_connections_per_address",
            [-1, 257],
            1,
            256,
        ),
        (
            "[server]\nmax_copies",
            "server.max_copies",
            [-1, 513],
            0,
            512,
        ),
        (
            "[view]\nmax_chunk_radius",
            "view.max_chunk_radius",
            [3, 13],
            4,
            12,
        ),
    ];
    for (line, option, values, min, max) in cases {
        for value in values {
            assert_eq!(
                ServerConfig::parse(&format!("{line} = {value}")),
                Err(ConfigError::OutOfRange {
                    option,
                    value,
                    min,
                    max,
                })
            );
        }
        for value in [min, max] {
            assert!(ServerConfig::parse(&format!("{line} = {value}")).is_ok());
        }
    }
    assert_eq!(
        refused("[server]\nport = 0"),
        "`server.port` is 0, but it must be from 1 to 65535"
    );
}

#[test]
fn texts_are_bounded_and_have_no_control_characters() {
    let name = |text: &str| ServerConfig::parse(&format!("[server]\nname = \"{text}\""));
    let wrong = |length| {
        Err(ConfigError::WrongLength {
            option: "server.name",
            length,
            min: 1,
            max: 64,
        })
    };
    assert!(name(&"\u{f1}".repeat(64)).is_ok());
    assert_eq!(name(&"\u{f1}".repeat(65)), wrong(65));
    assert_eq!(name(""), wrong(0));
    assert_eq!(
        name("two\\nlines"),
        Err(ConfigError::ControlCharacter("server.name"))
    );
    assert_eq!(
        ServerConfig::parse("[world]\nfile = \"\""),
        Err(ConfigError::NoWorldFile)
    );
    assert_eq!(
        ServerConfig::parse("[world]\ngame_mode = \"Creative\""),
        Err(ConfigError::UnknownGameMode("Creative".to_owned()))
    );
}

#[test]
fn mistakes_in_the_file_say_where_they_are() {
    let cases = [
        ("[server]\nport = 1\nmax_player = 5", "line 3", "max_player"),
        ("[servers]\nport = 1", "line 1", "servers"),
        ("port = 1", "line 1", "port"),
        ("[server]\nport = \"19132\"", "line 2", "i64"),
        ("[server]\nport = 1\nport = 2", "line 3", "duplicate"),
        ("[server]\nname = A xo server", "line 2", "name = A"),
        ("[server", "line 1", "[server"),
    ];
    for (source, line, detail) in cases {
        let message = refused(source);
        assert!(message.contains(line), "{message}");
        assert!(message.contains(detail), "{message}");
    }
}

fn names(source: &str) -> Vec<String> {
    let config = ServerConfig::parse(source);
    let worlds = config.map(|config| config.worlds).unwrap_or_default();
    worlds.iter().map(|world| world.name.to_string()).collect()
}

#[test]
fn other_worlds_use_the_mode_of_the_main_one_unless_they_have_their_own() {
    let source = r#"
        [world]
        game_mode = "adventure"
        [[worlds]]
        name = "arena"
        file = "maps/arena.redb"
        game_mode = "survival"
        [[worlds]]
        name = "lobby-2"
    "#;
    let Ok(config) = ServerConfig::parse(source) else {
        unreachable!("the configuration is valid");
    };
    let [arena, lobby] = &config.worlds[..] else {
        unreachable!("there are two worlds");
    };
    assert_eq!(arena.name.as_str(), "arena");
    assert_eq!(arena.file, Some(PathBuf::from("maps/arena.redb")));
    assert_eq!(arena.game_mode, GameMode::Survival);
    assert_eq!(lobby.name.as_str(), "lobby-2");
    assert_eq!((&lobby.file, lobby.game_mode), (&None, GameMode::Adventure));
}

#[test]
fn a_world_name_cannot_leave_its_folder_or_name_a_device() {
    for name in ["arena", "a", "sky_wars-1", "com", "com10", "console"] {
        assert!(WorldName::parse(name).is_ok(), "{name}");
    }
    let long = "a".repeat(33);
    let refused = [
        "", "..", "../x", "a/b", "a\\b", "c:", "Arena", "a b", "a.redb", "ñ", "nul", "con", "com1",
        "lpt9", &long,
    ];
    for name in refused {
        assert!(WorldName::parse(name).is_err(), "{name}");
    }
}

#[test]
fn a_world_cannot_be_written_twice_or_be_the_main_one() {
    let world = |name: &str| format!("[[worlds]]\nname = \"{name}\"\n");
    assert_eq!(names(&world("arena")), ["arena"]);
    let twice = world("arena") + &world("arena");
    let error = ServerConfig::parse(&twice).err();
    assert_eq!(error, Some(ConfigError::RepeatedWorld("arena".to_owned())));
    let error = ServerConfig::parse(&world("main")).err();
    assert_eq!(error, Some(ConfigError::MainWorldName));
}

#[test]
fn an_imported_world_goes_to_the_file_that_is_opened() {
    let config = parse(
        r#"
        [world]
        file = "main.redb"
        [[worlds]]
        name = "arena"
        file = "maps/arena.redb"
        [[worlds]]
        name = "lobby"
        "#,
    );
    for (name, file) in [
        ("arena", "maps/arena.redb"),
        ("lobby", "worlds/lobby.redb"),
        ("other", "worlds/other.redb"),
    ] {
        let name = WorldName::parse(name);
        let found = name.as_ref().map(|name| config.file_of(name));
        assert_eq!(found.ok(), Some(PathBuf::from(file)));
    }
    assert_eq!(config.file_of(&WorldName::main()), Path::new("main.redb"));
}

#[test]
fn a_reload_changes_only_what_can_change_while_players_are_in() {
    let running = parse(DEFAULT_FILE);
    let written = parse(
        "[server]\nname = \"New\"\nmax_players = 40\n[backups]\ninterval = 5\n[logs]\nkeep = 1",
    );
    let (reloaded, needs_restart) = running.reload(written.clone());
    assert!(!needs_restart);
    assert_eq!(reloaded, written);

    let moved = parse("[server]\nname = \"Other\"\nport = 19140");
    let (reloaded, needs_restart) = running.reload(moved.clone());
    assert!(needs_restart);
    assert_eq!(reloaded.name, "Other");
    assert_eq!(reloaded.port, running.port);
    assert!(reloaded.reload(moved).1);

    let forwarded =
        parse("[server]\npublic_address = \"203.0.113.5\"\npeer_ports = \"20000-20099\"");
    let (reloaded, needs_restart) = running.reload(forwarded);
    assert!(needs_restart);
    assert_eq!(reloaded.public_address, None);
    assert_eq!(reloaded.peer_ports, None);

    let local = parse("[server]\nlisten_address = \"127.0.0.1\"");
    let (reloaded, needs_restart) = running.reload(local);
    assert!(needs_restart);
    assert_eq!(reloaded.listen_address, None);
}

#[test]
fn each_world_names_its_own_generator_and_seed() {
    let config = parse(
        r#"
        [world]
        generator = "terrain"
        seed = -7
        [[worlds]]
        name = "arena"
        [[worlds]]
        name = "islands"
        generator = "sky"
        seed = 9
        "#,
    );
    let land = |generator: Option<&str>, seed| LandConfig {
        generator: generator.map(str::to_owned),
        seed,
    };
    assert_eq!(config.land, land(Some("terrain"), Some(-7)));
    let others: Vec<&LandConfig> = config.worlds.iter().map(|world| &world.land).collect();
    assert_eq!(others, [&land(None, None), &land(Some("sky"), Some(9))]);
    assert_eq!(parse("").land, LandConfig::default());
    for name in ["", "a name of more than thirty-two letters"] {
        let source = format!("[world]\ngenerator = \"{name}\"");
        assert!(ServerConfig::parse(&source).is_err());
    }
    assert!(ServerConfig::parse("[world]\nseed = \"abc\"").is_err());
    let (_, needs_restart) = parse("").reload(config);
    assert!(needs_restart);
}
