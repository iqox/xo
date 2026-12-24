use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use xo_server::{LogFolder, one_entry};

const DAY: u64 = 86_400;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("xo-logs-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.0)
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        names.sort_unstable();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn day(number: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(number * DAY + 60)
}

fn read(folder: &Path, name: &str) -> String {
    fs::read_to_string(folder.join(name)).unwrap_or_default()
}

#[test]
fn each_day_has_its_file_and_old_days_go_away() {
    let folder = Folder::new("days");
    let mut logs = LogFolder::new(folder.0.clone(), 2);
    for number in 0..4 {
        assert!(logs.write("first\n", day(number)).is_ok());
        assert!(logs.write("second\n", day(number)).is_ok());
    }
    assert_eq!(folder.names(), ["1970-01-03.log", "1970-01-04.log"]);
    assert_eq!(read(&folder.0, "1970-01-04.log"), "first\nsecond\n");
}

#[test]
fn a_restart_goes_on_with_the_file_of_today() {
    let folder = Folder::new("restart");
    for line in ["before\n", "after\n"] {
        let mut logs = LogFolder::new(folder.0.clone(), 5);
        assert!(logs.write(line, day(9)).is_ok());
    }
    assert_eq!(read(&folder.0, "1970-01-10.log"), "before\nafter\n");
}

#[test]
fn files_of_other_people_are_never_removed() {
    let folder = Folder::new("others");
    assert!(fs::create_dir_all(folder.0.join("1970-01-01.log")).is_ok());
    let others = [
        "1970-13-01.log",
        "1970-1-1.log",
        "notes.log",
        "1970-01-01.txt",
    ];
    for name in others {
        assert!(fs::write(folder.0.join(name), "mine").is_ok());
    }
    let mut logs = LogFolder::new(folder.0.clone(), 1);
    assert!(logs.write("line\n", day(20)).is_ok());
    let names = folder.names();
    assert_eq!(names.len(), others.len() + 2);
    assert!(
        others
            .iter()
            .all(|name| names.contains(&(*name).to_owned()))
    );
}

#[test]
fn keeping_no_days_writes_nothing() {
    let folder = Folder::new("none");
    let mut logs = LogFolder::new(folder.0.clone(), 0);
    assert!(logs.write("line\n", day(1)).is_ok());
    assert!(!folder.0.exists());
}

#[test]
fn a_folder_that_cannot_be_written_is_tried_again_after_a_minute() {
    let folder = Folder::new("retry");
    assert!(fs::write(&folder.0, "not a folder").is_ok());
    let mut logs = LogFolder::new(folder.0.clone(), 3);
    let start = day(1);
    assert!(logs.write("lost\n", start).is_err());
    assert!(fs::remove_file(&folder.0).is_ok());
    assert!(
        logs.write("lost\n", start + Duration::from_secs(59))
            .is_ok()
    );
    assert!(!folder.0.exists());
    assert!(
        logs.write("kept\n", start + Duration::from_secs(61))
            .is_ok()
    );
    assert_eq!(read(&folder.0, "1970-01-02.log"), "kept\n");
}

#[test]
fn text_of_a_player_stays_in_its_entry() {
    let forged = "left: bye\n2026-12-24 INFO op Eve\r\u{1b}[2J\u{202e}x\n";
    let entry = one_entry(forged, false);
    assert_eq!(entry, "left: bye\n    | 2026-12-24 INFO op Eve  [2J x\n");
    assert_eq!(
        one_entry("\u{1b}[32mINFO\u{1b}[0m", true),
        "\u{1b}[32mINFO\u{1b}[0m\n"
    );
}

#[test]
fn the_days_to_keep_change_while_it_writes() {
    let folder = Folder::new("change");
    let mut logs = LogFolder::new(folder.0.clone(), 5);
    for number in 0..4 {
        assert!(logs.write("line\n", day(number)).is_ok());
    }
    logs.keep(1);
    assert!(logs.write("last\n", day(3)).is_ok());
    assert_eq!(folder.names(), ["1970-01-04.log"]);
    assert_eq!(read(&folder.0, "1970-01-04.log"), "line\nlast\n");
}
