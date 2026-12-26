use std::collections::BTreeMap;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::spawn_blocking;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep};
use xo_config::{AccessList, WorldName};
use xo_player::{
    Caller, DataAnswer, Dispatch, HallOrder, JournalEntry, Level, LevelEvent,
    MAX_WAITING_DATA_REQUESTS, ModuleOptions, Order, PlayerId, PlayerProfile, Reply, Report,
    TICKS_PER_SECOND, clean_message, join_packets,
};
use xo_protocol::GamePacket;
use xo_storage::{Backup, StorageError};
use xo_world::Generator;

use crate::generator::GeneratorPool;
use crate::halls::Mailbox;
use crate::ledger::{LedgerOrder, ask_ledger};
use crate::server_closed;
use crate::status::{TickTimes, WorldStatus};
use crate::storage::{
    BackupTaker, Borrower, STORAGE_REQUESTS, StorageReply, StorageRequest, run_copy, run_storage,
};
use crate::upkeep::Request;
use crate::worlds::{OpenWorld, WorldOpener, WorldStorage};

pub(crate) const LEVEL_COMMANDS: usize = 4_096;
const WORLD_ORDERS: usize = 4_096;
const TICK_INTERVAL: Duration = Duration::from_millis(1_000 / TICKS_PER_SECOND as u64);
const CLOSING_SAVE_ATTEMPTS: u32 = 5;
const CLOSING_SAVE_DELAY: Duration = Duration::from_secs(2);
const CLOSING_WORLDS_GRACE: Duration = Duration::from_secs(20);

pub(crate) struct Events {
    sender: mpsc::Sender<LevelEvent>,
    allowed_chunks: watch::Receiver<u64>,
    sent_chunks: u64,
}

impl Events {
    pub(crate) fn new(
        sender: mpsc::Sender<LevelEvent>,
        allowed_chunks: watch::Receiver<u64>,
    ) -> Self {
        Self {
            sender,
            allowed_chunks,
            sent_chunks: 0,
        }
    }

    fn send(&mut self, event: LevelEvent) -> bool {
        if let LevelEvent::Packets(packets) = &event {
            let chunks = packets.iter();
            let chunks = chunks.filter(|packet| matches!(packet, GamePacket::LevelChunk(_)));
            self.sent_chunks += chunks.count() as u64;
        }
        self.sender.try_send(event).is_ok()
    }

    fn chunk_allowance(&self) -> usize {
        let allowed = *self.allowed_chunks.borrow();
        usize::try_from(allowed.saturating_sub(self.sent_chunks)).unwrap_or(usize::MAX)
    }
}

pub(crate) type Route = Option<mpsc::Sender<LevelCommand>>;

pub(crate) type Answers<T> = Vec<(WorldName, oneshot::Receiver<T>)>;

pub(crate) enum LevelCommand {
    Join {
        id: PlayerId,
        profile: Box<PlayerProfile>,
        events: Events,
        route: watch::Sender<Route>,
    },
    Packet {
        id: PlayerId,
        packet: GamePacket,
    },
    Latency {
        id: PlayerId,
        latency: Duration,
    },
    Leave {
        id: PlayerId,
    },
    Console(String),
    BackUp(oneshot::Sender<Answers<Result<Backup, StorageError>>>),
    Measure(oneshot::Sender<Answers<WorldStatus>>),
    LimitPlayers(usize),
    Answer {
        caller: Caller,
        replies: Vec<Reply>,
    },
    Hear {
        world: WorldName,
        report: Report,
        events: Option<Events>,
    },
    Opened {
        name: WorldName,
        world: Result<Box<OpenWorld>, io::Error>,
    },
    Ended(WorldName),
    Close,
}

pub(crate) enum Instruction {
    Follow {
        order: Order,
        events: Option<Events>,
    },
    Lend(Borrower),
    BackUp(BackupTaker),
    Measure(oneshot::Sender<WorldStatus>),
}

