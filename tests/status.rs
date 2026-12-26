use std::time::Duration;

use xo_player::{Caller, ServerRequest};
use xo_protocol::GameMode;
use xo_server::{
    Health, HealthReport, MAX_HEALTH_SAMPLES, TickSummary, TickTimes, WorldStatus, uptime,
};
use xo_testing::TestServer;

fn millis(number: u64) -> Duration {
    Duration::from_millis(number)
}

#[test]
fn a_steady_world_runs_at_twenty_ticks_per_second() {
    let mut times = TickTimes::default();
    assert_eq!(times.summary(millis(0)), None);
    for tick in 0..200 {
        let lasted = if tick == 90 { 40 } else { 2 };
        times.record(millis(tick * 50), millis(lasted));
    }
    let expected = TickSummary {
        per_second: 20.0,
        median: millis(2),
        worst: millis(40),
    };
    assert_eq!(times.summary(millis(10_000)), Some(expected));
}

#[test]
fn a_slow_world_shows_fewer_ticks_and_old_ones_are_forgotten() {
    let mut times = TickTimes::default();
    times.record(millis(0), millis(900));
    for tick in 0..600 {
        times.record(millis(60_000 + tick * 100), millis(100));
    }
    let summary = times.summary(millis(120_000));
    let expected = TickSummary {
        per_second: 10.0,
        median: millis(100),
        worst: millis(100),
    };
    assert_eq!(summary, Some(expected));
}

#[test]
fn the_status_is_read_at_a_glance() {
    let mut world = WorldStatus {
        players: 3,
        columns: 441,
        ticks: None,
    };
    assert_eq!(
        world.describe("main"),
        "main: 3 players, 441 columns, no ticks yet"
    );
    world.ticks = Some(TickSummary {
        per_second: 19.96,
        median: Duration::from_micros(1_250),
        worst: millis(12),
    });
    assert_eq!(
        world.describe("main"),
        "main: 3 players, 441 columns, 20.0 ticks per second, tick 1.25 ms, worst 12.00 ms"
    );
    assert_eq!(uptime(Duration::from_secs(93_784)), "1 d 2 h 3 min");
}

#[test]
fn the_console_asks_for_the_status_and_a_reload() {
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    server.console("status");
    let asked = server.asked_of_server();
    assert_eq!(asked, [(Caller::Console, ServerRequest::Status)]);
    server.console("reload");
    let asked = server.asked_of_server();
    assert_eq!(asked, [(Caller::Console, ServerRequest::Reload)]);
}

fn report(second: u64, players: usize, worst: u64) -> HealthReport {
    let world = WorldStatus {
        players,
        columns: 81,
        ticks: Some(TickSummary {
            per_second: 20.0,
            median: millis(2),
            worst: millis(worst),
        }),
    };
    HealthReport {
        running: Duration::from_secs(second),
        memory: Some(1_048_576),
        worlds: vec![
            ("main".to_owned(), Some(world)),
            ("arena#1".to_owned(), None),
        ],
    }
}

#[test]
fn the_health_keeps_the_last_hour() {
    let mut health = Health::default();
    let nothing = r#"{"running":0,"memory":null,"worlds":[],"samples":[]}"#;
    assert_eq!(health.to_json(), nothing);
    health.record(report(10, 3, 40));
    let expected = r#"{"running":10,"memory":1048576,"worlds":[{"name":"main","players":3,"chunks":81,"rate":20.00,"median":2.00,"worst":40.00},{"name":"arena#1"}],"samples":[[10,3,40.00]]}"#;
    assert_eq!(health.to_json(), expected);
    for turn in 1..=MAX_HEALTH_SAMPLES as u64 {
        health.record(report(10 + turn * 10, 0, 1));
    }
    let json = health.to_json();
    assert!(!json.contains("[10,3,"));
    assert_eq!(json.matches(",0,1.00]").count(), MAX_HEALTH_SAMPLES);
}

#[test]
fn the_panel_answers_only_this_computer() {
    let health = Health::default();
    let ask = |line: &str, host: &str| {
        let answer = health.answer(&format!("{line} HTTP/1.1\r\nHost: {host}\r\n\r\n"));
        let status = answer.split(' ').nth(1).map(str::to_owned);
        status.and_then(|status| status.parse::<u16>().ok())
    };
    for host in ["localhost:19190", "127.0.0.1:19190", "LOCALHOST"] {
        assert_eq!(ask("GET /", host), Some(200), "{host}");
        assert_eq!(ask("GET /health", host), Some(200), "{host}");
    }
    for host in ["evil.example:19190", "", "localhost.evil.example"] {
        assert_eq!(ask("GET /health", host), Some(403), "{host}");
    }
    assert_eq!(ask("GET /xo.toml", "localhost"), Some(404));
    assert_eq!(ask("POST /", "localhost"), Some(405));
    assert!(health.answer("").starts_with("HTTP/1.1 403"));
    assert!(
        health
            .answer("GET / HTTP/1.1\r\n\r\n")
            .starts_with("HTTP/1.1 403")
    );
}
