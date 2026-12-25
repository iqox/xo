use std::any::Any;
use std::io;
use std::sync::Arc;
use std::sync::mpsc as sync_mpsc;

use tokio::sync::mpsc;
use xo_player::MAX_LOADING_COLUMNS;
use xo_world::{Column, Generator};

use crate::storage::StorageReply;

pub const MAX_GENERATOR_THREADS: usize = 64;
pub const MAX_PENDING_GENERATIONS: usize = 4_096;
const DEFAULT_QUEUE_CAPACITY: usize = MAX_LOADING_COLUMNS;

enum Answer {
    Storage(mpsc::Sender<StorageReply>),
    Column(mpsc::Sender<([i32; 2], Option<Box<Column>>)>),
}

impl Answer {
    fn is_closed(&self) -> bool {
        match self {
            Self::Storage(replies) => replies.is_closed(),
            Self::Column(replies) => replies.is_closed(),
        }
    }

    fn send(self, position: [i32; 2], column: Option<Box<Column>>) {
        match self {
            Self::Storage(replies) => {
                let _ = replies.blocking_send(StorageReply::Loaded(position, column));
            }
            Self::Column(replies) => {
                let _ = replies.blocking_send((position, column));
            }
        }
    }
}

struct Job {
    position: [i32; 2],
    seed: u64,
    generator: Arc<dyn Generator>,
    protect: bool,
    answer: Answer,
}

struct Threads(Vec<std::thread::JoinHandle<()>>);

impl Drop for Threads {
    fn drop(&mut self) {
        for thread in self.0.drain(..) {
            let _ = thread.join();
        }
    }
}

#[derive(Clone)]
pub struct GeneratorPool {
    jobs: mpsc::Sender<Job>,
    _threads: Arc<Threads>,
}

impl GeneratorPool {
    pub fn start() -> Result<Self, io::Error> {
        Self::new(default_threads(), DEFAULT_QUEUE_CAPACITY)
    }

    pub fn new(threads: usize, queue: usize) -> Result<Self, io::Error> {
        if !(1..=MAX_GENERATOR_THREADS).contains(&threads) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "generator thread count out of range",
            ));
        }
        if !(1..=MAX_PENDING_GENERATIONS).contains(&queue) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "generator queue size out of range",
            ));
        }
        let mut handles = Threads(Vec::with_capacity(threads + 1));
        let (jobs_tx, mut jobs_rx) = mpsc::channel::<Job>(queue);
        let (idle_tx, idle_rx) = sync_mpsc::sync_channel::<usize>(threads);
        let mut workers = Vec::with_capacity(threads);
        for index in 0..threads {
            let (work_tx, work_rx) = sync_mpsc::sync_channel::<Job>(0);
            workers.push(work_tx);
            let worker_idle = idle_tx.clone();
            let handle = std::thread::Builder::new()
                .name(format!("generator {index}"))
                .spawn(move || run_worker(index, &worker_idle, &work_rx))?;
            handles.0.push(handle);
        }
        drop(idle_tx);
        let coordinator = std::thread::Builder::new()
            .name("generator pool".to_owned())
            .spawn(move || {
                while let Ok(index) = idle_rx.recv() {
                    let Some(job) = jobs_rx.blocking_recv() else {
                        break;
                    };
                    if let Some(worker) = workers.get(index) {
                        let _ = worker.send(job);
                    }
                }
            })?;
        handles.0.push(coordinator);
        Ok(Self {
            jobs: jobs_tx,
            _threads: Arc::new(handles),
        })
    }

    pub fn request(
        &self,
        position: [i32; 2],
        seed: u64,
        generator: Arc<dyn Generator>,
        replies: mpsc::Sender<([i32; 2], Option<Box<Column>>)>,
    ) -> bool {
        self.jobs
            .try_send(Job {
                position,
                seed,
                generator,
                protect: false,
                answer: Answer::Column(replies),
            })
            .is_ok()
    }

    pub(crate) fn generate(
        &self,
        position: [i32; 2],
        seed: u64,
        generator: Arc<dyn Generator>,
        protect: bool,
        replies: mpsc::Sender<StorageReply>,
    ) -> bool {
        self.jobs
            .blocking_send(Job {
                position,
                seed,
                generator,
                protect,
                answer: Answer::Storage(replies),
            })
            .is_ok()
    }
}

fn default_threads() -> usize {
    std::thread::available_parallelism().map_or(2, |count| count.get().clamp(2, 4))
}

fn run_worker(index: usize, idle: &sync_mpsc::SyncSender<usize>, work: &sync_mpsc::Receiver<Job>) {
    while idle.send(index).is_ok() {
        let Ok(job) = work.recv() else {
            break;
        };
        if job.answer.is_closed() {
            continue;
        }
        let generated = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut column = job.generator.column(job.seed, job.position);
            if job.protect {
                column = column.protect();
            }
            column
        }));
        let column = match generated {
            Ok(column) => Some(Box::new(column)),
            Err(payload) => {
                tracing::error!(
                    position = ?job.position,
                    seed = job.seed,
                    reason = panic_message(payload.as_ref()),
                    "generator panicked, leaving column unloaded"
                );
                None
            }
        };
        job.answer.send(job.position, column);
    }
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    if let Some(text) = payload.downcast_ref::<&str>() {
        text
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.as_str()
    } else {
        "unknown panic"
    }
}
