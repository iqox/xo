use std::sync::{Arc, Mutex};

use xo_player::{
    ChatLine, Control, Cooldown, EditError, MAX_FILLED_BLOCKS, MAX_KEPT_COLUMNS, Module, PlayerId,
    TimerId, UNLOAD_INTERVAL_TICKS, Zone, seconds,
};
use xo_protocol::GameMode;
use xo_testing::{GROUND, TestServer};
use xo_world::WorldError;

type Log = Arc<Mutex<Vec<String>>>;
type Act = fn(&mut Clock, &mut Control<'_, Clock>, &str);

struct Clock {
    log: Log,
    act: Act,
    timer: Option<TimerId>,
    count: u32,
}

impl Clock {
    fn note(&self, text: impl Into<String>) {
        if let Ok(mut log) = self.log.lock() {
            log.push(text.into());
        }
    }
}

impl Module for Clock {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, _: PlayerId, line: &ChatLine) {
        (self.act)(self, level, &line.message);
    }
}

fn clock(act: Act) -> (TestServer, PlayerId, Log) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    let log = Log::default();
    let clock = Clock {
        log: Arc::clone(&log),
        act,
        timer: None,
        count: 0,
    };
    assert_eq!(server.level_mut().install(clock), Ok(()));
    let ana = server.join("Ana");
    (server, ana, log)
}

fn take(log: &Log) -> Vec<String> {
    log.lock()
        .map(|mut log| std::mem::take(&mut *log))
        .unwrap_or_default()
}

#[test]
fn work_runs_once_at_its_tick_and_in_order() {
    let (mut server, ana, log) = clock(|_, level, _| {
        level.after(3, |clock: &mut Clock, _| clock.note("third"));
        level.after(1, |clock: &mut Clock, _| clock.note("first"));
        level.after(0, |clock: &mut Clock, level| {
            clock.note("soon");
            level.after(0, |clock: &mut Clock, _| clock.note("next"));
        });
        level.after(u64::MAX, |clock: &mut Clock, _| clock.note("never"));
    });
    server.say(ana, "go");
    assert!(take(&log).is_empty());
    server.tick();
    assert_eq!(take(&log), ["first", "soon"]);
    server.tick();
    assert_eq!(take(&log), ["next"]);
    server.tick();
    assert_eq!(take(&log), ["third"]);
    server.ticks(20);
    assert!(take(&log).is_empty());
}

#[test]
fn repeated_work_stops_when_it_is_cancelled() {
    let (mut server, ana, log) = clock(|clock, level, line| match line {
        "start" => {
            let timer = level.every(seconds(1), |clock: &mut Clock, level| {
                clock.count += 1;
                clock.note(format!("{} at {}", clock.count, level.now()));
                if clock.count == 3 {
                    let is_cancelled = clock.timer.is_some_and(|timer| level.cancel(timer));
                    clock.note(format!("stopped {is_cancelled}"));
                }
            });
            clock.timer = Some(timer);
        }
        _ => {
            let is_cancelled = clock.timer.is_some_and(|timer| level.cancel(timer));
            clock.note(format!("cancelled {is_cancelled}"));
        }
    });
    server.say(ana, "start");
    server.ticks(100);
    assert_eq!(
        take(&log),
        ["1 at 20", "2 at 40", "3 at 60", "stopped true"]
    );
    server.say(ana, "cancel");
    assert_eq!(take(&log), ["cancelled false"]);
    server.say(ana, "start");
    server.say(ana, "cancel");
    server.ticks(100);
    assert_eq!(take(&log), ["cancelled true"]);
}

#[test]
fn a_far_zone_is_loaded_kept_and_released() {
    const FAR: [i32; 3] = [1_000, GROUND, 1_000];
    let (mut server, ana, log) = clock(|clock, level, line| {
        let far = Zone::between(FAR, [1_040, GROUND + 5, 1_040]);
        if line == "release" {
            level.release(far);
            level.release(far);
            return;
        }
        let stone = level.block("gold_block").unwrap_or_default();
        clock.note(format!("{:?}", level.fill(far, stone)));
        let kept = level.keep_loaded(far, move |clock: &mut Clock, level| {
            clock.note(format!("{:?}", level.fill(far, stone)));
        });
        clock.note(format!("{kept:?}"));
    });
    server.say(ana, "go");
    let not_loaded = Err::<(), _>(EditError::World(WorldError::NotLoaded([62, 62])));
    let expected = [format!("{not_loaded:?}"), "Ok(())".to_owned()];
    assert_eq!(take(&log), expected);
    server.ticks(3);
    assert_eq!(take(&log), ["Ok(())"]);
    fn far(server: &TestServer) -> Option<&str> {
        server.block_at(FAR)
    }
    server.ticks(UNLOAD_INTERVAL_TICKS as u32 * 2);
    assert_eq!(far(&server), Some("minecraft:gold_block"));
    server.say(ana, "release");
    let unsaved = server.level_mut().take_unsaved();
    drop(unsaved);
    server.ticks(UNLOAD_INTERVAL_TICKS as u32 * 2);
    assert!(take(&log).is_empty());
}