struct OtherWorld {
    orders: mpsc::Sender<Instruction>,
    commands: mpsc::Sender<LevelCommand>,
}

pub(crate) struct Hub {
    pub(crate) mailboxes: Vec<Mailbox>,
    pub(crate) hall_orders: mpsc::Receiver<(usize, HallOrder)>,
    pub(crate) opener: Arc<WorldOpener>,
    pub(crate) ledger: mpsc::Sender<LedgerOrder>,
    pub(crate) generators: GeneratorPool,
    pub(crate) requests: mpsc::Sender<Request>,
    pub(crate) options: watch::Receiver<ModuleOptions>,
    pub(crate) commands: mpsc::Sender<LevelCommand>,
    pub(crate) online: watch::Sender<u32>,
    pub(crate) stop: mpsc::Sender<()>,
    pub(crate) access: watch::Sender<AccessList>,
    pub(crate) open_worlds: mpsc::Sender<()>,
}

struct MainRole {
    hub: Hub,
    worlds: BTreeMap<WorldName, OtherWorld>,
    routes: BTreeMap<PlayerId, watch::Sender<Route>>,
    gives_up_at: Option<Instant>,
}

struct OtherRole {
    main: mpsc::Sender<LevelCommand>,
}

enum Role {
    Main(MainRole),
    Other(OtherRole),
}

struct LevelTask {
    level: Level,
    role: Role,
    players: BTreeMap<PlayerId, Events>,
    storage: mpsc::Sender<StorageRequest>,
    ledger: mpsc::Sender<LedgerOrder>,
    data_answers: mpsc::Sender<(u64, DataAnswer)>,
    data: mpsc::Receiver<(u64, DataAnswer)>,
    options: watch::Receiver<ModuleOptions>,
    borrowers: Vec<Borrower>,
    backup_takers: Vec<BackupTaker>,
    out: Vec<(PlayerId, LevelEvent)>,
    is_closing: bool,
    failed_saves: u32,
    started_at: Instant,
    tick_times: TickTimes,
}

struct StorageLink {
    requests: mpsc::Sender<StorageRequest>,
    replies: mpsc::Receiver<StorageReply>,
    thread: std::thread::JoinHandle<()>,
}

pub(crate) fn start_main(
    main: OpenWorld,
    others: Vec<OpenWorld>,
    hub: Hub,
    commands: mpsc::Receiver<LevelCommand>,
) -> Result<oneshot::Receiver<()>, io::Error> {
    let OpenWorld { level, storage } = main;
    let seed = level.world().seed();
    let generator = Arc::clone(level.world().generator());
    let link = start_storage(storage, seed, generator, &hub.opener, &hub.generators)?;
    let ledger = hub.ledger.clone();
    let options = hub.options.clone();
    let role = MainRole {
        hub,
        worlds: BTreeMap::new(),
        routes: BTreeMap::new(),
        gives_up_at: None,
    };
    let mut task = LevelTask::new(level, Role::Main(role), link.requests, ledger, options);
    for world in others {
        task.add_world(world)?;
    }
    let (_, orders) = mpsc::channel(1);
    run_apart(task, commands, orders, link.replies, link.thread)
}

fn start_storage(
    storage: WorldStorage,
    seed: u64,
    generator: Arc<dyn Generator>,
    opener: &WorldOpener,
    generators: &GeneratorPool,
) -> Result<StorageLink, io::Error> {
    let (requests, received) = mpsc::channel(STORAGE_REQUESTS);
    let (answers, replies) = mpsc::channel(STORAGE_REQUESTS);
    let catalog = opener.catalog().clone();
    let generators = generators.clone();
    let thread = std::thread::Builder::new()
        .name("storage".to_owned())
        .spawn(move || match storage {
            WorldStorage::File(mut storage) => {
                run_storage(
                    &mut storage,
                    &catalog,
                    seed,
                    &generator,
                    &generators,
                    received,
                    &answers,
                );
            }
            WorldStorage::Copy(snapshot) => {
                run_copy(&snapshot, seed, &generator, &generators, received, &answers);
            }
        })?;
    Ok(StorageLink {
        requests,
        replies,
        thread,
    })
}

