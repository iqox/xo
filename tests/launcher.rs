use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use xo_config::{ConfigError, ServerConfig};
use xo_launcher::{InstalledModule, LaunchError, Program, files_of, installed_modules};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("xo-launcher-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn module(&self, folder: &str, manifest: &str) {
        fs::create_dir_all(self.0.join(folder)).unwrap();
        fs::write(self.0.join(folder).join("Cargo.toml"), manifest).unwrap();
    }

    fn found(&self) -> Result<Vec<InstalledModule>, LaunchError> {
        installed_modules(&self.0)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn module(name: &str, folder: &str) -> InstalledModule {
    InstalledModule {
        name: name.to_owned(),
        folder: folder.to_owned(),
    }
}

fn config(source: &str) -> ServerConfig {
    ServerConfig::parse(source).unwrap()
}

fn worlds_line(modules: &[InstalledModule], settings: &str) -> String {
    let source = Program::new(modules, &config(settings)).unwrap().source;
    let start = source.find("Worlds::new").unwrap();
    let end = source[start..].find(';').unwrap();
    source[start..start + end].split_whitespace().collect()
}

#[test]
fn a_module_is_found_by_its_folder_whatever_its_name() {
    let folder = Folder::new("found");
    folder.module(
        "xo-bots-main",
        "[package]\nname = \"xo-bots\"\nversion = \"1.0.0\"",
    );
    folder.module(
        "A copy (2)",
        "[package]\nname = \"lobby\"\n[dependencies]\nserde = \"1\"",
    );
    folder.module(".git", "not a module");
    fs::write(folder.0.join("notes.txt"), "").unwrap();
    let expected = [
        module("lobby", "A copy (2)"),
        module("xo-bots", "xo-bots-main"),
    ];
    assert_eq!(folder.found().unwrap(), expected);
    assert!(
        installed_modules(&folder.0.join("missing"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_folder_that_is_not_a_module_is_explained() {
    let nested = Folder::new("nested");
    nested.module("outer/inner", "[package]\nname = \"inner\"");
    let err = nested.found().unwrap_err();
    assert!(matches!(&err, LaunchError::NoManifest(path) if path.ends_with("outer")));

    for (index, manifest) in [
        "",
        "[workspace]",
        "[package",
        "[package]\nname = \"a\\\" }\"",
    ]
    .into_iter()
    .enumerate()
    {
        let folder = Folder::new(&format!("invalid{index}"));
        folder.module("broken", manifest);
        let err = folder.found().unwrap_err();
        assert!(matches!(err, LaunchError::InvalidManifest { .. }), "{err}");
    }
}

#[test]
fn a_module_without_a_world_goes_to_the_main_one() {
    let modules = [module("lobby", "lobby"), module("xo-bots", "bots")];
    assert_eq!(
        worlds_line(&modules, ""),
        "Worlds::new(Modules::default().with(module_lobby::module).with(module_xo_bots::module))"
    );
    let settings =
        "[[worlds]]\nname = \"arena\"\nmodules = [\"xo-bots\"]\n[[worlds]]\nname = \"sky\"";
    assert_eq!(
        worlds_line(&modules, settings),
        "Worlds::new(Modules::default().with(module_lobby::module))\
         .with(\"arena\",Modules::default().with(module_xo_bots::module))"
    );
}

#[test]
fn a_module_can_be_in_several_worlds_in_the_order_written() {
    let modules = [module("a", "a"), module("b", "b")];
    let settings =
        "[world]\nmodules = [\"b\", \"a\"]\n[[worlds]]\nname = \"arena\"\nmodules = [\"a\"]";
    assert_eq!(
        worlds_line(&modules, settings),
        "Worlds::new(Modules::default().with(module_b::module).with(module_a::module))\
         .with(\"arena\",Modules::default().with(module_a::module))"
    );
}

#[test]
fn the_program_depends_on_each_folder() {
    let program = Program::new(&[module("xo-bots", "My bots")], &config("")).unwrap();
    let line = "module_xo_bots = { package = \"xo-bots\", path = \"../../modules/My bots\" }";
    assert!(program.manifest.lines().any(|written| written == line));
    assert!(program.manifest.contains("[workspace]"));
}

#[test]
fn mistakes_in_the_settings_name_the_module_and_the_world() {
    let modules = [module("lobby", "lobby")];
    let settings = "[[worlds]]\nname = \"arena\"\nmodules = [\"duels\"]";
    let err = Program::new(&modules, &config(settings))
        .unwrap_err()
        .to_string();
    assert!(
        ["duels", "arena", "lobby"]
            .iter()
            .all(|part| err.contains(part)),
        "{err}"
    );
    let nothing = Program::new(&[], &config("[world]\nmodules = [\"duels\"]"));
    assert!(matches!(nothing, Err(LaunchError::UnknownModule { .. })));

    let spelled = "[world]\nmodules = [\"lobby\", \"Lobby\"]";
    let same = Program::new(&modules, &config(spelled));
    assert!(matches!(same, Err(LaunchError::UnknownModule { .. })));

    let twice = [module("my-game", "one"), module("my_game", "two")];
    let repeated = Program::new(&twice, &config(""));
    assert!(matches!(repeated, Err(LaunchError::RepeatedModule { .. })));

    let settings = ServerConfig::parse("[world]\nmodules = [\"a\", \"a\"]");
    assert_eq!(settings, Err(ConfigError::RepeatedModule("a".to_owned())));
}

#[test]
fn a_module_put_back_to_an_older_version_is_noticed() {
    let folder = Folder::new("older");
    folder.module("game/src", "new version");
    let game = folder.0.join("game");
    let source = game.join("src").join("Cargo.toml");
    let before = files_of(&game).unwrap();
    assert_eq!(files_of(&game).unwrap(), before);

    folder.module("game/target", "built");
    folder.module("game/.git", "history");
    assert_eq!(files_of(&game).unwrap(), before);

    let long_ago = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let file = fs::File::options().write(true).open(&source).unwrap();
    file.set_modified(long_ago).unwrap();
    drop(file);
    assert_ne!(files_of(&game).unwrap(), before);
}
