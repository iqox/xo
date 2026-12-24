use std::sync::Arc;

use tokio::sync::{mpsc, oneshot};
use xo_config::MAX_COPIES;
use xo_player::{
    AccountKey, LoadedPlayer, MAX_LOADING_COLUMNS, MAX_LOADING_PLAYERS, PlayerId, PlayerRecord,
    SavedPlayer, UnsavedLevel, UnsavedPlayer,
};
use xo_protocol::SpawnCatalog;
use xo_storage::{Backup, MAX_SNAPSHOT_BYTES, Snapshot, Storage, StorageError, StoredPlayer};
use xo_world::{Column, SavedColumn};

use crate::BoxError;

pub(crate) const STORAGE_REQUESTS: usize =
    MAX_LOADING_COLUMNS + MAX_LOADING_PLAYERS + MAX_COPIES as usize + 2;

pub(crate) struct Loan {
    pub(crate) snapshot: Arc<Snapshot>,
    pub(crate) time: i64,
    pub(crate) spawn: Option<[i32; 3]>,
}

pub(crate) type Borrower = oneshot::Sender<Result<Loan, StorageError>>;

pub(crate) type BackupTaker = oneshot::Sender<Result<Backup, StorageError>>;

pub(crate) enum StorageRequest {
    Load([i32; 2]),
    LoadPlayer(PlayerId, AccountKey),
    Save(UnsavedLevel),
    Lend(Borrower, i64),
    BackUp(BackupTaker),
}

pub(crate) enum StorageReply {
    Loaded([i32; 2], Option<Box<Column>>),
    Unreadable([i32; 2]),
    PlayerLoaded(PlayerId, LoadedPlayer),
    Saved(Vec<SavedColumn>, Vec<SavedPlayer>),
    NotSaved,
}

pub(crate) fn run_storage(
    storage: &mut Storage,
    catalog: &SpawnCatalog,
    mut requests: mpsc::Receiver<StorageRequest>,
    replies: &mpsc::Sender<StorageReply>,
) {
    while let Some(request) = requests.blocking_recv() {
        let reply = match request {
            StorageRequest::Lend(borrower, time) => {
                let _ = borrower.send(lend(storage, time));
                continue;
            }
            StorageRequest::BackUp(taker) => {
                let _ = taker.send(storage.backup());
                continue;
            }
            StorageRequest::Load(position) => match storage.load(position) {
                Ok(column) => StorageReply::Loaded(position, column.map(Box::new)),
                Err(err) => {
                    tracing::error!(?position, %err, "unreadable column, protecting it");
                    StorageReply::Unreadable(position)
                }
            },
            StorageRequest::LoadPlayer(id, account) => {
                let loaded = load_player(storage, catalog, &account).unwrap_or_else(|err| {
                    tracing::error!(id, %err, "unreadable player, keeping the stored data");
                    LoadedPlayer::Unreadable
                });
                StorageReply::PlayerLoaded(id, loaded)
            }
            StorageRequest::Save(UnsavedLevel {
                columns,
                players,
                time,
                spawn,
            }) => {
                let (saved_players, players) = encode_players(&players, catalog);
                match storage.save(&columns, &players, time, spawn) {
                    Ok(report) => {
                        for (position, err) in &report.refused {
                            tracing::error!(?position, %err, "column not saved");
                        }
                        tracing::info!(
                            columns = report.saved.len(),
                            players = players.len(),
                            "world saved"
                        );
                        StorageReply::Saved(report.saved, saved_players)
                    }
                    Err(err) => {
                        tracing::error!(
                            %err,
                            columns = columns.len(),
                            players = players.len(),
                            "world not saved"
                        );
                        StorageReply::NotSaved
                    }
                }
            }
        };
        if replies.blocking_send(reply).is_err() {
            return;
        }
    }
}

fn lend(storage: &mut Storage, time: i64) -> Result<Loan, StorageError> {
    Ok(Loan {
        snapshot: storage.snapshot(MAX_SNAPSHOT_BYTES)?,
        time,
        spawn: storage.spawn()?,
    })
}

pub(crate) fn run_copy(
    snapshot: &Snapshot,
    mut requests: mpsc::Receiver<StorageRequest>,
    replies: &mpsc::Sender<StorageReply>,
) {
    while let Some(request) = requests.blocking_recv() {
        let StorageRequest::Load(position) = request else {
            continue;
        };
        let reply = match snapshot.load(position) {
            Ok(column) => StorageReply::Loaded(position, column.map(Box::new)),
            Err(err) => {
                tracing::error!(?position, %err, "unreadable column, protecting it");
                StorageReply::Unreadable(position)
            }
        };
        if replies.blocking_send(reply).is_err() {
            return;
        }
    }
}

fn load_player(
    storage: &mut Storage,
    catalog: &SpawnCatalog,
    account: &AccountKey,
) -> Result<LoadedPlayer, BoxError> {
    let Some(bytes) = storage.load_player(&account.to_bytes())? else {
        return Ok(LoadedPlayer::New);
    };
    let record = PlayerRecord::from_disk(&bytes, catalog)?;
    if !record.set_aside.is_empty() {
        tracing::warn!(
            ?account,
            items = record.set_aside.len(),
            "keeping items this version cannot use"
        );
    }
    Ok(LoadedPlayer::Saved(Box::new(record)))
}

fn encode_players(
    players: &[UnsavedPlayer],
    catalog: &SpawnCatalog,
) -> (Vec<SavedPlayer>, Vec<StoredPlayer>) {
    let encode = |player: &UnsavedPlayer| match player.record.to_disk(catalog) {
        Ok(value) => {
            let key = player.account.to_bytes();
            Some((player.saved(), StoredPlayer { key, value }))
        }
        Err(err) => {
            tracing::error!(account = ?player.account, %err, "player not saved");
            None
        }
    };
    players.iter().filter_map(encode).unzip()
}