fn run_apart(
    task: LevelTask,
    commands: mpsc::Receiver<LevelCommand>,
    orders: mpsc::Receiver<Instruction>,
    replies: mpsc::Receiver<StorageReply>,
    storage: std::thread::JoinHandle<()>,
) -> Result<oneshot::Receiver<()>, io::Error> {
    let runtime = Handle::current();
    let (ended, has_ended) = oneshot::channel();
    std::thread::Builder::new()
        .name(format!("world {}", task.level.name()))
        .spawn(move || {
            let storage = ClosingStorage(Some(storage));
            let mut task = task;
            let mut replies = replies;
            let run = task.run(commands, orders, &mut replies);
            if catch_unwind(AssertUnwindSafe(|| runtime.block_on(run))).is_err() {
                tracing::error!(world = %task.level.name(), "the world failed, saving what it had");
                let rescue = task.rescue(&mut replies);
                if catch_unwind(AssertUnwindSafe(|| runtime.block_on(rescue))).is_err() {
                    tracing::error!("the latest changes of the world could not be saved");
                }
            }
            drop(task);
            drop(storage);
            let _ = ended.send(());
        })?;
    Ok(has_ended)
}

struct ClosingStorage(Option<std::thread::JoinHandle<()>>);

impl Drop for ClosingStorage {
    fn drop(&mut self) {
        if self.0.take().is_some_and(|thread| thread.join().is_err()) {
            tracing::error!("the storage stopped before the world was closed");
        }
    }
}

fn start_other(world: OpenWorld, hub: &Hub) -> Result<OtherWorld, io::Error> {
    let OpenWorld { level, storage } = world;
    let name = level.name().clone();
    let seed = level.world().seed();
    let generator = Arc::clone(level.world().generator());
    let link = start_storage(storage, seed, generator, &hub.opener, &hub.generators)?;
    let (orders, received_orders) = mpsc::channel(WORLD_ORDERS);
    let (commands, received) = mpsc::channel(LEVEL_COMMANDS);
    let main = hub.commands.clone();
    let role = OtherRole { main: main.clone() };
    let task = LevelTask::new(
        level,
        Role::Other(role),
        link.requests,
        hub.ledger.clone(),
        hub.options.clone(),
    );
    let ended = run_apart(task, received, received_orders, link.replies, link.thread)?;
    let still_open = hub.open_worlds.clone();
    tokio::spawn(async move {
        if ended.await.is_ok() {
            tracing::info!(world = %name, "world closed");
        } else {
            tracing::error!(world = %name, "the world stopped before it was saved");
        }
        drop(still_open);
        let _ = main.send(LevelCommand::Ended(name)).await;
    });
    Ok(OtherWorld { orders, commands })
}

impl LevelTask {
    fn new(
        mut level: Level,
        role: Role,
        storage: mpsc::Sender<StorageRequest>,
        ledger: mpsc::Sender<LedgerOrder>,
        mut options: watch::Receiver<ModuleOptions>,
    ) -> Self {
        level.share_options(options.borrow_and_update().clone());
        let (data_answers, data) = mpsc::channel(MAX_WAITING_DATA_REQUESTS);
        Self {
            level,
            role,
            players: BTreeMap::new(),
            storage,
            ledger,
            data_answers,
            data,
            options,
            borrowers: Vec::new(),
            backup_takers: Vec::new(),
            out: Vec::new(),
            is_closing: false,
            failed_saves: 0,
            started_at: Instant::now(),
            tick_times: TickTimes::default(),
        }
    }

