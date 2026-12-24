use std::collections::VecDeque;
use std::time::Duration;

use xo_player::TICKS_PER_SECOND;

const WINDOW: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub struct TickTimes {
    ticks: VecDeque<(Duration, Duration)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TickSummary {
    pub per_second: f64,
    pub median: Duration,
    pub worst: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldStatus {
    pub players: usize,
    pub columns: usize,
    pub ticks: Option<TickSummary>,
}

impl TickTimes {
    pub fn record(&mut self, started_at: Duration, lasted: Duration) {
        let is_old = |(tick, _): &mut (Duration, Duration)| started_at >= *tick + WINDOW;
        while self.ticks.pop_front_if(is_old).is_some() {}
        self.ticks.push_back((started_at, lasted));
    }

    #[must_use]
    pub fn summary(&self, now: Duration) -> Option<TickSummary> {
        let (first, _) = self.ticks.front()?;
        let mut times: Vec<Duration> = self.ticks.iter().map(|(_, lasted)| *lasted).collect();
        times.sort_unstable();
        let elapsed = now.saturating_sub(*first).as_secs_f64();
        let ticks = u32::try_from(times.len()).unwrap_or(u32::MAX);
        Some(TickSummary {
            per_second: (f64::from(ticks) / elapsed).min(f64::from(TICKS_PER_SECOND)),
            median: *times.get(times.len() / 2)?,
            worst: *times.last()?,
        })
    }
}

impl WorldStatus {
    #[must_use]
    pub fn describe(&self, world: &str) -> String {
        let Self {
            players, columns, ..
        } = self;
        let load = format!("{players} players, {columns} columns");
        let Some(ticks) = self.ticks else {
            return format!("{world}: {load}, no ticks yet");
        };
        let millis = |time: Duration| time.as_secs_f64() * 1_000.0;
        format!(
            "{world}: {load}, {:.1} ticks per second, tick {:.2} ms, worst {:.2} ms",
            ticks.per_second,
            millis(ticks.median),
            millis(ticks.worst),
        )
    }
}

#[must_use]
pub fn uptime(running: Duration) -> String {
    let minutes = running.as_secs() / 60;
    let (days, hours) = (minutes / 1_440, minutes / 60 % 24);
    format!("{days} d {hours} h {} min", minutes % 60)
}

#[cfg(target_os = "linux")]
#[must_use]
pub fn memory_in_use() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
    kilobytes(line)
}

#[cfg(windows)]
#[must_use]
pub fn memory_in_use() -> Option<u64> {
    use std::os::windows::process::CommandExt;

    const NO_WINDOW: u32 = 0x0800_0000;
    let system = std::path::PathBuf::from(std::env::var_os("SystemRoot")?);
    let process = format!("PID eq {}", std::process::id());
    let listed = std::process::Command::new(system.join("System32").join("tasklist.exe"))
        .args(["/FI", &process, "/FO", "CSV", "/NH"])
        .creation_flags(NO_WINDOW)
        .output()
        .ok()?;
    kilobytes(
        String::from_utf8_lossy(&listed.stdout)
            .rsplit("\",\"")
            .next()?,
    )
}

#[cfg(not(any(windows, target_os = "linux")))]
#[must_use]
pub fn memory_in_use() -> Option<u64> {
    None
}

#[cfg(any(windows, target_os = "linux"))]
fn kilobytes(text: &str) -> Option<u64> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    digits.parse::<u64>().ok()?.checked_mul(1_024)
}
