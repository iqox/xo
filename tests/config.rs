use std::path::Path;

use xo_config::{ConfigError, DEFAULT_FILE, ServerConfig};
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
    assert!(config.require_xbox_auth);
    assert_eq!(config.max_connections_per_address, 8);
    assert_eq!(config.world_file, Path::new("world.redb"));
    assert_eq!(config.game_mode, GameMode::Creative);
    assert_eq!(config.max_chunk_radius, 8);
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
    assert_eq!(options.count(), 9);
}

#[test]
fn every_option_can_be_changed() {
    let config = parse(
        r#"
        [server]
        name = "\u00a7aCasa; de Ana"
        description = ""
        port = 65535
        max_players = 256
        xbox_auth = false
        max_connections_per_address = 1
        [world]
        file = "worlds/ana.redb"
        game_mode = "spectator"
        [view]
        max_chunk_radius = 12
        "#,
    );
    let expected = ServerConfig {
        name: "\u{a7}aCasa; de Ana".to_owned(),
        description: String::new(),
        port: 65_535,
        max_players: 256,
        require_xbox_auth: false,
        max_connections_per_address: 1,
        world_file: "worlds/ana.redb".into(),
        game_mode: GameMode::Spectator,
        max_chunk_radius: 12,
    };
    assert_eq!(config, expected);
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