    fn add_world(&mut self, mut world: OpenWorld) -> Result<(), io::Error> {
        self.level.introduce(&mut world.level);
        let name = world.level.name().clone();
        if let Role::Main(main) = &mut self.role {
            main.worlds
                .insert(name.clone(), start_other(world, &main.hub)?);
            self.level.add_world(name, &mut self.out);
        }
        Ok(())
    }

    async fn run(
        &mut self,
        mut commands: mpsc::Receiver<LevelCommand>,
        mut orders: mpsc::Receiver<Instruction>,
        replies: &mut mpsc::Receiver<StorageReply>,
    ) {
        let mut ticker = interval(TICK_INTERVAL);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let is_main = matches!(self.role, Role::Main(_));
        self.level.start(&mut self.out);
        loop {
            let mut ticked_at = None;
            tokio::select! {
                reply = replies.recv() => {
                    let Some(reply) = reply else {
                        tracing::error!(world = %self.level.name(), "the storage stopped");
                        return;
                    };
                    self.hear_storage(reply).await;
                }
                Some(answer) = self.data.recv(), if !self.is_closing => {
                    let mut answers = vec![answer];
                    answers.extend(std::iter::from_fn(|| self.data.try_recv().ok()));
                    self.level.answer_data_requests(answers, &mut self.out);
                }
                Some((hall, order)) = next_hall_order(&mut self.role), if !self.is_closing => {
                    self.level.follow_hall(hall, order, &mut self.out);
                }
                Ok(()) = self.options.changed(), if !self.is_closing => {
                    let options = self.options.borrow_and_update().clone();
                    self.level.change_options(options, &mut self.out);
                }
                order = orders.recv(), if !is_main && !self.is_closing => {
                    self.follow(order);
                }
                command = commands.recv(), if !self.is_closing => {
                    self.obey(command);
                }
                _ = ticker.tick(), if !self.is_closing => {
                    ticked_at = Some(self.started_at.elapsed());
                    self.tick();
                }
            }
            self.deliver().await;
            if let Some(ticked_at) = ticked_at {
                let lasted = self.started_at.elapsed().saturating_sub(ticked_at);
                self.tick_times.record(ticked_at, lasted);
            }
            self.report();
            if !self.ask_storage() {
                tracing::error!(world = %self.level.name(), "the storage does not answer");
                return;
            }
            if self.is_closing && !self.level.is_saving() {
                return;
            }
        }
    }

    async fn rescue(&mut self, replies: &mut mpsc::Receiver<StorageReply>) {
        self.is_closing = true;
        for events in self.players.values_mut() {
            let _ = events.send(LevelEvent::Kick(server_closed()));
        }
        self.level.request_save();
        while self.ask_storage() && self.level.is_saving() {
            let Some(reply) = replies.recv().await else {
                break;
            };
            self.hear_storage(reply).await;
        }
    }

    async fn hear_storage(&mut self, reply: StorageReply) {
        let (level, out) = (&mut self.level, &mut self.out);
        match reply {
            StorageReply::Loaded(position, Some(column)) => {
                level.load(position, *column, out);
            }
            StorageReply::Loaded(position, None) => {
                level.fail_column(position);
            }
            StorageReply::PlayerLoaded(id, loaded) => level.load_player(id, loaded, out),
            StorageReply::Saved(columns, players) => level.finish_save(&columns, &players),
            StorageReply::NotSaved => {
                level.fail_save();
                for borrower in self.borrowers.drain(..) {
                    let _ = borrower.send(Err(StorageError::NotSaved));
                }
                for taker in self.backup_takers.drain(..) {
                    let _ = taker.send(Err(StorageError::NotSaved));
                }
                if !self.is_closing {
                    return;
                }
                self.failed_saves += 1;
                if self.failed_saves < CLOSING_SAVE_ATTEMPTS {
                    sleep(CLOSING_SAVE_DELAY).await;
                    level.request_save();
                } else {
                    tracing::error!("closing without saving the latest changes");
                }
            }
        }
    }

