use std::cmp::Reverse;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{JoinSet, spawn_blocking};
use tokio::time::{Instant, MissedTickBehavior, interval_at, timeout, timeout_at};
use xo_config::{ServerConfig, WorldName};
use xo_player::{Caller, ModuleOptions, OptionPlans, Reply, ServerRequest};
use xo_storage::{Backup, StorageError};

use crate::access::ACCESS_PATH;
use crate::backup_folder::{BackupFolder, NewBackup, can_be_listed, is_inside};
use crate::ledger::{DATA_PATH, LedgerOrder};
use crate::level::{Answers, LevelCommand};
use crate::options::{OPTIONS_FOLDER, read_options};
use crate::status::WorldStatus;
use crate::worlds::WorldOpener;
use crate::{
    CONFIG_PATH, MAX_CONFIG_BYTES, logs, parse_config, private_file, read_settings, status,
};

pub(crate) const WAITING_REQUESTS: usize = 8;
const BACKUPS_FOLDER: &str = "backups";
const MODULES_PATH: &str = "modules.toml";
const CHECK_INTERVAL: Duration = Duration::from_secs(60);
const SAVE_PATIENCE: Duration = Duration::from_secs(60);
const STATUS_PATIENCE: Duration = Duration::from_secs(3);
const LISTED_WORLDS: usize = 10;
const NEEDS_RESTART: &str = "The name, the description, the player limit, the backups, the logs, and the options of the modules are applied. The other changes need a restart";
const NO_ANSWER: &str = "it does not answer";

pub(crate) type Request = (Option<Caller>, ServerRequest);

pub(crate) struct Upkeep {
    pub(crate) level: mpsc::WeakSender<LevelCommand>,
    pub(crate) opener: Arc<WorldOpener>,
    pub(crate) ledger: mpsc::WeakSender<LedgerOrder>,
    pub(crate) settings: watch::Sender<ServerConfig>,
    pub(crate) option_files: Arc<OptionPlans>,
    pub(crate) options: watch::Sender<ModuleOptions>,
    pub(crate) is_closing: watch::Receiver<bool>,
}

struct BackupReport {
    name: String,
    worlds: usize,
    missing: Vec<(WorldName, String)>,
    unread: Vec<io::Error>,
}

struct Copying {
    level: mpsc::WeakSender<LevelCommand>,
    opener: Arc<WorldOpener>,
    ledger: mpsc::WeakSender<LedgerOrder>,
    is_closing: watch::Receiver<bool>,
    keep: usize,
}

impl Upkeep {
    pub(crate) async fn run(mut self, mut requests: mpsc::Receiver<Request>) {
        let mut ticker = interval_at(Instant::now() + CHECK_INTERVAL, CHECK_INTERVAL);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut backups = JoinSet::new();
        let mut last_backup = None;
        let started = Instant::now();
        loop {
            let request = tokio::select! {
                _ = self.is_closing.changed() => break,
                request = requests.recv() => {
                    let Some(request) = request else {
                        break;
                    };
                    request
                }
                Some(made) = backups.join_next(), if !backups.is_empty() => {
                    if !made.unwrap_or(false) {
                        last_backup = None;
                    }
                    continue;
                }
                _ = ticker.tick() => {
                    let interval = self.settings.borrow().backup_minutes;
                    let interval = Duration::from_secs(u64::from(interval) * 60);
                    if !backups.is_empty() || !is_backup_due(interval, last_backup).await {
                        continue;
                    }
                    (None, ServerRequest::BackUp)
                }
            };
            match request {
                (caller, ServerRequest::BackUp) if backups.is_empty() => {
                    last_backup = Some(Instant::now());
                    let copying = Copying {
                        level: self.level.clone(),
                        opener: Arc::clone(&self.opener),
                        ledger: self.ledger.clone(),
                        is_closing: self.is_closing.clone(),
                        keep: usize::from(self.settings.borrow().backups_kept),
                    };
                    let level = self.level.clone();
                    backups.spawn(async move {
                        let result = copying.back_up().await;
                        let is_made = result.is_ok();
                        let caller = caller.unwrap_or(Caller::Console);
                        answer(&level, caller, report(result)).await;
                        is_made
                    });
                }
                (Some(caller), ServerRequest::BackUp) => {
                    let replies = vec![Reply::failed("A backup is already being made")];
                    answer(&self.level, caller, replies).await;
                }
                (Some(caller), ServerRequest::Status) => {
                    let level = self.level.clone();
                    tokio::spawn(async move {
                        let replies = tell_status(&level, started.elapsed()).await;
                        answer(&level, caller, replies).await;
                    });
                }
                (Some(caller), ServerRequest::Reload) => {
                    let reply = self.reload().await;
                    answer(&self.level, caller, vec![reply]).await;
                }
                (None, _) => {}
            }
        }
        while backups.join_next().await.is_some() {}
    }

