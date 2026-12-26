use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread;
use std::time::{Duration, SystemTime};

use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use crate::{private_file, stamp};

pub const MAX_LOG_BYTES: u64 = 100 * 1024 * 1024;
const FULL: &[u8] = b"the log of this day is full, the rest is only in the terminal\n";
const WAITING_LINES: usize = 4_096;
const RETRY_DELAY: Duration = Duration::from_secs(60);
const FINISH_GRACE: Duration = Duration::from_secs(2);
const EXTENSION: &str = ".log";
const NEXT_LINE: &str = "\n    | ";
const ESCAPE: char = '\u{1b}';

static WRITER: OnceLock<SyncSender<Entry>> = OnceLock::new();
static TERMINAL: OnceLock<SyncSender<Entry>> = OnceLock::new();
static LOST_LINES: AtomicU64 = AtomicU64::new(0);

enum Entry {
    Line(String),
    Keep(u16),
    Finish(SyncSender<()>),
}

pub struct LogFolder {
    path: PathBuf,
    keep: u16,
    today: Option<Today>,
    retry_at: Option<SystemTime>,
}

struct Today {
    name: String,
    file: File,
    bytes: u64,
}

impl LogFolder {
    #[must_use]
    pub fn new(path: PathBuf, keep: u16) -> Self {
        Self {
            path,
            keep,
            today: None,
            retry_at: None,
        }
    }

    pub fn keep(&mut self, days: u16) {
        self.keep = days;
        self.today = None;
        self.retry_at = None;
    }

    pub fn write(&mut self, line: &str, now: SystemTime) -> Result<(), io::Error> {
        if self.keep == 0 || self.retry_at.is_some_and(|retry_at| now < retry_at) {
            return Ok(());
        }
        let written = self.try_write(line.as_bytes(), now);
        self.retry_at = None;
        if written.is_err() {
            self.today = None;
            self.retry_at = now.checked_add(RETRY_DELAY);
        }
        written
    }

    fn try_write(&mut self, line: &[u8], now: SystemTime) -> Result<(), io::Error> {
        let name = format!("{}{EXTENSION}", stamp::day(now));
        let today = match self.today.take() {
            Some(today) if today.name == name => today,
            _ => self.open(name)?,
        };
        let today = self.today.insert(today);
        if today.bytes >= MAX_LOG_BYTES {
            return Ok(());
        }
        let bytes = today.bytes + line.len() as u64;
        if bytes >= MAX_LOG_BYTES {
            today.bytes = MAX_LOG_BYTES;
            return today.file.write_all(FULL);
        }
        today.bytes = bytes;
        today.file.write_all(line)
    }

    fn open(&self, name: String) -> Result<Today, io::Error> {
        fs::create_dir_all(&self.path)?;
        let mut options = OpenOptions::new();
        let options = options.append(true).create(true);
        let path = self.path.join(&name);
        let file = options.open(&path)?;
        private_file::protect(&path)?;
        let bytes = file.metadata()?.len();
        self.prune(&name)?;
        Ok(Today { name, file, bytes })
    }

    fn prune(&self, today: &str) -> Result<(), io::Error> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.path)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let is_ours = name.strip_suffix(EXTENSION).is_some_and(stamp::is_day);
            if is_ours && name != today && entry.file_type()?.is_file() {
                names.push(name);
            }
        }
        names.sort_unstable();
        let excess = (names.len() + 1).saturating_sub(usize::from(self.keep));
        for name in names.iter().take(excess) {
            fs::remove_file(self.path.join(name))?;
        }
        Ok(())
    }
}

#[must_use]
pub fn one_entry(event: &str, has_colours: bool) -> String {
    let event = event.strip_suffix('\n').unwrap_or(event);
    let mut entry = String::with_capacity(event.len() + 1);
    for letter in event.chars() {
        match letter {
            '\n' => entry.push_str(NEXT_LINE),
            ESCAPE if has_colours => entry.push(letter),
            '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
                entry.push(' ');
            }
            _ if letter.is_control() => entry.push(' '),
            _ => entry.push(letter),
        }
    }
    entry.push('\n');
    entry
}

