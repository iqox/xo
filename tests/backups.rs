use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{fs, io};

use xo_config::AccessList;
use xo_player::{Caller, ServerRequest};
use xo_protocol::{BlockPalette, GameMode};
use xo_server::BackupFolder;
use xo_storage::{Backup, Storage, StorageError, StoredPlayer};
use xo_testing::TestServer;
use xo_world::{BlockUpgrades, Column, UnsavedColumn};

static PALETTE: LazyLock<Arc<BlockPalette>> = LazyLock::new(|| {
    Arc::new(xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).unwrap_or_default())
});

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("xo-backup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn names(&self) -> Vec<String> {
        let entries = fs::read_dir(&self.0).unwrap();
        let name = |entry: io::Result<fs::DirEntry>| entry.unwrap().file_name();
        let mut names: Vec<String> = entries
            .map(|entry| name(entry).into_string().unwrap())
            .collect();
        names.sort_unstable();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn block(name: &str) -> u32 {
    PALETTE.default_state(name).unwrap()
}

fn open(path: &Path) -> Storage {
    let air = block("minecraft:air");
    Storage::open(path, air, Arc::clone(&PALETTE), BlockUpgrades::default()).unwrap()
}

fn save(storage: &mut Storage, block_name: &str, item: &[u8], time: i64) {
    let columns: Vec<UnsavedColumn> = (0..20)
        .map(|x| {
            let mut column = Column::empty(block("minecraft:air"));
            column.set([1, 70, 1], block(block_name));
            UnsavedColumn {
                position: [x, 0],
                revision: 1,
                column,
            }
        })
        .collect();
    let player = StoredPlayer {
        key: b"xuid:1".to_vec(),
        value: item.to_vec(),
    };
    storage.save(&columns, &[player], time, None).unwrap();
}

fn holds(storage: &mut Storage, block_name: &str, item: &[u8], time: i64) -> bool {
    let mut columns = (0..20).map(|x| storage.load([x, 0]).unwrap().unwrap());
    columns.all(|column| column.block([1, 70, 1]) == block(block_name))
        && storage.load_player(b"xuid:1").unwrap().as_deref() == Some(item)
        && storage.time().unwrap() == Some(time)
}

#[test]
fn a_backup_holds_the_moment_it_was_asked_while_the_world_goes_on() {
    let folder = Folder::new("moment");
    let mut storage = open(&folder.file("world.redb"));
    save(&mut storage, "minecraft:stone", b"sword", 5);
    let backup = storage.backup().unwrap();
    let copy = folder.file("copy.redb");
    let is_saved = Cell::new(false);
    let written = std::thread::scope(|scope| {
        let writer = scope.spawn(|| backup.write(&copy, || false));
        save(&mut storage, "minecraft:dirt", b"apple", 9);
        is_saved.set(holds(&mut storage, "minecraft:dirt", b"apple", 9));
        writer.join().unwrap()
    });
    assert!(written.is_ok() && is_saved.get());
    assert!(holds(&mut open(&copy), "minecraft:stone", b"sword", 5));
    assert!(holds(&mut storage, "minecraft:dirt", b"apple", 9));
}

#[test]
fn a_closed_world_is_copied_without_changing_it() {
    let folder = Folder::new("closed");
    let world = folder.file("world.redb");
    save(&mut open(&world), "minecraft:stone", b"sword", 5);
    let before = fs::read(&world).unwrap();
    let copy = folder.file("copy.redb");
    let backup = Backup::of_closed(&world).unwrap();
    assert!(backup.write(&copy, || false).is_ok());
    drop(backup);
    assert!(fs::read(&world).unwrap() == before);
    assert!(holds(&mut open(&copy), "minecraft:stone", b"sword", 5));
    let _in_use = open(&world);
    assert!(Backup::of_closed(&world).is_err());
}

#[test]
fn a_backup_stops_when_asked_and_never_replaces_a_file() {
    let folder = Folder::new("stop");
    let mut storage = open(&folder.file("world.redb"));
    save(&mut storage, "minecraft:stone", b"sword", 5);
    let backup = storage.backup().unwrap();
    let stopped = backup.write(&folder.file("stopped.redb"), || true);
    assert!(matches!(stopped, Err(StorageError::Interrupted)));
    let known = folder.file("known.redb");
    fs::write(&known, "mine").unwrap();
    assert!(matches!(
        backup.write(&known, || false),
        Err(StorageError::File(_))
    ));
    assert_eq!(fs::read(&known).unwrap(), b"mine");
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn on_day(day: u32) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_766_534_400) + DAY * day
}

fn make(folder: &BackupFolder, day: u32, files: &[&str]) -> String {
    let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    let backup = folder.begin(on_day(day), &files).unwrap();
    for file in &files {
        fs::write(backup.place_for(file).unwrap(), "copy").unwrap();
    }
    backup.finish().unwrap()
}

const WORLDS: [&str; 2] = ["world.redb", "worlds/arena.redb"];

#[test]
fn only_the_newest_backups_are_kept() {
    let folder = Folder::new("keep");
    let backups = BackupFolder::new(folder.0.clone());
    assert_eq!(backups.newest().unwrap(), None);
    for day in [2, 0, 1, 3] {
        make(&backups, day, &WORLDS);
    }
    assert_eq!(backups.newest().unwrap(), Some(on_day(3)));
    assert_eq!(backups.prune(2).unwrap(), 2);
    assert_eq!(
        folder.names(),
        ["2025-12-26_00-00-00", "2025-12-27_00-00-00"]
    );
    let arena = folder.file("2025-12-27_00-00-00/worlds/arena.redb");
    assert_eq!(fs::read(arena).unwrap(), b"copy");
    assert_eq!(backups.prune(2).unwrap(), 0);
}

