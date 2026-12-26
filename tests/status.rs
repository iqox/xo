use std::time::Duration;

use xo_player::{Caller, ServerRequest};
use xo_protocol::GameMode;
use xo_server::{TickSummary, TickTimes, WorldStatus, uptime};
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