    fn follow(&mut self, instruction: Option<Instruction>) {
        let (order, events) = match instruction {
            Some(Instruction::Follow { order, events }) => (order, events),
            Some(Instruction::Lend(borrower)) => return self.lend(borrower),
            Some(Instruction::BackUp(taker)) => {
                self.level.request_save();
                return self.backup_takers.push(taker);
            }
            Some(Instruction::Measure(asker)) => {
                let _ = asker.send(self.measure());
                return;
            }
            None => return self.close(),
        };
        if let (Order::Arrive(traveller), Some(events)) = (&order, events) {
            self.players.insert(traveller.id, events);
        }
        self.is_closing |= matches!(order, Order::Close(_));
        self.level.follow(order, &mut self.out);
    }

    fn obey(&mut self, command: Option<LevelCommand>) {
        let (level, out) = (&mut self.level, &mut self.out);
        match command {
            Some(LevelCommand::Join {
                id,
                profile,
                events,
                route,
            }) => {
                let Role::Main(main) = &mut self.role else {
                    return;
                };
                if main.gives_up_at.is_some() {
                    let mut events = events;
                    events.send(LevelEvent::Kick(server_closed()));
                    return;
                }
                main.routes.insert(id, route);
                self.players.insert(id, events);
                level.join(id, *profile, out);
            }
            Some(LevelCommand::Packet { id, packet }) => level.handle(id, packet, out),
            Some(LevelCommand::Latency { id, latency }) => level.set_ping(id, latency),
            Some(LevelCommand::Leave { id }) => {
                self.players.remove(&id);
                if let Role::Main(main) = &mut self.role {
                    main.routes.remove(&id);
                }
                level.leave(id, out);
            }
            Some(LevelCommand::Console(line)) => {
                log_replies(&level.run_console(&line, out));
            }
            Some(LevelCommand::BackUp(answers)) => {
                let _ = answers.send(self.ask_worlds(Instruction::BackUp, false));
            }
            Some(LevelCommand::LimitPlayers(limit)) => level.limit_players(limit),
            Some(LevelCommand::Measure(answers)) => {
                let _ = answers.send(self.ask_worlds(Instruction::Measure, true));
            }
            Some(LevelCommand::Answer { caller, replies }) => {
                if caller == Caller::Console {
                    log_replies(&replies);
                }
                level.answer(caller, &replies, out);
            }
            Some(LevelCommand::Hear {
                world,
                report,
                events,
            }) => self.hear(&world, report, events),
            Some(LevelCommand::Opened { name, world }) => {
                if matches!(&self.role, Role::Main(main) if main.gives_up_at.is_some()) {
                    return;
                }
                let opened = world.and_then(|world| self.add_world(*world));
                if let Err(err) = opened {
                    tracing::error!(world = %name, %err, "world not opened");
                    self.level
                        .refuse_world(&name, &err.to_string(), &mut self.out);
                }
            }
            Some(LevelCommand::Ended(name)) => self.forget_world(&name),
            Some(LevelCommand::Close) | None => self.close(),
        }
    }

    fn measure(&self) -> WorldStatus {
        WorldStatus {
            players: self.players.len(),
            columns: self.level.world().loaded_columns(),
            ticks: self.tick_times.summary(self.started_at.elapsed()),
        }
    }

    fn ask_worlds<T>(
        &mut self,
        question: impl Fn(oneshot::Sender<T>) -> Instruction,
        with_copies: bool,
    ) -> Answers<T> {
        let mut answers = Answers::new();
        if let Role::Main(main) = &self.role {
            let worlds = main.worlds.iter();
            let worlds = worlds.filter(|(name, _)| with_copies || !name.is_copy());
            for (name, world) in worlds {
                let (sender, answer) = oneshot::channel();
                let _ = world.orders.try_send(question(sender));
                answers.push((name.clone(), answer));
            }
        }
        let (sender, answer) = oneshot::channel();
        self.follow(Some(question(sender)));
        answers.push((self.level.name().clone(), answer));
        answers
    }