struct Terminal;

impl Write for Terminal {
    fn write(&mut self, event: &[u8]) -> Result<usize, io::Error> {
        let entry = one_entry(&String::from_utf8_lossy(event), true);
        if let Some(terminal) = TERMINAL.get() {
            let _ = terminal.try_send(Entry::Line(entry));
        } else {
            show(&entry)?;
        }
        Ok(event.len())
    }

    fn flush(&mut self) -> Result<(), io::Error> {
        io::stdout().lock().flush()
    }
}

fn show(entry: &str) -> Result<(), io::Error> {
    let mut terminal = io::stdout().lock();
    terminal.write_all(entry.as_bytes())?;
    terminal.flush()
}

struct Waiting;

impl Write for Waiting {
    fn write(&mut self, event: &[u8]) -> Result<usize, io::Error> {
        if let Some(writer) = WRITER.get() {
            let entry = one_entry(&String::from_utf8_lossy(event), false);
            if writer.try_send(Entry::Line(entry)).is_err() {
                LOST_LINES.fetch_add(1, Ordering::Relaxed);
            }
        }
        Ok(event.len())
    }

    fn flush(&mut self) -> Result<(), io::Error> {
        Ok(())
    }
}

pub fn start_logs() {
    let level = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let terminal = tracing_subscriber::fmt::layer().with_writer(|| Terminal);
    let file = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(|| Waiting);
    let _ = tracing_subscriber::registry()
        .with(level)
        .with(terminal)
        .with(file)
        .try_init();
}

pub(crate) fn write_files(folder: LogFolder) -> Result<(), io::Error> {
    let (writer, entries) = sync_channel(WAITING_LINES);
    thread::Builder::new()
        .name("logs".to_owned())
        .spawn(move || run(folder, &entries))?;
    let _ = WRITER.set(writer);
    let (terminal, entries) = sync_channel(WAITING_LINES);
    thread::Builder::new()
        .name("terminal".to_owned())
        .spawn(move || run_terminal(&entries))?;
    let _ = TERMINAL.set(terminal);
    Ok(())
}

pub(crate) fn keep(days: u16) {
    if let Some(writer) = WRITER.get()
        && writer.try_send(Entry::Keep(days)).is_err()
    {
        tracing::warn!("the days of logs to keep did not change, type `reload` again");
    }
}

pub(crate) fn finish() {
    for output in [&WRITER, &TERMINAL] {
        let (written, all_written) = sync_channel(1);
        if let Some(output) = output.get()
            && output.try_send(Entry::Finish(written)).is_ok()
        {
            let _ = all_written.recv_timeout(FINISH_GRACE);
        }
    }
}

fn run_terminal(entries: &Receiver<Entry>) {
    while let Ok(entry) = entries.recv() {
        match entry {
            Entry::Line(line) => {
                let _ = show(&line);
            }
            Entry::Finish(written) => {
                let _ = written.send(());
            }
            Entry::Keep(_) => {}
        }
    }
}

fn run(mut folder: LogFolder, entries: &Receiver<Entry>) {
    while let Ok(entry) = entries.recv() {
        let line = match entry {
            Entry::Line(line) => line,
            Entry::Keep(days) => {
                folder.keep(days);
                continue;
            }
            Entry::Finish(written) => {
                let _ = written.send(());
                continue;
            }
        };
        let now = SystemTime::now();
        let lost = LOST_LINES.swap(0, Ordering::Relaxed);
        let mut written = Ok(());
        if lost > 0 {
            written = folder.write(&format!("{lost} lines are missing here\n"), now);
        }
        if let Err(err) = written.and_then(|()| folder.write(&line, now)) {
            tracing::warn!(%err, "the log file is not written, trying again in a minute");
        }
    }
}
