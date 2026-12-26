use std::collections::VecDeque;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::task::{JoinSet, spawn_blocking};
use tokio::time::{Instant, MissedTickBehavior, interval, timeout};

use crate::level::LevelCommand;
use crate::status::{WorldStatus, memory_in_use};
use crate::upkeep::measure_worlds;

pub const MAX_HEALTH_SAMPLES: usize = 360;
pub const MAX_PANEL_REQUEST_BYTES: usize = 8 * 1_024;
const PAGE: &str = include_str!("panel.html");
const SAMPLE_INTERVAL: Duration = Duration::from_secs(10);
const SAMPLES_PER_MEMORY: u32 = 6;
const REQUEST_PATIENCE: Duration = Duration::from_secs(5);
const MAX_VISITS: usize = 16;
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HealthReport {
    pub running: Duration,
    pub memory: Option<u64>,
    pub worlds: Vec<(String, Option<WorldStatus>)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sample {
    at: Duration,
    players: usize,
    worst: Option<Duration>,
}

#[derive(Clone, Debug, Default)]
pub struct Health {
    latest: HealthReport,
    samples: VecDeque<Sample>,
}

impl Health {
    pub fn record(&mut self, report: HealthReport) {
        let answered = || report.worlds.iter().filter_map(|(_, world)| *world);
        let ticks = answered().filter_map(|world| world.ticks);
        if self.samples.len() >= MAX_HEALTH_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(Sample {
            at: report.running,
            players: answered().map(|world| world.players).sum(),
            worst: ticks.map(|ticks| ticks.worst).max(),
        });
        self.latest = report;
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        let number = |value: Option<f64>| value.map_or("null".to_owned(), |it| format!("{it:.2}"));
        let millis = |time: Duration| time.as_secs_f64() * 1_000.0;
        let worlds = self.latest.worlds.iter().map(|(name, world)| {
            let Some(world) = world else {
                return format!(r#"{{"name":"{name}"}}"#);
            };
            let ticks = world.ticks;
            format!(
                r#"{{"name":"{name}","players":{},"chunks":{},"rate":{},"median":{},"worst":{}}}"#,
                world.players,
                world.columns,
                number(ticks.map(|ticks| ticks.per_second)),
                number(ticks.map(|ticks| millis(ticks.median))),
                number(ticks.map(|ticks| millis(ticks.worst))),
            )
        });
        let samples = self.samples.iter().map(|sample| {
            let worst = number(sample.worst.map(millis));
            format!("[{},{},{worst}]", sample.at.as_secs(), sample.players)
        });
        format!(
            r#"{{"running":{},"memory":{},"worlds":[{}],"samples":[{}]}}"#,
            self.latest.running.as_secs(),
            self.latest
                .memory
                .map_or("null".to_owned(), |bytes| bytes.to_string()),
            worlds.collect::<Vec<_>>().join(","),
            samples.collect::<Vec<_>>().join(","),
        )
    }

    #[must_use]
    pub fn answer(&self, request: &str) -> String {
        let mut lines = request.lines();
        let mut words = lines.next().unwrap_or_default().split(' ');
        let (method, path) = (words.next(), words.next());
        let host = lines.find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("host").then(|| value.trim())
        });
        if !host.is_some_and(is_this_computer) {
            return respond("403 Forbidden", "text/plain", "Open it as localhost");
        }
        match (method, path) {
            (Some("GET"), Some("/")) => respond("200 OK", "text/html", PAGE),
            (Some("GET"), Some("/health")) => {
                respond("200 OK", "application/json", &self.to_json())
            }
            (Some("GET"), _) => respond("404 Not Found", "text/plain", "Not found"),
            _ => respond("405 Method Not Allowed", "text/plain", "Only GET"),
        }
    }
}

fn is_this_computer(host: &str) -> bool {
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost")
}

fn respond(status: &str, kind: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: {kind}; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
}

pub(crate) async fn open(port: u16) -> io::Result<TcpListener> {
    TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await
}

pub(crate) async fn show_health(
    listener: TcpListener,
    level: mpsc::WeakSender<LevelCommand>,
    mut is_closing: watch::Receiver<bool>,
) {
    let started = Instant::now();
    let (publisher, health) = watch::channel(Health::default());
    let watching = async {
        let mut ticker = interval(SAMPLE_INTERVAL);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut memory = None;
        let mut turns = (0..SAMPLES_PER_MEMORY).cycle();
        loop {
            ticker.tick().await;
            if turns.next() == Some(0) {
                memory = spawn_blocking(memory_in_use).await.ok().flatten();
            }
            let worlds = measure_worlds(&level).await.unwrap_or_default();
            let named = worlds.into_iter();
            let report = HealthReport {
                running: started.elapsed(),
                memory,
                worlds: named.map(|(name, it)| (name.to_string(), it)).collect(),
            };
            publisher.send_modify(|health| health.record(report));
        }
    };
    let receiving = async {
        let mut visits = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) if visits.len() < MAX_VISITS => {
                        let health = health.clone();
                        visits.spawn(timeout(REQUEST_PATIENCE, attend(stream, health)));
                    }
                    Ok(_) => {}
                    Err(_) => tokio::time::sleep(ACCEPT_RETRY_DELAY).await,
                },
                Some(_) = visits.join_next(), if !visits.is_empty() => {}
            }
        }
    };
    tokio::select! {
        () = watching => {}
        () = receiving => {}
        _ = is_closing.changed() => {}
    }
}

async fn attend(mut stream: TcpStream, health: watch::Receiver<Health>) -> io::Result<()> {
    let mut request = Vec::new();
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let room = MAX_PANEL_REQUEST_BYTES.saturating_sub(request.len());
        let room = u64::try_from(room).unwrap_or_default();
        if (&mut stream).take(room).read_buf(&mut request).await? == 0 {
            return Ok(());
        }
    }
    let answer = health.borrow().answer(&String::from_utf8_lossy(&request));
    stream.write_all(answer.as_bytes()).await?;
    stream.shutdown().await
}