#[test]
fn files_the_server_did_not_make_are_never_removed() {
    let folder = Folder::new("foreign");
    let backups = BackupFolder::new(folder.0.clone());
    let noted = make(&backups, 0, &WORLDS);
    fs::write(folder.file(&noted).join("notes.txt"), "mine").unwrap();
    fs::create_dir(folder.file("2020-01-01_00-00-00")).unwrap();
    let mine = folder.file("2020-01-01_00-00-00/world.redb");
    fs::write(&mine, "mine").unwrap();
    fs::create_dir(folder.file("old worlds")).unwrap();
    fs::write(folder.file("world.redb"), "mine").unwrap();
    make(&backups, 1, &WORLDS);
    make(&backups, 2, &WORLDS);

    let outside = folder.file("world.redb");
    assert_eq!(backups.prune(1).unwrap(), 2);
    assert_eq!(fs::read(outside).unwrap(), b"mine");
    assert_eq!(fs::read(mine).unwrap(), b"mine");
    assert_eq!(
        fs::read(folder.file(&noted).join("notes.txt")).unwrap(),
        b"mine"
    );
    assert!(!folder.file(&noted).join("world.redb").exists());
    assert!(folder.file("old worlds").exists());
}

#[test]
fn a_list_that_points_outside_its_backup_is_not_followed() {
    let folder = Folder::new("outside");
    let backups = BackupFolder::new(folder.0.clone());
    let old = make(&backups, 0, &WORLDS);
    make(&backups, 1, &WORLDS);
    fs::write(folder.file("mine.redb"), "mine").unwrap();
    let list = folder.file(&old).join("xo-backup.txt");
    let changed = fs::read_to_string(&list).unwrap() + "../mine.redb\n";
    fs::write(&list, changed).unwrap();
    assert_eq!(backups.prune(1).unwrap(), 0);
    assert!(folder.file("mine.redb").exists());
    assert!(folder.file(&old).join("world.redb").exists());

    for wrong in ["../world.redb", "", "xo-backup.txt", "a\nb.redb", "./.."] {
        let begun = backups.begin(on_day(5), &[PathBuf::from(wrong)]);
        assert!(begun.is_err(), "{wrong:?}");
    }
    let absolute = folder.file("world.redb");
    assert!(backups.begin(on_day(5), &[absolute]).is_err());
    assert_eq!(folder.names().len(), 3);
}

#[test]
fn the_last_copy_of_a_world_that_is_gone_is_kept() {
    let folder = Folder::new("gone");
    let backups = BackupFolder::new(folder.0.clone());
    make(&backups, 0, &WORLDS);
    let last = make(&backups, 1, &WORLDS);
    for day in 2..5 {
        make(&backups, day, &WORLDS[..1]);
    }
    assert_eq!(backups.prune(2).unwrap(), 2);
    assert_eq!(folder.names().len(), 3);
    assert!(folder.file(&last).join("worlds/arena.redb").exists());
}

#[test]
fn settings_that_are_gone_do_not_keep_a_whole_backup() {
    let folder = Folder::new("settings");
    let backups = BackupFolder::new(folder.0.clone());
    make(&backups, 0, &["world.redb", "xo.toml", "config/duels.toml"]);
    make(&backups, 1, &["world.redb", "xo.toml"]);
    assert_eq!(backups.prune(1).unwrap(), 1);
    assert_eq!(folder.names().len(), 1);
}

#[test]
fn an_unfinished_backup_is_not_taken_for_a_finished_one() {
    let folder = Folder::new("unfinished");
    let backups = BackupFolder::new(folder.0.clone());
    let made = make(&backups, 0, &WORLDS);
    let files = WORLDS.map(PathBuf::from);
    let cut = backups.begin(on_day(1), &files).unwrap();
    fs::write(cut.place_for(&files[1]).unwrap(), "half").unwrap();
    drop(cut);
    assert_eq!(folder.names().len(), 2);
    assert_eq!(backups.newest().unwrap(), Some(on_day(0)));
    assert_eq!(backups.prune(1).unwrap(), 0);
    assert_eq!(folder.names(), [made.as_str()]);
    let abandoned = backups.begin(on_day(1), &files).unwrap();
    fs::write(abandoned.place_for(&files[1]).unwrap(), "half").unwrap();
    abandoned.abandon();
    assert_eq!(folder.names(), [made.as_str()]);
    assert!(backups.begin(on_day(0), &files).is_err());
}

#[test]
fn only_an_operator_asks_for_a_backup_and_from_any_world() {
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    server.add_world("arena", GameMode::Survival).unwrap();
    server.level_mut().set_access(AccessList::default());
    let ana = server.join("Ana");
    server.run(ana, "/backup now");
    assert!(server.asked_of_server().is_empty());

    let access = AccessList {
        operators: [(ana.to_string(), "Ana".to_owned())].into(),
        ..AccessList::default()
    };
    server.level_mut().set_access(access);
    server.run(ana, "/world tp arena");
    server.ticks(40);
    assert_eq!(server.whereabouts(ana), Some("arena"));
    server.run(ana, "/backup now");
    let asked = server.asked_of_server();
    assert_eq!(asked, [(Caller::Player(ana), ServerRequest::BackUp)]);
    server.console("backup now");
    server.console("backup");
    let asked = server.asked_of_server();
    assert_eq!(asked, [(Caller::Console, ServerRequest::BackUp)]);
}