    fn hear(&mut self, world: &WorldName, report: Report, events: Option<Events>) {
        let report = match (report, events) {
            (Report::Returned(traveller), Some(events)) => {
                self.players.insert(traveller.id, events);
                if let Role::Main(main) = &mut self.role
                    && let Some(route) = main.routes.get(&traveller.id)
                {
                    route.send_replace(None);
                }
                Report::Returned(traveller)
            }
            (Report::Returned(traveller), None) => {
                let (id, record) = (traveller.id, Box::new(traveller.record));
                let kept = Report::Kept(id, record);
                self.level.hear_from(world, kept, &mut self.out);
                Report::Left(id)
            }
            (report, _) => report,
        };
        self.level.hear_from(world, report, &mut self.out);
        self.send_events();
        let level = &self.level;
        self.players
            .retain(|id, _| level.whereabouts(*id).is_some());
    }

    fn close(&mut self) {
        let has_worlds = self.level.has_other_worlds();
        if let Role::Main(main) = &mut self.role
            && main.gives_up_at.is_none()
            && has_worlds
        {
            main.gives_up_at = Some(Instant::now() + CLOSING_WORLDS_GRACE);
            self.level.close_worlds(&server_closed());
            self.level.request_save();
            return;
        }
        self.is_closing = true;
        self.level.close(&server_closed(), &mut self.out);
    }

    fn forget_world(&mut self, name: &WorldName) {
        if let Role::Main(main) = &mut self.role {
            main.worlds.remove(name);
        }
        self.level.forget_world(name, &mut self.out);
    }

    fn tick(&mut self) {
        let started = Instant::now();
        for (&id, events) in &self.players {
            self.level.allow_chunks(id, events.chunk_allowance());
        }
        self.level.tick(&mut self.out);
        let elapsed = started.elapsed();
        if elapsed > TICK_INTERVAL {
            let players = self.level.len();
            let world = self.level.name();
            tracing::warn!(%world, ?elapsed, players, "level tick took too long");
        }
        if let Role::Main(main) = &self.role
            && let Some(gives_up_at) = main.gives_up_at
        {
            let is_late = gives_up_at <= Instant::now();
            if is_late {
                tracing::error!("closing without waiting for the other worlds");
            }
            if is_late || !self.level.has_other_worlds() {
                self.is_closing = true;
                self.level.close(&server_closed(), &mut self.out);
            }
        }
    }

    async fn deliver(&mut self) {
        loop {
            self.send_events();
            self.ask_ledger();
            if matches!(self.role, Role::Main(_)) {
                self.dispatch();
            } else {
                self.tell_main().await;
            }
            if self.out.is_empty() {
                return;
            }
        }
    }

    fn ask_ledger(&mut self) {
        for (id, request) in self.level.take_data_requests() {
            if let Err(err) = ask_ledger(&self.ledger, id, request, &self.data_answers) {
                self.level.refuse_data_request(id, err);
            }
        }
    }

    fn send_events(&mut self) {
        let mut dropped = Vec::new();
        for (id, event) in join_packets(std::mem::take(&mut self.out)) {
            let kicked = matches!(event, LevelEvent::Kick(_));
            if let Some(events) = self.players.get_mut(&id) {
                if !events.send(event) || kicked {
                    self.players.remove(&id);
                    dropped.push(id);
                }
                continue;
            }
            let world = self.level.whereabouts(id);
            if let Some(world) = world.filter(|world| *world != self.level.name()) {
                let world = world.clone();
                self.send_order(&world, Order::Deliver(id, event), None);
            }
        }
        for id in dropped {
            self.level.leave(id, &mut self.out);
        }
    }