    async fn reload(&self) -> Reply {
        let files = Arc::clone(&self.option_files);
        let read = spawn_blocking(move || {
            Ok((parse_config(Path::new(CONFIG_PATH))?, read_options(&files)?))
        });
        let (written, options) = match read.await.map_err(io::Error::other).flatten() {
            Ok(read) => read,
            Err(err) => return Reply::failed(format!("Nothing changed: {err}")),
        };
        let (settings, needs_restart) = self.settings.borrow().reload(written);
        if let Some(level) = self.level.upgrade() {
            let limit = usize::from(settings.max_players);
            let _ = level.send(LevelCommand::LimitPlayers(limit)).await;
        }
        logs::keep(settings.logs_kept);
        self.settings.send_replace(settings);
        self.options.send_replace(options);
        if needs_restart {
            Reply::failed(NEEDS_RESTART)
        } else {
            Reply::done(if self.option_files.is_empty() {
                format!("{CONFIG_PATH} is applied")
            } else {
                format!("{CONFIG_PATH} and the options of the modules are applied")
            })
        }
    }
}

impl Copying {
    async fn back_up(self) -> Result<BackupReport, io::Error> {
        let answers = ask(&self.level, LevelCommand::BackUp).await;
        let answers = answers.ok_or_else(|| io::Error::other("the server is closing"))?;
        let mut worlds = Vec::new();
        for (name, answer) in answers {
            let world = match timeout(SAVE_PATIENCE, answer).await {
                Ok(Ok(world)) => world.map_err(|err| err.to_string()),
                Ok(Err(_)) | Err(_) => Err(NO_ANSWER.to_owned()),
            };
            worlds.push((name, world));
        }
        let data = self.back_up_data().await?;
        let copied = spawn_blocking(move || self.copy(worlds, data)).await;
        copied.map_err(io::Error::other).flatten()
    }

    async fn back_up_data(&self) -> Result<Option<Backup>, io::Error> {
        let closed = || io::Error::other("the data of the modules does not answer");
        let (taker, data) = oneshot::channel();
        let ledger = self.ledger.upgrade().ok_or_else(closed)?;
        ledger
            .try_send(LedgerOrder::BackUp(taker))
            .map_err(|_| closed())?;
        drop(ledger);
        let data = timeout(SAVE_PATIENCE, data).await;
        let data = data.map_err(|_| closed())?.map_err(|_| closed())?;
        data.map_err(io::Error::other)
    }

