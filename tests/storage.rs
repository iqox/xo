use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};

use redb::backends::InMemoryBackend;
use redb::{Database, StorageBackend};
use xo_protocol::BlockPalette;
use xo_storage::{MAX_SNAPSHOT_BYTES, Snapshot, Storage, StorageError, StoredPlayer};
use xo_world::{BlockUpgrades, Column, DiskError, MIN_Y, SavedColumn, UnsavedColumn};

static PALETTE: LazyLock<Arc<BlockPalette>> = LazyLock::new(|| {
    Arc::new(xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).unwrap_or_default())
});

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("xo-{name}-{}", std::process::id()));
        assert!(std::fs::create_dir_all(&path).is_ok());
        Self(path)
    }

    fn world(&self) -> PathBuf {
        self.0.join("world.redb")
    }

    fn open(&self) -> Storage {
        self.open_with(Arc::clone(&PALETTE))
    }

    fn open_with(&self, palette: Arc<BlockPalette>) -> Storage {
        match Storage::open(
            &self.world(),
            block("minecraft:air"),
            palette,
            BlockUpgrades::default(),
        ) {
            Ok(storage) => storage,
            Err(err) => unreachable!("{err}"),
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn block(name: &str) -> u32 {
    PALETTE.default_state(name).unwrap_or_default()
}

fn column(blocks: &[([i32; 3], u32)]) -> Column {
    let mut column = Column::empty(block("minecraft:air"));
    for (position, block) in blocks {
        column.set(*position, *block);
    }
    column
}

fn snapshot(storage: &mut Storage) -> Arc<Snapshot> {
    match storage.snapshot(MAX_SNAPSHOT_BYTES) {
        Ok(snapshot) => snapshot,
        Err(err) => unreachable!("{err}"),
    }
}

fn save(storage: &mut Storage, position: [i32; 2], column: Column) {
    let unsaved = UnsavedColumn {
        position,
        revision: 7,
        column,
    };
    let Ok(report) = storage.save(&[unsaved], &[], 0, None) else {
        unreachable!("the column must be saved");
    };
    let saved = SavedColumn {
        position,
        revision: 7,
    };
    assert_eq!(report.saved, [saved]);
    assert!(report.refused.is_empty());
}

fn loaded(storage: &mut Storage, position: [i32; 2]) -> Column {
    match storage.load(position) {
        Ok(Some(column)) => column,
        other => unreachable!("{other:?}"),
    }
}

#[test]
fn columns_survive_closing_the_world() {
    let folder = Folder::new("reopen");
    let stone = block("minecraft:stone");
    let mut storage = folder.open();
    assert!(matches!(storage.load([0, 0]), Ok(None)));
    for position in [[0, 0], [-1, 0], [0, -1], [i32::MIN, i32::MAX]] {
        save(&mut storage, position, column(&[([1, 100, 2], stone)]));
    }
    drop(storage);
    let mut storage = folder.open();
    for position in [[0, 0], [-1, 0], [0, -1], [i32::MIN, i32::MAX]] {
        assert_eq!(loaded(&mut storage, position).block([1, 100, 2]), stone);
    }
    assert!(matches!(storage.load([1, 0]), Ok(None)));
    assert!(matches!(storage.load([-1, -1]), Ok(None)));
}

#[test]
fn saving_again_replaces_the_whole_column() {
    let folder = Folder::new("replace");
    let (stone, dirt) = (block("minecraft:stone"), block("minecraft:dirt"));
    let mut storage = folder.open();
    save(
        &mut storage,
        [3, 4],
        column(&[([0, MIN_Y, 0], stone), ([0, 200, 0], stone)]),
    );
    save(&mut storage, [3, 4], column(&[([0, MIN_Y, 0], dirt)]));
    let column = loaded(&mut storage, [3, 4]);
    assert_eq!(column.block([0, MIN_Y, 0]), dirt);
    assert_eq!(column.block([0, 200, 0]), block("minecraft:air"));
}

#[test]
fn a_column_that_cannot_be_stored_does_not_stop_the_others() {
    let folder = Folder::new("refused");
    let mut storage = folder.open();
    let unsaved = [12_345, block("minecraft:stone")].map(|block| UnsavedColumn {
        position: [i32::from(block != 12_345), 0],
        revision: 1,
        column: column(&[([0, 0, 0], block)]),
    });
    let Ok(report) = storage.save(&unsaved, &[], 0, None) else {
        unreachable!("the save must succeed");
    };
    assert_eq!(report.saved, [unsaved[1].saved()]);
    assert_eq!(report.refused, [([0, 0], DiskError::UnknownBlock(12_345))]);
    assert!(matches!(storage.load([0, 0]), Ok(None)));
    assert!(matches!(storage.load([1, 0]), Ok(Some(_))));
}

#[test]
fn a_column_with_unknown_blocks_is_an_error_and_stays_intact() {
    let folder = Folder::new("unknown");
    let stone = block("minecraft:stone");
    save(&mut folder.open(), [0, 0], column(&[([0, 0, 0], stone)]));
    let mut storage = folder.open_with(Arc::new(BlockPalette::default()));
    assert!(matches!(
        storage.load([0, 0]),
        Err(StorageError::Column(DiskError::UnknownState(_)))
    ));
    drop(storage);
    assert_eq!(loaded(&mut folder.open(), [0, 0]).block([0, 0, 0]), stone);
}

#[test]
fn an_unfinished_creation_is_started_again() {
    let folder = Folder::new("unfinished");
    let unfinished = folder.0.join("world.redb.new");
    assert!(std::fs::write(&unfinished, vec![0; 9_000]).is_ok());
    let mut storage = folder.open();
    assert!(matches!(storage.load([0, 0]), Ok(None)));
    assert!(!unfinished.exists());
}

#[test]
fn a_file_that_is_not_a_world_is_refused_and_kept() {
    let folder = Folder::new("foreign");
    assert!(std::fs::write(folder.world(), b"not a world").is_ok());
    let opened = Storage::open(
        &folder.world(),
        0,
        Arc::clone(&PALETTE),
        BlockUpgrades::default(),
    );
    assert!(matches!(opened, Err(StorageError::Database(_))));
    assert!(std::fs::read(folder.world()).is_ok_and(|bytes| bytes == b"not a world"));
}

fn player(key: &[u8], value: &[u8]) -> StoredPlayer {
    StoredPlayer {
        key: key.to_vec(),
        value: value.to_vec(),
    }
}

fn load_player(storage: &mut Storage, key: &[u8]) -> Option<Vec<u8>> {
    match storage.load_player(key) {
        Ok(player) => player,
        Err(err) => unreachable!("{err}"),
    }
}

#[test]
fn players_and_columns_of_a_save_survive_closing_the_world() {
    let folder = Folder::new("players");
    let mut storage = folder.open();
    assert_eq!(load_player(&mut storage, b"xuid:1"), None);
    let unsaved = UnsavedColumn {
        position: [0, 0],
        revision: 1,
        column: column(&[([0, 0, 0], block("minecraft:stone"))]),
    };
    let players = [player(b"xuid:1", b"first"), player(b"xuid:12", b"other")];
    assert!(storage.save(&[unsaved], &players, 0, None).is_ok());
    assert!(
        storage
            .save(&[], &[player(b"xuid:1", b"second")], 0, None)
            .is_ok()
    );
    drop(storage);
    let mut storage = folder.open();
    let mut read = |key| load_player(&mut storage, key);
    assert_eq!(read(b"xuid:1").as_deref(), Some(b"second".as_slice()));
    assert_eq!(read(b"xuid:12").as_deref(), Some(b"other".as_slice()));
    assert_eq!(read(b"xuid:"), None);
    assert!(matches!(storage.load([0, 0]), Ok(Some(_))));
}

#[derive(Clone, Debug)]
struct Disk {
    contents: Arc<InMemoryBackend>,
    is_full: Arc<AtomicBool>,
}

impl Disk {
    fn new() -> Self {
        Self {
            contents: Arc::new(InMemoryBackend::new()),
            is_full: Arc::default(),
        }
    }

    fn fill(&self, is_full: bool) {
        self.is_full.store(is_full, Ordering::SeqCst);
    }

    fn check(&self) -> io::Result<()> {
        if self.is_full.load(Ordering::SeqCst) {
            return Err(io::Error::other("the disk is full"));
        }
        Ok(())
    }

    fn storage(&self) -> Storage {
        let disk = self.clone();
        let open = move || Ok(Database::builder().create_with_backend(disk.clone())?);
        let air = block("minecraft:air");
        match Storage::opened_by(open, air, Arc::clone(&PALETTE), BlockUpgrades::default()) {
            Ok(storage) => storage,
            Err(err) => unreachable!("{err}"),
        }
    }
}

impl StorageBackend for Disk {
    fn len(&self) -> io::Result<u64> {
        self.contents.len()
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
        self.contents.read(offset, out)
    }

    fn set_len(&self, len: u64) -> io::Result<()> {
        self.check()?;
        self.contents.set_len(len)
    }

    fn sync_data(&self) -> io::Result<()> {
        self.contents.sync_data()
    }

    fn write(&self, offset: u64, data: &[u8]) -> io::Result<()> {
        self.check()?;
        self.contents.write(offset, data)
    }
}

#[test]
fn saving_works_again_once_the_disk_recovers() {
    let disk = Disk::new();
    let mut storage = disk.storage();
    let stone = block("minecraft:stone");
    save(&mut storage, [0, 0], column(&[([0, 0, 0], stone)]));
    assert!(
        storage
            .save(&[], &[player(b"xuid:1", b"first")], 0, None)
            .is_ok()
    );

    disk.fill(true);
    for _ in 0..3 {
        let refused = storage.save(&[], &[player(b"xuid:1", b"second")], 0, None);
        assert!(matches!(refused, Err(StorageError::Database(_))));
    }

    disk.fill(false);
    assert_eq!(loaded(&mut storage, [0, 0]).block([0, 0, 0]), stone);
    assert_eq!(
        load_player(&mut storage, b"xuid:1").as_deref(),
        Some(b"first".as_slice())
    );
    assert!(
        storage
            .save(&[], &[player(b"xuid:1", b"second")], 0, None)
            .is_ok()
    );
    drop(storage);
    let mut storage = disk.storage();
    assert_eq!(
        load_player(&mut storage, b"xuid:1").as_deref(),
        Some(b"second".as_slice())
    );
    assert_eq!(loaded(&mut storage, [0, 0]).block([0, 0, 0]), stone);
}

#[test]
fn the_time_is_kept_with_the_world() {
    let folder = Folder::new("time");
    let mut storage = folder.open();
    assert!(matches!(storage.time(), Ok(None)));
    for time in [i64::MIN, 13_000] {
        assert!(storage.save(&[], &[], time, None).is_ok());
        drop(storage);
        storage = folder.open();
        assert!(matches!(storage.time(), Ok(Some(stored)) if stored == time));
    }
}

#[test]
fn a_moved_spawn_is_kept_until_it_moves_again() {
    let folder = Folder::new("spawn");
    let mut storage = folder.open();
    assert!(matches!(storage.spawn(), Ok(None)));
    let place = [-7, i32::MIN, i32::MAX];
    for (saved, kept) in [
        (Some([1, 2, 3]), [1, 2, 3]),
        (Some(place), place),
        (None, place),
    ] {
        assert!(storage.save(&[], &[], 0, saved).is_ok());
        drop(storage);
        storage = folder.open();
        assert!(matches!(storage.spawn(), Ok(Some(stored)) if stored == kept));
    }
}

#[test]
fn a_snapshot_does_not_change_and_does_not_need_the_file() {
    let folder = Folder::new("snapshot");
    let (stone, dirt) = (block("minecraft:stone"), block("minecraft:dirt"));
    let mut storage = folder.open();
    save(&mut storage, [0, 0], column(&[([0, 70, 0], stone)]));
    let snapshot = snapshot(&mut storage);
    save(&mut storage, [0, 0], column(&[([0, 70, 0], dirt)]));
    save(&mut storage, [1, 0], column(&[([0, 70, 0], dirt)]));
    let seen = snapshot.load([0, 0]).ok().flatten();
    assert_eq!(seen.map(|column| column.block([0, 70, 0])), Some(stone));
    assert!(matches!(snapshot.load([1, 0]), Ok(None)));
    assert_eq!(loaded(&mut storage, [0, 0]).block([0, 70, 0]), dirt);
    drop(storage);
    let mut storage = folder.open();
    save(&mut storage, [0, 0], column(&[]));
    let seen = snapshot.load([0, 0]).ok().flatten();
    assert_eq!(seen.map(|column| column.block([0, 70, 0])), Some(stone));
}

#[test]
fn the_file_stays_small_while_a_snapshot_is_kept() {
    let folder = Folder::new("small");
    let blocks = [block("minecraft:stone"), block("minecraft:dirt")];
    let mut storage = folder.open();
    save(&mut storage, [0, 0], column(&[([0, 70, 0], blocks[0])]));
    let snapshot = snapshot(&mut storage);
    for number in 0..200 {
        let changed = column(&[([0, 70, 0], blocks[number % 2])]);
        save(&mut storage, [0, 0], changed);
    }
    let bytes = std::fs::metadata(folder.world()).map(|file| file.len());
    assert!(matches!(bytes, Ok(..=1_000_000)), "{bytes:?}");
    assert!(matches!(snapshot.load([0, 0]), Ok(Some(_))));
}

#[test]
fn a_world_with_too_many_bytes_has_no_snapshot() {
    const LIMIT: usize = 10_000;
    let folder = Folder::new("limit");
    let stone = block("minecraft:stone");
    let mut storage = folder.open();
    save(&mut storage, [0, 0], column(&[([0, 70, 0], stone)]));
    assert!(storage.snapshot(LIMIT).is_ok());
    for x in 1..30 {
        save(&mut storage, [x, 0], column(&[([0, 70, 0], stone)]));
    }
    let Err(error) = storage.snapshot(LIMIT) else {
        unreachable!("the world is over the limit");
    };
    assert!(matches!(error, StorageError::TooLarge(LIMIT)));
    assert_eq!(
        error.to_string(),
        "the world has more than 10000 bytes of saved blocks and is too large to copy"
    );
    assert!(storage.snapshot(MAX_SNAPSHOT_BYTES).is_ok());
}

#[test]
fn snapshots_of_an_unchanged_world_are_shared_and_freed() {
    let folder = Folder::new("shared");
    let stone = block("minecraft:stone");
    let mut storage = folder.open();
    save(&mut storage, [0, 0], column(&[([0, 70, 0], stone)]));
    let first = snapshot(&mut storage);
    assert!(
        storage
            .save(&[], &[player(b"xuid:1", b"a")], 5, None)
            .is_ok()
    );
    let second = snapshot(&mut storage);
    assert!(Arc::ptr_eq(&first, &second));
    save(&mut storage, [1, 0], column(&[([0, 70, 0], stone)]));
    let third = snapshot(&mut storage);
    assert!(!Arc::ptr_eq(&first, &third));
    assert!(matches!(third.load([1, 0]), Ok(Some(_))));
    let old = Arc::downgrade(&first);
    drop(first);
    assert!(old.upgrade().is_some());
    drop(second);
    assert!(old.upgrade().is_none());
}

#[test]
fn a_damaged_file_never_stops_the_storage() {
    let folder = Folder::new("damaged");
    let mut storage = folder.open();
    let stone = block("minecraft:stone");
    for x in 0..40 {
        let blocks: Vec<_> = (0..200)
            .map(|n| ([n % 16, n / 16 * 5, x % 16], stone))
            .collect();
        save(&mut storage, [x, 0], column(&blocks));
    }
    drop(storage);
    let healthy = std::fs::read(folder.world()).unwrap_or_default();
    let mut dice = 7_u64;
    let mut roll = move |sides: usize| {
        dice = dice
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (dice >> 33) as usize % sides
    };
    let mut unreadable = 0;
    for round in 0..60 {
        let mut damaged = healthy.clone();
        for _ in 0..40 {
            let at = 4096 + roll(damaged.len() - 4096);
            damaged[at] = roll(256) as u8;
        }
        let world = folder.0.join(format!("{round}.redb"));
        assert!(std::fs::write(&world, &damaged).is_ok());
        let opened = Storage::open(
            &world,
            block("minecraft:air"),
            Arc::clone(&PALETTE),
            BlockUpgrades::default(),
        );
        if let Ok(mut storage) = opened {
            unreadable += (0..40).filter(|x| storage.load([*x, 0]).is_err()).count();
        }
        let _ = std::fs::remove_file(&world);
    }
    assert!(unreadable > 0);
}
