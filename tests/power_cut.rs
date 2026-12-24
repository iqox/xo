use std::io;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, LazyLock};

use redb::backends::InMemoryBackend;
use redb::{Database, StorageBackend};
use xo_protocol::BlockPalette;
use xo_storage::{Storage, StoredPlayer};
use xo_world::{BlockUpgrades, Column, UnsavedColumn};

const COLUMNS: i32 = 24;
const PLAYERS: u8 = 12;

static PALETTE: LazyLock<Arc<BlockPalette>> = LazyLock::new(|| {
    Arc::new(xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).unwrap_or_default())
});

#[derive(Clone, Debug)]
enum Change {
    Write(usize, Vec<u8>),
    Resize(usize),
    Sync,
}

#[derive(Debug)]
struct WatchedDisk {
    contents: InMemoryBackend,
    changes: Sender<Change>,
}

impl WatchedDisk {
    fn tell(&self, change: Change) -> io::Result<()> {
        self.changes.send(change).map_err(io::Error::other)
    }
}

impl StorageBackend for WatchedDisk {
    fn len(&self) -> io::Result<u64> {
        self.contents.len()
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
        self.contents.read(offset, out)
    }

    fn set_len(&self, len: u64) -> io::Result<()> {
        self.tell(Change::Resize(usize::try_from(len).unwrap()))?;
        self.contents.set_len(len)
    }

    fn sync_data(&self) -> io::Result<()> {
        self.tell(Change::Sync)
    }

    fn write(&self, offset: u64, data: &[u8]) -> io::Result<()> {
        self.tell(Change::Write(
            usize::try_from(offset).unwrap(),
            data.to_vec(),
        ))?;
        self.contents.write(offset, data)
    }
}

fn storage_on(bytes: &[u8]) -> (Storage, Receiver<Change>) {
    let (changes, received) = channel();
    let bytes = bytes.to_vec();
    let open = move || {
        let contents = InMemoryBackend::new();
        contents.set_len(bytes.len() as u64)?;
        contents.write(0, &bytes)?;
        let changes = changes.clone();
        Ok(Database::builder().create_with_backend(WatchedDisk { contents, changes })?)
    };
    let palette = Arc::clone(&PALETTE);
    match Storage::opened_by(
        open,
        block("minecraft:air"),
        palette,
        BlockUpgrades::default(),
    ) {
        Ok(storage) => (storage, received),
        Err(err) => unreachable!("the world is broken: {err}"),
    }
}

fn block(name: &str) -> u32 {
    PALETTE.default_state(name).unwrap()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Moment {
    block: &'static str,
    item: u8,
    time: i64,
}

const OLD: Moment = Moment {
    block: "minecraft:stone",
    item: 1,
    time: 1_000,
};
const NEW: Moment = Moment {
    block: "minecraft:dirt",
    item: 2,
    time: 2_000,
};

fn save(storage: &mut Storage, moment: Moment) {
    let columns: Vec<UnsavedColumn> = (0..COLUMNS)
        .map(|x| {
            let mut column = Column::empty(block("minecraft:air"));
            for y in 0..16 {
                column.set([1, y, 1], block(moment.block));
            }
            UnsavedColumn {
                position: [x, 0],
                revision: 1,
                column,
            }
        })
        .collect();
    let players: Vec<StoredPlayer> = (0..PLAYERS)
        .map(|number| StoredPlayer {
            key: vec![number],
            value: vec![moment.item; 700],
        })
        .collect();
    let report = storage.save(&columns, &players, moment.time, None).unwrap();
    assert!(report.refused.is_empty());
}

fn is_whole(storage: &mut Storage, moment: Moment) -> bool {
    let columns = (0..COLUMNS).all(|x| {
        let column = storage.load([x, 0]).unwrap().unwrap();
        column.block([1, 5, 1]) == block(moment.block)
    });
    let players = (0..PLAYERS).all(|number| {
        let player = storage.load_player(&[number]).unwrap();
        player == Some(vec![moment.item; 700])
    });
    columns && players && storage.time().unwrap() == Some(moment.time)
}

fn apply<'a>(bytes: &mut Vec<u8>, changes: impl IntoIterator<Item = &'a Change>) {
    for change in changes {
        match change {
            Change::Write(offset, data) => {
                let end = offset + data.len();
                bytes.resize(bytes.len().max(end), 0);
                bytes[*offset..end].copy_from_slice(data);
            }
            Change::Resize(len) => bytes.resize(*len, 0),
            Change::Sync => {}
        }
    }
}

