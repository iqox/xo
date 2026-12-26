use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use xo_launcher::{
    InstalledModule, LaunchError, Program, build_plugin, create_plugin, files_of, folders_in,
    installed_modules, read_list,
};
use xo_plugins::Plugin;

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

    fn found(&self, list: &[&str]) -> Result<Vec<InstalledModule>, LaunchError> {
        let list: Vec<String> = list.iter().map(|name| (*name).to_owned()).collect();
        installed_modules(&self.0, &list)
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

fn installs(modules: &[InstalledModule]) -> String {
    let source = Program::new(modules).unwrap().source;
    let start = source.find("Modules::default()").unwrap();
    let end = source[start..].find(';').unwrap();
    source[start..start + end].split_whitespace().collect()
}

#[test]
fn only_the_folders_of_the_list_are_used_in_the_order_written() {
    let folder = Folder::new("found");
    folder.module(
        "xo-bots-main",
        "[package]\nname = \"xo-bots\"\nversion = \"1.0.0\"",
    );
    folder.module(
        "A copy (2)",
        "[package]\nname = \"lobby\"\n[dependencies]\nserde = \"1\"",
    );
    folder.module("broken", "[package");
    folder.module(".git", "not a module");
    fs::write(folder.0.join("notes.txt"), "").unwrap();
    let expected = [
        module("xo-bots", "xo-bots-main"),
        module("lobby", "A copy (2)"),
    ];
    let found = folder.found(&["xo-bots-main", "A copy (2)"]);
    assert_eq!(found.unwrap(), expected);
    assert!(folder.found(&[]).unwrap().is_empty());
    let folders = folders_in(&folder.0).unwrap();
    assert_eq!(folders, ["A copy (2)", "broken", "xo-bots-main"]);
    assert!(folders_in(&folder.0.join("missing")).unwrap().is_empty());
}

#[test]
fn the_list_is_created_empty_and_never_replaced() {
    let folder = Folder::new("list");
    let path = folder.0.join("modules.toml");
    assert!(read_list(&path).unwrap().is_empty());
    let created = fs::read_to_string(&path).unwrap();
    assert!(created.contains("# "));

    let uncommented = created.replace("# \"", "\"");
    fs::write(&path, &uncommented).unwrap();
    assert_eq!(read_list(&path).unwrap(), ["xo-bots"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), uncommented);

    fs::write(&path, "").unwrap();
    assert!(read_list(&path).unwrap().is_empty());
    for source in ["modules = \"xo-bots\"", "modules = [1]", "module = []", "["] {
        fs::write(&path, source).unwrap();
        let err = read_list(&path).unwrap_err();
        assert!(matches!(err, LaunchError::InvalidManifest { .. }), "{err}");
    }
}

#[test]
fn a_folder_that_is_not_a_module_is_explained() {
    let nested = Folder::new("nested");
    nested.module("outer/inner", "[package]\nname = \"inner\"");
    let err = nested.found(&["outer"]).unwrap_err();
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
        let err = folder.found(&["broken"]).unwrap_err();
        assert!(matches!(err, LaunchError::InvalidManifest { .. }), "{err}");
    }
}

#[test]
fn the_program_installs_the_modules_in_order() {
    let modules = [module("xo-bots", "bots"), module("lobby", "lobby")];
    assert_eq!(
        installs(&modules),
        "Modules::default().with(module_xo_bots::module).with(module_lobby::module)"
    );
}

#[test]
fn the_program_depends_on_each_folder() {
    let program = Program::new(&[module("xo-bots", "My bots")]).unwrap();
    let line = "module_xo_bots = { package = \"xo-bots\", path = \"../../modules/My bots\" }";
    assert!(program.manifest.lines().any(|written| written == line));
    assert!(program.manifest.contains("[workspace]"));
}

#[test]
fn mistakes_in_the_list_are_explained() {
    let folder = Folder::new("mistakes");
    folder.module("lobby", "[package]\nname = \"lobby\"");
    folder.module("one", "[package]\nname = \"my-game\"");
    folder.module("two", "[package]\nname = \"my_game\"");
    for name in ["duels", "Lobby", "../lobby", ".", "", "lobby/"] {
        let err = folder.found(&[name]).unwrap_err();
        assert!(matches!(&err, LaunchError::UnknownModule { module, .. } if module == name));
        assert!(err.to_string().contains("lobby, one, two"), "{err}");
    }
    let twice = folder.found(&["lobby", "lobby"]);
    assert!(matches!(twice, Err(LaunchError::WrittenTwice(name)) if name == "lobby"));
    let same = Program::new(&folder.found(&["one", "two"]).unwrap());
    assert!(matches!(same, Err(LaunchError::RepeatedModule { .. })));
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

#[test]
fn the_program_shares_the_libraries_already_built_for_the_launcher() {
    let features = |manifest: &str| -> Vec<String> {
        let manifest: toml::Table = toml::from_str(manifest).unwrap();
        let features = manifest["dependencies"]["tokio"]["features"].as_array();
        let names = features.unwrap().iter().map(|name| name.as_str().unwrap());
        names.map(str::to_owned).collect()
    };
    let launcher = concat!(env!("CARGO_MANIFEST_DIR"), "/crates/launcher/Cargo.toml");
    let launcher = features(&fs::read_to_string(launcher).unwrap());
    let server = concat!(env!("CARGO_MANIFEST_DIR"), "/crates/server/Cargo.toml");
    let server = features(&fs::read_to_string(server).unwrap());
    let program = features(&Program::new(&[]).unwrap().manifest);
    for feature in launcher {
        let is_shared = program.contains(&feature) || server.contains(&feature);
        assert!(is_shared, "{feature} would build tokio twice");
    }
}

#[test]
fn a_new_plugin_compiles_and_loads() {
    let folder = Folder::new("workshop");
    let made = create_plugin(&folder.0, "my-greeter").unwrap();
    assert!(create_plugin(&folder.0, "my-greeter").is_err());

    let manifest = made.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kit = concat!(env!("CARGO_MANIFEST_DIR"), "/crates/plugin").replace('\\', "/");
    let text: Vec<String> = text
        .lines()
        .map(|line| match line.starts_with("xo = ") {
            true => format!("xo = {{ package = \"xo-plugin\", path = \"{kit}\" }}"),
            false => line.to_owned(),
        })
        .collect();
    fs::write(&manifest, text.join("\n")).unwrap();

    let file = build_plugin(&folder.0, "my-greeter".as_ref()).unwrap();
    assert_eq!(file, folder.0.join("plugins/my-greeter.wasm"));
    let plugin = Plugin::load("my-greeter", &fs::read(file).unwrap()).unwrap();
    assert_eq!(plugin.commands()[0].name, "heal");
    assert_eq!(fs::read_dir(folder.0.join("plugins")).unwrap().count(), 1);
}

#[test]
fn a_plugin_needs_a_plain_name() {
    let folder = Folder::new("names");
    for name in [
        "",
        "../out",
        "My",
        "1up",
        "a b",
        "a/b",
        "-a",
        &"a".repeat(65),
    ] {
        let made = create_plugin(&folder.0, name);
        assert!(
            matches!(made, Err(LaunchError::InvalidPluginName(_))),
            "{name}"
        );
    }
    let missing = build_plugin(&folder.0, "missing".as_ref());
    assert!(matches!(missing, Err(LaunchError::NoPlugin(_))));
}