#[test]
fn zones_that_are_too_large_change_nothing() {
    let (mut server, ana, log) = clock(|clock, level, _| {
        let air = level.block("air").unwrap_or_default();
        let whole = Zone::between([i32::MIN; 3], [i32::MAX; 3]);
        let tall = Zone::between([0, 60, 0], [3, 400, 3]);
        let edge = Zone::between([0, GROUND, 0], [2_000, GROUND, 0]);
        let wide = Zone::between([-60, -60, -60], [70, 63, 70]);
        for zone in [whole, tall, edge, wide] {
            clock.note(format!("{:?}", level.fill(zone, air)));
        }
        for zone in [whole, edge] {
            let kept = level.keep_loaded(zone, |_: &mut Clock, _| {});
            clock.note(format!("{kept:?}"));
        }
        let row = |z: i32| Zone::between([0, 0, z * 16], [16 * 1_023, 0, z * 16]);
        for z in [40, 40, 41] {
            let kept = level.keep_loaded(row(z), |_: &mut Clock, _| {});
            clock.note(format!("{}", kept.is_ok()));
        }
        level.release(whole);
    });
    server.say(ana, "go");
    let told = take(&log);
    assert!(told[0].contains("OutOfBounds"), "{told:?}");
    assert!(told[1].contains("OutOfBounds"), "{told:?}");
    assert!(told[2].contains("NotLoaded"), "{told:?}");
    let volume = 131 * 131 * 124;
    assert!(volume > MAX_FILLED_BLOCKS);
    assert_eq!(told[3], format!("Err(TooManyBlocks({volume}))"));
    assert_eq!(told[4], "Err(TooManyColumns)");
    assert_eq!(told[5..], ["Ok(())", "false", "false", "false"]);
    assert_eq!(server.block_at([0, GROUND, 0]), Some("minecraft:stone"));
    assert_eq!(MAX_KEPT_COLUMNS, 1_024);
}

#[test]
fn a_cooldown_is_ready_again_after_its_ticks() {
    let mut cooldown = Cooldown::default();
    assert!(cooldown.try_use(100, 20));
    assert!(!cooldown.try_use(119, 20));
    assert_eq!(cooldown.remaining(105), 15);
    assert!(cooldown.try_use(120, 20));
    cooldown.reset();
    assert!(cooldown.try_use(121, u64::MAX));
    assert!(!cooldown.try_use(u64::MAX - 1, 1));
}

#[test]
fn a_zone_released_by_another_answer_is_not_answered() {
    let (mut server, ana, log) = clock(|_, level, _| {
        let [first, second] = [0, 32].map(|x| Zone::between([x, GROUND, 0], [x + 1, GROUND, 1]));
        let kept = [
            level.keep_loaded(first, move |clock: &mut Clock, level| {
                clock.note("first");
                level.release(second);
            }),
            level.keep_loaded(second, |clock: &mut Clock, _| clock.note("second")),
        ];
        assert_eq!(kept, [Ok(()), Ok(())]);
    });
    server.ticks(20);
    server.say(ana, "go");
    server.ticks(5);
    assert_eq!(take(&log), ["first"]);
}

#[test]
fn a_zone_kept_twice_and_released_once_is_answered_once() {
    let (mut server, ana, log) = clock(|_, level, _| {
        let zone = Zone::between([0, GROUND, 0], [1, GROUND, 1]);
        for _ in 0..2 {
            let kept = level.keep_loaded(zone, |clock: &mut Clock, _| clock.note("loaded"));
            assert_eq!(kept, Ok(()));
        }
        level.release(zone);
    });
    server.ticks(20);
    server.say(ana, "go");
    server.ticks(5);
    assert_eq!(take(&log), ["loaded"]);
}