fn torn(change: &Change) -> Change {
    match change {
        Change::Write(offset, data) => Change::Write(*offset, data[..data.len() / 2].to_vec()),
        change => change.clone(),
    }
}

fn after_power_cut(before: &[u8], done: &[Change]) -> Vec<Vec<u8>> {
    let is_sync = |change: &Change| matches!(change, Change::Sync);
    let kept = done.iter().rposition(is_sync).map_or(0, |last| last + 1);
    let (kept, unsure) = done.split_at(kept);
    let mut disk = before.to_vec();
    apply(&mut disk, kept);
    let every_other = |first| unsure.iter().skip(first).step_by(2).cloned().collect();
    let last_is_torn = match unsure.split_last() {
        Some((last, others)) => [others, &[torn(last)]].concat(),
        None => Vec::new(),
    };
    let arrived: [Vec<Change>; 6] = [
        Vec::new(),
        unsure.to_vec(),
        every_other(0),
        every_other(1),
        unsure.last().cloned().into_iter().collect(),
        last_is_torn,
    ];
    let disks = arrived.iter().map(|arrived| {
        let mut disk = disk.clone();
        apply(&mut disk, arrived);
        disk
    });
    let mut disks: Vec<Vec<u8>> = disks.collect();
    disks.sort_unstable();
    disks.dedup();
    disks
}

#[test]
fn a_power_cut_at_any_point_of_a_save_leaves_the_old_world_or_the_new_one() {
    let (mut storage, changes) = storage_on(&[]);
    save(&mut storage, OLD);
    let mut before = Vec::new();
    apply(&mut before, &changes.try_iter().collect::<Vec<_>>());
    save(&mut storage, NEW);
    let changes: Vec<Change> = changes.try_iter().collect();
    let syncs = changes
        .iter()
        .filter(|change| matches!(change, Change::Sync));
    assert!(syncs.count() > 0, "a save must reach the disk");

    let (mut old, mut new) = (0, 0);
    for cut in 0..=changes.len() {
        for disk in after_power_cut(&before, &changes[..cut]) {
            let (mut storage, _changes) = storage_on(&disk);
            if is_whole(&mut storage, NEW) {
                new += 1;
            } else {
                assert!(is_whole(&mut storage, OLD), "mixed at {cut}");
                assert!(cut < changes.len(), "a finished save was lost");
                old += 1;
            }
            save(&mut storage, NEW);
            assert!(is_whole(&mut storage, NEW), "not saved again at {cut}");
        }
    }
    assert!(old > 0 && new > 0, "{old} old and {new} new worlds");
}

#[test]
fn a_power_cut_while_a_world_is_opened_loses_nothing() {
    let (mut storage, changes) = storage_on(&[]);
    save(&mut storage, OLD);
    let mut before = Vec::new();
    apply(&mut before, &changes.try_iter().collect::<Vec<_>>());
    let (storage, changes) = storage_on(&before);
    drop(storage);
    let changes: Vec<Change> = changes.try_iter().collect();
    for cut in 0..=changes.len() {
        for disk in after_power_cut(&before, &changes[..cut]) {
            let (mut storage, _changes) = storage_on(&disk);
            assert!(is_whole(&mut storage, OLD), "damaged at {cut}");
        }
    }
}