    fn send_order(&mut self, world: &WorldName, order: Order, events: Option<Events>) {
        let Role::Main(main) = &mut self.role else {
            return;
        };
        let instruction = Instruction::Follow { order, events };
        let unsent = match main.worlds.get(world) {
            Some(other) => match other.orders.try_send(instruction) {
                Ok(()) => return,
                Err(TrySendError::Full(unsent) | TrySendError::Closed(unsent)) => unsent,
            },
            None => instruction,
        };
        if main.worlds.remove(world).is_some() {
            tracing::error!(%world, "the world does not answer, closing it");
            self.level.lose_world(world);
        }
        if let Instruction::Follow {
            order: Order::Arrive(traveller),
            events,
        } = unsent
        {
            self.hear(world, Report::Returned(traveller), events);
        }
    }

    fn lend(&mut self, borrower: Borrower) {
        self.level.request_save();
        self.borrowers.push(borrower);
    }

    fn dispatch(&mut self) {
        if let Some(changed) = self.level.take_changed_access()
            && let Role::Main(main) = &self.role
        {
            main.hub.access.send_replace(changed);
        }
        if let Role::Main(main) = &mut self.role {
            main.hub.mailboxes.iter_mut().for_each(Mailbox::send);
        }
        for dispatch in self.level.take_dispatches() {
            match dispatch {
                Dispatch::ToHalls(hall, news) => {
                    if let Role::Main(main) = &mut self.role {
                        let mailboxes = main.hub.mailboxes.iter_mut().enumerate();
                        for (_, mailbox) in
                            mailboxes.filter(|(number, _)| hall.is_none_or(|hall| hall == *number))
                        {
                            mailbox.add(news.clone());
                        }
                    }
                }
                Dispatch::Open { name, is_new } => self.open_world(name, is_new),
                Dispatch::Copy(name) => self.copy_world(name),
                Dispatch::Ask(caller, request) => {
                    if let Role::Main(main) = &self.role
                        && main.hub.requests.try_send((Some(caller), request)).is_err()
                    {
                        tracing::warn!(?request, "too many requests, ignoring this one");
                    }
                }
                Dispatch::To(world, Order::Arrive(traveller)) => {
                    let id = traveller.id;
                    let Some(events) = self.players.remove(&id) else {
                        self.level
                            .hear_from(&world, Report::Left(id), &mut self.out);
                        continue;
                    };
                    if let Role::Main(main) = &self.role
                        && let Some(other) = main.worlds.get(&world)
                        && let Some(route) = main.routes.get(&id)
                    {
                        route.send_replace(Some(other.commands.clone()));
                    }
                    self.send_order(&world, Order::Arrive(traveller), Some(events));
                }
                Dispatch::To(world, order) => self.send_order(&world, order, None),
            }
        }
    }

    fn open_world(&self, name: WorldName, is_new: bool) {
        let Role::Main(main) = &self.role else {
            return;
        };
        let opener = Arc::clone(&main.hub.opener);
        let commands = main.hub.commands.clone();
        tokio::spawn(async move {
            let opened = name.clone();
            let world = spawn_blocking(move || opener.open(&opened, is_new)).await;
            let world = world.map_err(io::Error::other).flatten().map(Box::new);
            let _ = commands.send(LevelCommand::Opened { name, world }).await;
        });
    }