    fn copy(
        &self,
        mut worlds: Vec<(WorldName, Result<Backup, String>)>,
        data: Option<Backup>,
    ) -> Result<BackupReport, io::Error> {
        for (name, file) in self.opener.files()? {
            let is_open = worlds.iter().any(|(open, _)| *open == name);
            if !is_open && file.try_exists()? {
                let world = Backup::of_closed(&file).map_err(|err| err.to_string());
                worlds.push((name, world));
            }
        }
        let mut files: Vec<PathBuf> = worlds.iter().map(|(name, _)| self.place(name)).collect();
        let access = Path::new(ACCESS_PATH);
        if access.try_exists()? {
            files.push(access.to_owned());
        }
        if data.is_some() {
            files.push(DATA_PATH.into());
        }
        let (settings, unread) = settings_to_copy()?;
        files.extend(settings.iter().map(|(file, _)| file.clone()));
        let folder = BackupFolder::new(BACKUPS_FOLDER.into());
        let backup = folder.begin(SystemTime::now(), &files)?;
        let filled = self
            .fill(&backup, &worlds, data.as_ref())
            .and_then(|missing| write_settings(&backup, &settings).map(|()| missing));
        let missing = match filled {
            Ok(missing) => missing,
            Err(err) => {
                backup.abandon();
                return Err(err);
            }
        };
        let name = backup.finish()?;
        if let Err(err) = folder.prune(self.keep) {
            tracing::warn!(%err, "old backups not removed");
        }
        Ok(BackupReport {
            name,
            worlds: worlds.len() - missing.len(),
            missing,
            unread,
        })
    }

    fn fill(
        &self,
        backup: &NewBackup,
        worlds: &[(WorldName, Result<Backup, String>)],
        data: Option<&Backup>,
    ) -> Result<Vec<(WorldName, String)>, io::Error> {
        let mut missing = Vec::new();
        for (name, world) in worlds {
            let place = backup.place_for(&self.place(name))?;
            let copied = match world {
                Ok(world) => world.write(&place, || *self.is_closing.borrow()),
                Err(reason) => {
                    missing.push((name.clone(), reason.clone()));
                    continue;
                }
            };
            match copied {
                Ok(()) => {}
                Err(StorageError::Interrupted) => {
                    return Err(io::Error::other(StorageError::Interrupted));
                }
                Err(err) => {
                    if place.try_exists()? {
                        std::fs::remove_file(&place)?;
                    }
                    missing.push((name.clone(), err.to_string()));
                }
            }
        }
        if let Some((_, reason)) = missing.iter().find(|(name, _)| name.is_main()) {
            return Err(io::Error::other(format!("the main world: {reason}")));
        }
        if let Some(data) = data {
            let place = backup.place_for(Path::new(DATA_PATH))?;
            data.write(&place, || *self.is_closing.borrow())
                .map_err(|err| io::Error::other(format!("the data of the modules: {err}")))?;
        }
        let access = Path::new(ACCESS_PATH);
        if access.try_exists()? {
            private_file::write(&backup.place_for(access)?, &std::fs::read(access)?)?;
        }
        Ok(missing)
    }

    fn place(&self, name: &WorldName) -> PathBuf {
        let file = self.opener.file_of(name);
        if is_inside(&file) && file.to_str().is_some() {
            file
        } else {
            PathBuf::from(format!("{name}.{}", xo_config::WORLD_EXTENSION))
        }
    }
}

type Settings = Vec<(PathBuf, String)>;

