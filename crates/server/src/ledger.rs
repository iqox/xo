use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::time::Duration;

use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;
use xo_config::MAX_COPIES;
use xo_player::{
    DataAnswer, DataError, DataRequest, Ledger, MAX_HALLS, MAX_OTHER_WORLDS,
    MAX_WAITING_DATA_REQUESTS, answer_requests,
};
use xo_storage::{Backup, DataFile, StorageError};

use crate::private_file;

pub const DATA_PATH: &str = "data.redb";
const BATCH: usize = 256;
const ASKERS: usize = 1 + MAX_OTHER_WORLDS + MAX_COPIES as usize + MAX_HALLS;
const CLOSING_GRACE: Duration = Duration::from_secs(5);

pub enum LedgerOrder {
    Answer {
        id: u64,
        request: DataRequest,
        answers: mpsc::Sender<(u64, DataAnswer)>,
    },
    BackUp(oneshot::Sender<Result<Option<Backup>, StorageError>>),
}

pub(crate) fn ask_ledger(
    ledger: &mpsc::Sender<LedgerOrder>,
    id: u64,
    request: DataRequest,
    answers: &mpsc::Sender<(u64, DataAnswer)>,
) -> Result<(), DataError> {
    let order = LedgerOrder::Answer {
        id,
        request,
        answers: answers.clone(),
    };
    ledger.try_send(order).map_err(|err| match err {
        TrySendError::Full(_) => DataError::Busy,
        TrySendError::Closed(_) => DataError::NotSaved,
    })
}

enum Keeper {
    File(DataFile),
    Module(Box<dyn Ledger>),
}

pub struct LedgerThread {
    orders: mpsc::Sender<LedgerOrder>,
    ended: oneshot::Receiver<()>,
}

impl LedgerThread {
    pub fn start(path: &Path, custom: Option<Box<dyn Ledger>>) -> Result<Self, io::Error> {
        let mut keeper = match custom {
            Some(ledger) => Keeper::Module(ledger),
            None => {
                let file = DataFile::open(path).map_err(|err| {
                    io::Error::other(format!("{} cannot be opened: {err}", path.display()))
                })?;
                private_file::protect(path)?;
                Keeper::File(file)
            }
        };
        let mut run = [0; 8];
        getrandom::fill(&mut run).map_err(io::Error::other)?;
        let (orders, mut received) = mpsc::channel(ASKERS * MAX_WAITING_DATA_REQUESTS);
        let (end, ended) = oneshot::channel();
        std::thread::Builder::new()
            .name("ledger".to_owned())
            .spawn(move || {
                let mut changes = 0_u64;
                let mut batch = Vec::with_capacity(BATCH);
                while received.blocking_recv_many(&mut batch, BATCH) > 0 {
                    let new_id = || {
                        changes += 1;
                        let mut id = [0; 16];
                        id[..8].copy_from_slice(&run);
                        id[8..].copy_from_slice(&changes.to_le_bytes());
                        id
                    };
                    serve(&mut keeper, batch.drain(..), new_id);
                }
                drop(keeper);
                let _ = end.send(());
            })?;
        Ok(Self { orders, ended })
    }

    #[must_use]
    pub fn orders(&self) -> mpsc::Sender<LedgerOrder> {
        self.orders.clone()
    }

    pub async fn close(self) {
        drop(self.orders);
        if !matches!(timeout(CLOSING_GRACE, self.ended).await, Ok(Ok(()))) {
            tracing::error!("closing before the data of the modules was saved");
        }
    }
}

fn serve(
    keeper: &mut Keeper,
    orders: impl Iterator<Item = LedgerOrder>,
    new_id: impl FnMut() -> [u8; 16],
) {
    let mut askers = Vec::new();
    let mut requests = Vec::new();
    let mut backups = Vec::new();
    for order in orders {
        match order {
            LedgerOrder::Answer {
                id,
                request,
                answers,
            } => {
                askers.push((id, answers));
                requests.push(request);
            }
            LedgerOrder::BackUp(taker) => backups.push(taker),
        }
    }
    let ledger: &mut dyn Ledger = match keeper {
        Keeper::File(file) => file,
        Keeper::Module(ledger) => ledger.as_mut(),
    };
    let work = AssertUnwindSafe(|| answer_requests(ledger, requests, new_id));
    let answers = if let Ok((answers, errors)) = catch_unwind(work) {
        for err in errors {
            tracing::error!(%err, "the data of the modules could not be read or saved");
        }
        answers
    } else {
        tracing::error!("the ledger of a module failed");
        vec![Err(DataError::NotSaved); askers.len()]
    };
    for ((id, asker), answer) in askers.into_iter().zip(answers) {
        let _ = asker.try_send((id, answer));
    }
    for taker in backups {
        let backup = match keeper {
            Keeper::File(file) => file.backup().map(Some),
            Keeper::Module(_) => Ok(None),
        };
        let _ = taker.send(backup);
    }
}