    fn copy_world(&mut self, name: WorldName) {
        let (borrower, loan) = oneshot::channel();
        let template = name.template();
        if template.as_ref().is_some_and(WorldName::is_main) {
            self.lend(borrower);
        } else if let Role::Main(main) = &self.role
            && let Some(other) = template.and_then(|template| main.worlds.get(&template))
        {
            let _ = other.orders.try_send(Instruction::Lend(borrower));
        }
        let Role::Main(main) = &self.role else {
            return;
        };
        let opener = Arc::clone(&main.hub.opener);
        let commands = main.hub.commands.clone();
        tokio::spawn(async move {
            let copy = name.clone();
            let world = match loan.await {
                Ok(Ok(loan)) => spawn_blocking(move || opener.open_copy(copy, loan))
                    .await
                    .map_err(io::Error::other)
                    .flatten(),
                Ok(Err(err)) => Err(io::Error::other(err)),
                Err(_) => Err(io::Error::other("the world it copies does not answer")),
            };
            let world = world.map(Box::new);
            let _ = commands.send(LevelCommand::Opened { name, world }).await;
        });
    }

    async fn tell_main(&mut self) {
        let reports = self.level.take_reports();
        let Role::Other(other) = &self.role else {
            return;
        };
        for report in reports {
            let events = match &report {
                Report::Returned(traveller) => self.players.remove(&traveller.id),
                Report::Left(id) => {
                    self.players.remove(id);
                    None
                }
                _ => None,
            };
            let world = self.level.name().clone();
            let hear = LevelCommand::Hear {
                world,
                report,
                events,
            };
            if other.main.send(hear).await.is_err() {
                return;
            }
        }
    }

    fn report(&mut self) {
        let world = self.level.name().clone();
        for entry in self.level.take_journal() {
            match entry {
                JournalEntry::Said { name, message } => {
                    tracing::info!(%world, %name, %message, "chat");
                }
                JournalEntry::Ran { name, line } => {
                    tracing::info!(%world, %name, %line, "command");
                }
                JournalEntry::Answered(replies) => log_replies(&replies),
                JournalEntry::ModuleFailed { name } => {
                    tracing::error!(%world, name, "a module failed, saving and closing its world");
                }
                JournalEntry::CommandsRefused { reason } => {
                    tracing::error!(%world, reason, "the new commands of the plugins do not fit");
                }
                JournalEntry::CopyFailed { name, reason } => {
                    tracing::warn!(%name, reason, "copy not opened");
                }
                JournalEntry::BlocksBusy => {
                    tracing::warn!(%world, "modules change blocks faster than the world can follow");
                }
            }
        }
        let has_stopped = self.level.take_stop();
        let players = u32::try_from(self.level.len()).unwrap_or(u32::MAX);
        if let Role::Main(main) = &self.role {
            if has_stopped {
                let _ = main.hub.stop.try_send(());
            }
            main.hub
                .online
                .send_if_modified(|shown| std::mem::replace(shown, players) != players);
        }
    }

    fn ask_storage(&mut self) -> bool {
        let level = &mut self.level;
        let columns = level.take_column_requests().into_iter();
        let mut requests: Vec<StorageRequest> = columns.map(StorageRequest::Load).collect();
        let players = level.take_player_requests().into_iter();
        requests.extend(players.map(|(id, account)| StorageRequest::LoadPlayer(id, account)));
        requests.extend(level.take_unsaved().map(StorageRequest::Save));
        if !level.is_saving() {
            let time = level.time();
            let seed = level.world().seed();
            let generator = Arc::clone(level.world().generator());
            let borrowers = self.borrowers.drain(..);
            requests.extend(borrowers.map(|borrower| {
                StorageRequest::Lend(borrower, time, seed, Arc::clone(&generator))
            }));
            requests.extend(self.backup_takers.drain(..).map(StorageRequest::BackUp));
        }
        requests
            .into_iter()
            .all(|request| self.storage.try_send(request).is_ok())
    }
}

async fn next_hall_order(role: &mut Role) -> Option<(usize, HallOrder)> {
    match role {
        Role::Main(main) => main.hub.hall_orders.recv().await,
        Role::Other(_) => None,
    }
}

fn log_replies(replies: &[Reply]) {
    for reply in replies {
        let text = clean_message(&reply.in_english());
        if reply.is_success {
            tracing::info!("{text}");
        } else {
            tracing::warn!("{text}");
        }
    }
}