fn settings_to_copy() -> Result<(Settings, Vec<io::Error>), io::Error> {
    let mut files = vec![PathBuf::from(CONFIG_PATH), PathBuf::from(MODULES_PATH)];
    match std::fs::read_dir(OPTIONS_FOLDER) {
        Ok(entries) => {
            for entry in entries {
                files.push(Path::new(OPTIONS_FOLDER).join(entry?.file_name()));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let is_toml = |file: &PathBuf| file.extension().is_some_and(|end| end == "toml");
    files.retain(|file| is_toml(file) && can_be_listed(file) && file.is_file());
    let mut settings = Vec::new();
    let mut unread = Vec::new();
    for file in files {
        match read_settings(&file, MAX_CONFIG_BYTES) {
            Ok(content) => settings.push((file, content)),
            Err(err) => unread.push(err),
        }
    }
    Ok((settings, unread))
}

fn write_settings(backup: &NewBackup, settings: &Settings) -> Result<(), io::Error> {
    for (file, content) in settings {
        private_file::write(&backup.place_for(file)?, content.as_bytes())?;
    }
    Ok(())
}

async fn is_backup_due(interval: Duration, last: Option<Instant>) -> bool {
    if interval.is_zero() {
        return false;
    }
    if let Some(last) = last {
        return last.elapsed() >= interval;
    }
    let newest = spawn_blocking(|| BackupFolder::new(BACKUPS_FOLDER.into()).newest());
    match newest.await.map_err(io::Error::other).flatten() {
        Ok(Some(newest)) => newest.elapsed().map_or(true, |age| age >= interval),
        Ok(None) => true,
        Err(err) => {
            tracing::warn!(%err, "the folder of backups is not readable");
            true
        }
    }
}

fn report(result: Result<BackupReport, io::Error>) -> Vec<Reply> {
    let report = match result {
        Ok(report) => report,
        Err(err) => return vec![Reply::failed(format!("No backup was made: {err}"))],
    };
    let BackupReport { name, worlds, .. } = report;
    let noun = if worlds == 1 { "world" } else { "worlds" };
    let text = format!("Backup {name} finished, with {worlds} {noun}");
    let missing = report.missing.into_iter();
    let missing = missing.map(|(name, reason)| {
        Reply::failed(format!("The world {name} is not in the backup: {reason}"))
    });
    let unread = report.unread.into_iter();
    let unread = unread.map(|err| Reply::failed(format!("Not in the backup: {err}")));
    std::iter::once(Reply::done(text))
        .chain(missing)
        .chain(unread)
        .collect()
}

async fn tell_status(level: &mpsc::WeakSender<LevelCommand>, running: Duration) -> Vec<Reply> {
    let memory = spawn_blocking(status::memory_in_use);
    let memory = match timeout(STATUS_PATIENCE, memory).await {
        Ok(Ok(Some(bytes))) => format!(", {} MB of memory", bytes / (1_024 * 1_024)),
        _ => String::new(),
    };
    let running = status::uptime(running);
    let mut replies = vec![Reply::done(format!("Running for {running}{memory}"))];
    let Some(measured) = measure_worlds(level).await else {
        replies.push(Reply::failed("The main world does not answer"));
        return replies;
    };
    let mut worlds = Vec::new();
    for (name, status) in measured {
        match status {
            Some(status) => worlds.push((name, status)),
            None => replies.push(Reply::failed(format!("{name}: {NO_ANSWER}"))),
        }
    }
    worlds.sort_by_key(|(_, world)| Reverse(world.ticks.map(|ticks| ticks.median)));
    let hidden = worlds.len().saturating_sub(LISTED_WORLDS);
    let listed = worlds.iter().take(LISTED_WORLDS);
    replies.extend(listed.map(|(name, world)| Reply::done(world.describe(name.as_str()))));
    if hidden > 0 {
        replies.push(Reply::done(format!(
            "{hidden} more worlds, all of them faster"
        )));
    }
    replies
}

pub(crate) async fn measure_worlds(
    level: &mpsc::WeakSender<LevelCommand>,
) -> Option<Vec<(WorldName, Option<WorldStatus>)>> {
    let answers = timeout(STATUS_PATIENCE, ask(level, LevelCommand::Measure)).await;
    let deadline = Instant::now() + STATUS_PATIENCE;
    let mut worlds = Vec::new();
    for (name, answer) in answers.ok()?? {
        let status = timeout_at(deadline, answer).await.ok();
        worlds.push((name, status.and_then(Result::ok)));
    }
    Some(worlds)
}

async fn ask<T>(
    level: &mpsc::WeakSender<LevelCommand>,
    question: impl FnOnce(oneshot::Sender<Answers<T>>) -> LevelCommand,
) -> Option<Answers<T>> {
    let (sender, answers) = oneshot::channel();
    level.upgrade()?.send(question(sender)).await.ok()?;
    answers.await.ok()
}

async fn answer(level: &mpsc::WeakSender<LevelCommand>, caller: Caller, replies: Vec<Reply>) {
    if let Some(level) = level.upgrade() {
        let _ = level.send(LevelCommand::Answer { caller, replies }).await;
    }
}
