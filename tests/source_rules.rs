use std::path::{Path, PathBuf};

const LINE_COMMENT: [char; 2] = ['/', '/'];
const BLOCK_COMMENT: [char; 2] = ['/', '*'];
const ATTRIBUTES: [&str; 2] = [
    "#![forbid(unsafe_code)]",
    "#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]",
];
const LOCKS: [&str; 2] = ["Mutex", "RwLock"];
const VAGUE_NAMES: [&str; 7] = [
    "Manager",
    "HandlerImpl",
    "Service",
    "Helper",
    "Utils",
    "Factory",
    "Processor",
];
const DECLARATIONS: [&str; 4] = ["struct ", "enum ", "trait ", "type "];
const PURE_CRATES: [&str; 12] = [
    "binary", "command", "config", "leveldb", "nbt", "pack", "player", "protocol", "storage",
    "testing", "vanilla", "world",
];
const IO_DEPENDENCIES: [&str; 3] = ["tokio", "reqwest", "socket2"];

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

fn read(folders: &[&str]) -> Vec<(PathBuf, String)> {
    let mut found = vec![root().join("main.rs")];
    for folder in folders {
        sources(&root().join(folder), &mut found);
    }
    let read = |path: PathBuf| {
        let text = std::fs::read_to_string(&path).unwrap();
        (path, text)
    };
    found.into_iter().map(read).collect()
}

fn offences(folders: &[&str], is_wrong: impl Fn(&str) -> bool) -> Vec<String> {
    let mut offences = Vec::new();
    for (path, text) in read(folders) {
        for (number, line) in (1..).zip(text.lines()) {
            if is_wrong(line) {
                offences.push(format!("{}:{number}: {}", path.display(), line.trim()));
            }
        }
    }
    offences
}

#[test]
fn sources_have_no_comments() {
    let marks = [LINE_COMMENT, BLOCK_COMMENT].map(String::from_iter);
    let found = offences(&["crates", "tests", "examples"], |line| {
        marks.iter().any(|mark| line.contains(mark))
    });
    assert!(
        found.is_empty(),
        "say it with names and types instead: {found:#?}"
    );
}

#[test]
fn every_crate_refuses_unsafe_code_and_panics() {
    let mut roots = vec![root().join("main.rs")];
    for entry in std::fs::read_dir(root().join("crates")).unwrap() {
        roots.push(entry.unwrap().path().join("src/lib.rs"));
    }
    assert!(roots.len() > PURE_CRATES.len());
    for path in roots {
        let text = std::fs::read_to_string(&path).unwrap();
        for attribute in ATTRIBUTES {
            assert!(
                text.contains(attribute),
                "{} needs {attribute}",
                path.display()
            );
        }
    }
}

#[test]
fn state_has_one_owner_instead_of_a_lock() {
    let found = offences(&["crates"], |line| {
        let mut words = line.split(|letter: char| !letter.is_alphanumeric());
        words.any(|word| LOCKS.contains(&word))
    });
    assert!(
        found.is_empty(),
        "own the state in one task and send it messages: {found:#?}"
    );
}

#[test]
fn types_say_what_they_are() {
    let found = offences(&["crates"], |line| {
        DECLARATIONS.iter().any(|declaration| {
            let name = line.split_once(declaration).map(|(_, rest)| rest);
            let name =
                name.and_then(|rest| rest.split(|letter: char| !letter.is_alphanumeric()).next());
            name.is_some_and(|name| VAGUE_NAMES.iter().any(|vague| name.ends_with(vague)))
        })
    });
    assert!(found.is_empty(), "name what the type does: {found:#?}");
}

#[test]
fn the_core_does_not_touch_the_network() {
    for name in PURE_CRATES {
        let path = root().join("crates").join(name).join("Cargo.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        for dependency in IO_DEPENDENCIES {
            let uses = text.lines().any(|line| {
                line.strip_prefix(dependency)
                    .is_some_and(|rest| rest.starts_with([' ', '.', '=']))
            });
            assert!(!uses, "crates/{name} must not depend on {dependency}");
        }
    }
}
