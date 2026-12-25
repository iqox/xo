use std::any::TypeId;
use std::collections::VecDeque;
use std::io;
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep_until, timeout};
use xo_player::{
    CopyNumbers, DataAnswer, HallDoors, HallError, HallEvent, HallNews, HallOrder, HallPlace,
    HallPlan, MAX_WAITING_DATA_REQUESTS, ModuleOptions, OpenHall, TICKS_PER_SECOND,
};

use crate::ledger::{LedgerOrder, ask_ledger};

pub const MAX_WAITING_MESSAGES: usize = 4_096;
const TICK_MILLIS: u64 = 1_000 / TICKS_PER_SECOND as u64;
const CLOSING_GRACE: Duration = Duration::from_secs(5);

pub struct Halls {
    plans: Vec<(HallPlan, mpsc::Receiver<HallEvent>)>,
    halls: Vec<(TypeId, mpsc::Sender<HallEvent>)>,
}

impl Halls {
    #[must_use]
    pub fn new(plans: Vec<HallPlan>) -> Self {
        let mut halls = Vec::new();
        let plans = plans.into_iter().map(|plan| {
            let (hall, events) = mpsc::channel(MAX_WAITING_MESSAGES);
            halls.push((plan.kind, hall));
            (plan, events)
        });
        Self {
            plans: plans.collect(),
            halls,
        }
    }

    #[must_use]
    pub fn doors(&self) -> HallDoors {
        let halls = self.halls.clone();
        HallDoors::new(move |kind| {
            let hall = halls.iter().find(|(known, _)| *known == kind);
            let (_, hall) = hall.ok_or(HallError::Unknown(()))?;
            match hall.clone().try_reserve_owned() {
                Ok(place) => Ok(Box::new(|event| drop(place.send(event))) as HallPlace),
                Err(TrySendError::Full(_)) => Err(HallError::Full(())),
                Err(TrySendError::Closed(_)) => Err(HallError::Closed(())),
            }
        })
    }

    pub(crate) fn mailboxes(&self) -> Vec<Mailbox> {
        let halls = self.halls.iter();
        let mailboxes = halls.map(|(_, hall)| Mailbox {
            hall: hall.clone(),
            unsent: VecDeque::new(),
        });
        mailboxes.collect()
    }

    pub fn start(
        self,
        copies: &CopyNumbers,
        options: &watch::Receiver<ModuleOptions>,
        ledger: &mpsc::Sender<LedgerOrder>,
        orders: &mpsc::Sender<(usize, HallOrder)>,
    ) -> Result<OpenHalls, io::Error> {
        let (stop, is_stopping) = watch::channel(false);
        let (working, ended) = mpsc::channel(1);
        for (number, (plan, events)) in self.plans.into_iter().enumerate() {
            let (runtime, copies, working) = (Handle::current(), copies.clone(), working.clone());
            let mut task = HallTask {
                number,
                name: plan.name,
                events,
                orders: orders.clone(),
                ledger: ledger.clone(),
                options: options.clone(),
                is_stopping: is_stopping.clone(),
                started_at: Instant::now(),
            };
            std::thread::Builder::new()
                .name(format!("hall {}", plan.name))
                .spawn(move || {
                    let options = task.options.borrow_and_update().clone();
                    runtime.block_on(task.run(plan.open(copies, options)));
                    drop(task);
                    drop(working);
                })?;
        }
        Ok(OpenHalls { stop, ended })
    }
}

pub struct OpenHalls {
    stop: watch::Sender<bool>,
    ended: mpsc::Receiver<()>,
}

impl OpenHalls {
    pub async fn close(mut self) {
        self.stop.send_replace(true);
        if timeout(CLOSING_GRACE, self.ended.recv()).await.is_err() {
            tracing::error!("closing before every hall stopped");
        }
    }
}

pub(crate) struct Mailbox {
    hall: mpsc::Sender<HallEvent>,
    unsent: VecDeque<HallNews>,
}

impl Mailbox {
    pub(crate) fn add(&mut self, news: HallNews) {
        if let HallNews::Moved(id, _) = news {
            self.unsent
                .retain(|old| !matches!(old, HallNews::Moved(known, _) if *known == id));
        }
        self.unsent.push_back(news);
        self.send();
    }

    pub(crate) fn send(&mut self) {
        while !self.unsent.is_empty()
            && let Ok(place) = self.hall.try_reserve()
            && let Some(news) = self.unsent.pop_front()
        {
            place.send(HallEvent::Told(news));
        }
    }
}

struct HallTask {
    number: usize,
    name: &'static str,
    events: mpsc::Receiver<HallEvent>,
    orders: mpsc::Sender<(usize, HallOrder)>,
    ledger: mpsc::Sender<LedgerOrder>,
    options: watch::Receiver<ModuleOptions>,
    is_stopping: watch::Receiver<bool>,
    started_at: Instant,
}

impl HallTask {
    async fn run(&mut self, mut hall: OpenHall) {
        let (sender, mut answers) = mpsc::channel(MAX_WAITING_DATA_REQUESTS);
        loop {
            self.deliver(&mut hall, &sender).await;
            let due = hall.next_due().map(|tick| {
                let since_start = Duration::from_millis(tick.saturating_mul(TICK_MILLIS));
                self.started_at + since_start
            });
            let (mut event, mut answer, mut options) = (None, None, None);
            tokio::select! {
                biased;
                _ = self.is_stopping.wait_for(|is_stopping| *is_stopping) => break,
                Ok(()) = self.options.changed() => options = Some(self.options.borrow_and_update().clone()),
                Some(answered) = answers.recv() => answer = Some(answered),
                () = sleep_until(due.unwrap_or(self.started_at)), if due.is_some() => {}
                Some(heard) = self.events.recv() => event = Some(heard),
            }
            let elapsed = self.started_at.elapsed().as_millis() / u128::from(TICK_MILLIS);
            hall.pass_time(u64::try_from(elapsed).unwrap_or(u64::MAX));
            if let Some(options) = options {
                hall.change_options(options);
            }
            if let Some(event) = event {
                hall.hear(event);
            }
            hall.answer_data_requests(answer.into_iter().collect());
        }
        self.events.close();
        while let Some(event) = self.events.recv().await {
            hall.hear(event);
            self.deliver(&mut hall, &sender).await;
        }
        hall.stop();
        self.deliver(&mut hall, &sender).await;
    }

    async fn deliver(&self, hall: &mut OpenHall, sender: &mpsc::Sender<(u64, DataAnswer)>) {
        for _ in 0..hall.take_failures() {
            tracing::error!(hall = self.name, "a hall failed and lost what it knew");
        }
        for (id, request) in hall.take_data_requests() {
            if let Err(err) = ask_ledger(&self.ledger, id, request, sender) {
                hall.refuse_data_request(id, err);
            }
        }
        for order in hall.take_orders() {
            let _ = self.orders.send((self.number, order)).await;
        }
    }
}
