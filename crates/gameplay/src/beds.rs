use xo_player::{Bed, Control, Level, Module, PlayerId, Weather};
use xo_protocol::{GameMode, GamePacket, Text};

const TICKS_PER_DAY: i64 = 24_000;
const TICKS_TO_MORNING: u32 = 100;
const CLEAR_NIGHT: std::ops::Range<i64> = 12_542..23_460;
const RAINY_NIGHT: std::ops::Range<i64> = 12_010..23_992;
const REACH: [f32; 3] = [3.0, 2.0, 3.0];
const TOO_FAR: &str = "%tile.bed.tooFar";
const BLOCKED: &str = "%tile.bed.obstructed";
const OCCUPIED: &str = "%tile.bed.occupied";
const NO_SLEEP: &str = "%tile.bed.noSleep";
const HOME_SET: &str = "%tile.bed.respawnSet";

#[derive(Default)]
pub struct Beds {
    ticks_asleep: u32,
}

#[must_use]
pub fn module() -> Beds {
    Beds::default()
}

impl Module for Beds {
    type Player = ();

    fn used(&mut self, level: &mut Control<'_, Self>, id: PlayerId, position: [i32; 3]) {
        let Some(bed) = level.bed(position) else {
            return;
        };
        let is_night = is_time_to_sleep(level);
        let Some(mut player) = level.player(id) else {
            return;
        };
        let Some(session) = player.session().filter(|session| session.is_alive()) else {
            return;
        };
        if session.bed().is_some() {
            return;
        }
        let refusal = if !is_near(session.position(), bed) {
            Some(TOO_FAR)
        } else if bed.is_blocked {
            Some(BLOCKED)
        } else {
            None
        };
        if let Some(refusal) = refusal {
            player.send(line(refusal));
            return;
        }
        if player.live_at_bed(position) {
            player.send(line(HOME_SET));
        }
        if !is_night {
            player.send(line(NO_SLEEP));
        } else if bed.sleeper.is_some() {
            player.send(line(OCCUPIED));
        } else {
            player.sleep(position);
        }
    }

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        let mut asleep = Vec::new();
        let mut awake = 0;
        for id in level.players() {
            let shared: &Level = level;
            match shared.player(id) {
                Some(session) if session.bed().is_some() => asleep.push(id),
                Some(session)
                    if session.game_mode() != GameMode::Spectator && !Level::is_puppet(id) =>
                {
                    awake += 1;
                }
                _ => {}
            }
        }
        if asleep.is_empty() {
            self.ticks_asleep = 0;
            return;
        }
        let is_day = !is_time_to_sleep(level);
        self.ticks_asleep = if awake == 0 { self.ticks_asleep + 1 } else { 0 };
        let is_over = self.ticks_asleep >= TICKS_TO_MORNING;
        if is_over {
            self.ticks_asleep = 0;
            begin_day(level);
        }
        if is_over || is_day {
            for id in asleep {
                if let Some(mut player) = level.player(id) {
                    player.wake();
                }
            }
        }
    }
}

fn begin_day(level: &mut Control<'_, Beds>) {
    if level.has_daylight_cycle() {
        let day = level.time().div_euclid(TICKS_PER_DAY);
        level.set_time(day.saturating_add(1).saturating_mul(TICKS_PER_DAY));
    }
    level.set_weather(Weather::Clear);
}

fn is_time_to_sleep(level: &Level) -> bool {
    let time = level.time().rem_euclid(TICKS_PER_DAY);
    match level.weather() {
        Weather::Clear => CLEAR_NIGHT.contains(&time),
        Weather::Rain => RAINY_NIGHT.contains(&time),
        Weather::Thunder => true,
    }
}

#[allow(clippy::cast_precision_loss)]
fn is_near(position: [f32; 3], bed: Bed) -> bool {
    [bed.head, bed.foot].into_iter().any(|half| {
        let centre = half.map(|axis| axis as f32 + 0.5);
        let mut axes = position.iter().zip(centre).zip(REACH);
        axes.all(|((axis, centre), reach)| (axis - centre).abs() <= reach)
    })
}

fn line(key: &'static str) -> GamePacket {
    GamePacket::Text(Text::Translation {
        key,
        parameters: Vec::new(),
    })
}
