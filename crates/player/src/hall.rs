use std::any::{Any, TypeId, type_name};
use std::collections::BTreeMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use thiserror::Error;
use xo_config::WorldName;

use crate::data::{
    Change, DataAnswer, DataError, DataOutcome, DataRequest, Found, Key, Number, Owner, Standing,
};
use crate::level::{CopyNumbers, DataDesk, PlayerId};
use crate::note::Note;
use crate::options::ModuleOptions;
use crate::timer::seconds;

pub const MAX_HALLS: usize = 32;
pub const MAX_HALL_RESTARTS: usize = 3;
const FAILURES_WINDOW: u64 = seconds(60);
const INVALID_NAME: &str = "it is not the name of a world that can be copied";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Start {
    First,
    AfterFailure,
}

pub trait Hall: Send + Sized + 'static {
    type Message: Send + 'static;

    fn started(&mut self, _hall: &mut HallControl<'_, Self>, _start: Start) {}

    fn heard(&mut self, hall: &mut HallControl<'_, Self>, from: &WorldName, message: Self::Message);

    fn moved(
        &mut self,
        _hall: &mut HallControl<'_, Self>,
        _id: PlayerId,
        _world: Option<&WorldName>,
    ) {
    }

    fn not_sent(&mut self, _hall: &mut HallControl<'_, Self>, _id: PlayerId, _world: &str) {}

    fn copy_failed(&mut self, _hall: &mut HallControl<'_, Self>, _copy: &str, _reason: &str) {}

    fn reloaded(&mut self, _hall: &mut HallControl<'_, Self>) {}

    fn stopping(&mut self, _hall: &mut HallControl<'_, Self>) {}
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum HallError<T> {
    #[error("too many messages are waiting for the hall")]
    Full(T),
    #[error("the hall is closed")]
    Closed(T),
    #[error("no module opened this hall")]
    Unknown(T),
}

impl<T> HallError<T> {
    pub(crate) fn with<U>(self, message: U) -> HallError<U> {
        match self {
            Self::Full(_) => HallError::Full(message),
            Self::Closed(_) => HallError::Closed(message),
            Self::Unknown(_) => HallError::Unknown(message),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HallNews {
    Moved(PlayerId, Option<WorldName>),
    NotSent(PlayerId, String),
    CopyFailed(WorldName, String),
}

pub enum HallEvent {
    Heard(WorldName, Box<dyn Any + Send>),
    Told(HallNews),
}

#[derive(Clone, Debug, PartialEq)]
pub enum HallOrder {
    OpenCopy(WorldName),
    CloseWorld(String),
    SendPlayer(PlayerId, String),
    Tell(PlayerId, String),
    Notify(String, Note),
    NotifyAll(Note),
    StopServer,
}

pub type HallPlace = Box<dyn FnOnce(HallEvent)>;
type Doors = dyn Fn(TypeId) -> Result<HallPlace, HallError<()>> + Send + Sync;

#[derive(Clone)]
pub struct HallDoors(Arc<Doors>);

impl HallDoors {
    pub fn new(
        enter: impl Fn(TypeId) -> Result<HallPlace, HallError<()>> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(enter))
    }

    pub(crate) fn tell<H: Hall>(
        &self,
        from: &WorldName,
        message: H::Message,
    ) -> Result<(), HallError<H::Message>> {
        match (self.0)(TypeId::of::<H>()) {
            Ok(place) => {
                place(HallEvent::Heard(from.clone(), Box::new(message)));
                Ok(())
            }
            Err(err) => Err(err.with(message)),
        }
    }
}

impl fmt::Debug for HallDoors {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("HallDoors").finish_non_exhaustive()
    }
}

type Once<H> = Box<dyn FnOnce(&mut H, &mut HallControl<'_, H>) + Send>;
type Repeated<H> = Box<dyn FnMut(&mut H, &mut HallControl<'_, H>) + Send>;
type DataHandler<H> = Box<dyn FnOnce(&mut H, &mut HallControl<'_, H>, DataAnswer) + Send>;

enum Work<H: Hall> {
    Once(Once<H>),
    Repeated(u64, Repeated<H>),
}

struct Desk<H: Hall> {
    now: u64,
    whereabouts: BTreeMap<PlayerId, WorldName>,
    copies: CopyNumbers,
    options: ModuleOptions,
    orders: Vec<HallOrder>,
    data: DataDesk,
    requests: BTreeMap<u64, DataHandler<H>>,
    due: BTreeMap<(u64, u64), Work<H>>,
    last_work: u64,
}

impl<H: Hall> Desk<H> {
    fn plan(&mut self, ticks: u64, work: Work<H>) {
        self.last_work += 1;
        let at = self.now.saturating_add(ticks.max(1));
        self.due.insert((at, self.last_work), work);
    }
}

pub struct HallControl<'a, H: Hall> {
    desk: &'a mut Desk<H>,
}

impl<H: Hall> HallControl<'_, H> {
    #[must_use]
    pub fn options<T: Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.desk.options.get()
    }

    pub fn open_copy(&mut self, template: &str) -> String {
        let Ok(world) = WorldName::parse(template) else {
            let template = template.to_owned();
            let name = template.clone();
            self.after(1, move |hall, control| {
                hall.copy_failed(control, &template, INVALID_NAME);
            });
            return name;
        };
        let copy = self.desk.copies.name_copy(&world);
        self.desk.orders.push(HallOrder::OpenCopy(copy.clone()));
        copy.to_string()
    }

    pub fn close_world(&mut self, copy: &str) {
        let order = HallOrder::CloseWorld(copy.to_owned());
        self.desk.orders.push(order);
    }

    pub fn send_player(&mut self, id: PlayerId, world: &str) {
        let order = HallOrder::SendPlayer(id, world.to_owned());
        self.desk.orders.push(order);
    }

    #[must_use]
    pub fn whereabouts(&self, id: PlayerId) -> Option<&WorldName> {
        self.desk.whereabouts.get(&id)
    }

    pub fn tell(&mut self, id: PlayerId, text: impl Into<String>) {
        self.desk.orders.push(HallOrder::Tell(id, text.into()));
    }

    pub fn notify(&mut self, world: &str, message: impl Any + Send + Sync) {
        let note = Note::new(WorldName::main(), message);
        let order = HallOrder::Notify(world.to_owned(), note);
        self.desk.orders.push(order);
    }

    pub fn notify_all(&mut self, message: impl Any + Send + Sync) {
        let note = Note::new(WorldName::main(), message);
        self.desk.orders.push(HallOrder::NotifyAll(note));
    }

    pub fn after(
        &mut self,
        ticks: u64,
        work: impl FnOnce(&mut H, &mut HallControl<'_, H>) + Send + 'static,
    ) {
        self.desk.plan(ticks, Work::Once(Box::new(work)));
    }

    pub fn every(
        &mut self,
        period: u64,
        work: impl FnMut(&mut H, &mut HallControl<'_, H>) + Send + 'static,
    ) {
        self.desk
            .plan(period, Work::Repeated(period, Box::new(work)));
    }

    pub fn read<K: Key>(
        &mut self,
        owner: &Owner,
        key: &K,
        then: impl FnOnce(&mut H, &mut HallControl<'_, H>, Result<Found<K::Value>, DataError>)
        + Send
        + 'static,
    ) {
        self.ask_for_data(DataRequest::read(owner, key), |hall, control, answer| {
            then(hall, control, answer.and_then(DataOutcome::found::<K>));
        });
    }

    pub fn change(
        &mut self,
        change: Change,
        then: impl FnOnce(&mut H, &mut HallControl<'_, H>, Result<Vec<i64>, DataError>) + Send + 'static,
    ) {
        self.ask_for_data(DataRequest::change(change), |hall, control, answer| {
            then(hall, control, answer.and_then(DataOutcome::totals));
        });
    }

    pub fn top(
        &mut self,
        key: &Number,
        count: u8,
        then: impl FnOnce(&mut H, &mut HallControl<'_, H>, Result<Vec<Standing>, DataError>)
        + Send
        + 'static,
    ) {
        self.ask_for_data(DataRequest::top(key, count), |hall, control, answer| {
            then(hall, control, answer.and_then(DataOutcome::standings));
        });
    }

    fn ask_for_data(
        &mut self,
        request: Result<DataRequest, DataError>,
        then: impl FnOnce(&mut H, &mut HallControl<'_, H>, DataAnswer) + Send + 'static,
    ) {
        let id = self.desk.data.ask(request);
        self.desk.requests.insert(id, Box::new(then));
    }
}

trait Running: Send {
    fn begin(&mut self);
    fn pass_time(&mut self, now: u64);
    fn next_due(&self) -> Option<u64>;
    fn hear(&mut self, event: HallEvent);
    fn answer(&mut self, answers: Vec<(u64, DataAnswer)>);
    fn change_options(&mut self, options: ModuleOptions);
    fn stop(&mut self);
    fn take_orders(&mut self) -> Vec<HallOrder>;
    fn take_failures(&mut self) -> usize;
    fn data(&mut self) -> &mut DataDesk;
}

struct Life<H: Hall> {
    create: Box<dyn Fn() -> H + Send>,
    hall: Option<H>,
    desk: Desk<H>,
    failed_at: Vec<u64>,
    failures: usize,
}

impl<H: Hall> Life<H> {
    fn run(&mut self, work: impl FnOnce(&mut H, &mut HallControl<'_, H>)) -> bool {
        let Some(hall) = &mut self.hall else {
            return false;
        };
        let mut control = HallControl {
            desk: &mut self.desk,
        };
        catch_unwind(AssertUnwindSafe(|| work(hall, &mut control))).is_ok()
    }

    fn try_to_run(&mut self, work: impl FnOnce(&mut H, &mut HallControl<'_, H>)) -> bool {
        let is_done = self.run(work);
        if !is_done && self.hall.is_some() {
            self.start_again();
        }
        is_done
    }

    fn try_to_open(&mut self, start: Start) -> bool {
        let create = AssertUnwindSafe(|| {
            self.hall = None;
            self.hall = Some((self.create)());
        });
        if catch_unwind(create).is_err() || !self.run(|hall, control| hall.started(control, start))
        {
            return false;
        }
        let present = self.desk.whereabouts.clone();
        let mut present = present.iter();
        present.all(|(id, world)| self.run(|hall, control| hall.moved(control, *id, Some(world))))
    }

    fn start_again(&mut self) {
        loop {
            self.failures += 1;
            self.desk.due.clear();
            self.desk.requests.clear();
            let now = self.desk.now;
            self.failed_at
                .retain(|at| now.saturating_sub(*at) < FAILURES_WINDOW);
            if self.failed_at.len() >= MAX_HALL_RESTARTS {
                let _ = catch_unwind(AssertUnwindSafe(|| self.hall = None));
                self.desk.orders.push(HallOrder::StopServer);
                return;
            }
            self.failed_at.push(now);
            if self.try_to_open(Start::AfterFailure) {
                return;
            }
        }
    }

    fn pass_answer(&mut self, id: u64, answer: DataAnswer) {
        if let Some(then) = self.desk.requests.remove(&id) {
            self.try_to_run(|hall, control| then(hall, control, answer));
        }
    }
}

impl<H: Hall> Running for Life<H> {
    fn begin(&mut self) {
        if !self.try_to_open(Start::First) {
            self.start_again();
        }
    }

    fn pass_time(&mut self, now: u64) {
        self.desk.now = now;
        for (id, answer) in self.desk.data.take_refused() {
            self.pass_answer(id, answer);
        }
        while let Some(entry) = self.desk.due.first_entry()
            && entry.key().0 <= now
        {
            match entry.remove() {
                Work::Once(work) => {
                    self.try_to_run(work);
                }
                Work::Repeated(period, mut work) => {
                    if self.try_to_run(&mut work) {
                        self.desk.plan(period, Work::Repeated(period, work));
                    }
                }
            }
        }
    }

    fn next_due(&self) -> Option<u64> {
        if self.desk.data.has_refused() {
            return Some(self.desk.now);
        }
        self.desk.due.first_key_value().map(|((at, _), _)| *at)
    }

    fn hear(&mut self, event: HallEvent) {
        match event {
            HallEvent::Heard(from, message) => {
                if let Ok(message) = message.downcast() {
                    self.try_to_run(|hall, control| hall.heard(control, &from, *message));
                }
            }
            HallEvent::Told(HallNews::Moved(id, world)) => {
                match &world {
                    Some(world) => self.desk.whereabouts.insert(id, world.clone()),
                    None => self.desk.whereabouts.remove(&id),
                };
                self.try_to_run(|hall, control| hall.moved(control, id, world.as_ref()));
            }
            HallEvent::Told(HallNews::NotSent(id, world)) => {
                self.try_to_run(|hall, control| hall.not_sent(control, id, &world));
            }
            HallEvent::Told(HallNews::CopyFailed(copy, reason)) => {
                self.try_to_run(|hall, control| hall.copy_failed(control, copy.as_str(), &reason));
            }
        }
    }

    fn answer(&mut self, answers: Vec<(u64, DataAnswer)>) {
        self.desk.data.receive(answers.len());
        for (id, answer) in answers {
            self.pass_answer(id, answer);
        }
    }

    fn change_options(&mut self, options: ModuleOptions) {
        self.desk.options = options;
        self.try_to_run(H::reloaded);
    }

    fn stop(&mut self) {
        if !self.run(H::stopping) && self.hall.is_some() {
            self.failures += 1;
        }
    }

    fn take_orders(&mut self) -> Vec<HallOrder> {
        std::mem::take(&mut self.desk.orders)
    }

    fn take_failures(&mut self) -> usize {
        std::mem::take(&mut self.failures)
    }

    fn data(&mut self) -> &mut DataDesk {
        &mut self.desk.data
    }
}

type Open = Box<dyn FnOnce(CopyNumbers, ModuleOptions) -> Box<dyn Running> + Send>;

pub struct HallPlan {
    pub kind: TypeId,
    pub name: &'static str,
    open: Open,
}

impl HallPlan {
    pub(crate) fn new<H: Hall>(create: impl Fn() -> H + Send + 'static) -> Self {
        let open = |copies, options| -> Box<dyn Running> {
            Box::new(Life {
                create: Box::new(create),
                hall: None,
                desk: Desk {
                    now: 0,
                    whereabouts: BTreeMap::new(),
                    copies,
                    options,
                    orders: Vec::new(),
                    data: DataDesk::default(),
                    requests: BTreeMap::new(),
                    due: BTreeMap::new(),
                    last_work: 0,
                },
                failed_at: Vec::new(),
                failures: 0,
            })
        };
        Self {
            kind: TypeId::of::<H>(),
            name: type_name::<H>(),
            open: Box::new(open),
        }
    }

    #[must_use]
    pub fn open(self, copies: CopyNumbers, options: ModuleOptions) -> OpenHall {
        let mut running = (self.open)(copies, options);
        running.begin();
        OpenHall(running)
    }
}

pub struct OpenHall(Box<dyn Running>);

impl OpenHall {
    pub fn pass_time(&mut self, now: u64) {
        self.0.pass_time(now);
    }

    #[must_use]
    pub fn next_due(&self) -> Option<u64> {
        self.0.next_due()
    }

    pub fn hear(&mut self, event: HallEvent) {
        self.0.hear(event);
    }

    pub fn change_options(&mut self, options: ModuleOptions) {
        self.0.change_options(options);
    }

    pub fn stop(&mut self) {
        self.0.stop();
    }

    pub fn take_orders(&mut self) -> Vec<HallOrder> {
        self.0.take_orders()
    }

    pub fn take_failures(&mut self) -> usize {
        self.0.take_failures()
    }

    pub fn take_data_requests(&mut self) -> Vec<(u64, DataRequest)> {
        self.0.data().take_requests()
    }

    pub fn refuse_data_request(&mut self, id: u64, err: DataError) {
        self.0.data().refuse(id, err);
    }

    pub fn answer_data_requests(&mut self, answers: Vec<(u64, DataAnswer)>) {
        self.0.answer(answers);
    }
}
