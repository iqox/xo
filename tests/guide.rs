use std::collections::BTreeSet;
use std::path::Path;

fn read(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    std::fs::read_to_string(path).unwrap()
}

fn words(text: &str) -> BTreeSet<&str> {
    text.split(|letter: char| !letter.is_ascii_alphanumeric() && letter != '_')
        .filter(|word| !word.is_empty())
        .collect()
}

#[test]
fn the_guide_names_everything_a_module_hears() {
    let source = read("crates/player/src/module.rs");
    let guide = read("docs/modules.md");
    let (_, methods) = source.split_once("pub trait Module:").unwrap();
    let (methods, _) = methods.split_once("\ntype ").unwrap();
    let known = words(&guide);
    let methods: Vec<&str> = methods
        .lines()
        .filter_map(|line| line.strip_prefix("    fn "))
        .filter_map(|line| line.split('(').next())
        .collect();
    assert!(methods.len() > 50, "{methods:?}");
    let missing: Vec<&&str> = methods
        .iter()
        .filter(|name| !known.contains(**name))
        .collect();
    assert!(missing.is_empty(), "not in docs/modules.md: {missing:?}");
}

#[test]
fn modules_can_use_every_constant_the_guide_names() {
    let guide = read("docs/modules.md");
    let api = read("crates/server/src/api.rs");
    let exported = words(&api);
    let spans = guide.split('`').skip(1).step_by(2);
    let is_constant = |word: &&str| {
        word.trim_matches('_').contains('_')
            && word
                .chars()
                .all(|letter| letter.is_ascii_uppercase() || letter == '_')
    };
    let missing: Vec<&str> = spans
        .filter(is_constant)
        .filter(|name| !exported.contains(name))
        .collect();
    assert!(missing.is_empty(), "not in xo_server::api: {missing:?}");
}

#[test]
fn the_guide_lists_every_command() {
    let commands = xo_player::vanilla_commands().unwrap();
    let page = read("docs/commands.md");
    let known = words(&page);
    let missing: Vec<&str> = commands
        .commands(xo_command::Access::Operator)
        .map(|command| command.name)
        .filter(|name| !known.contains(name))
        .collect();
    assert!(missing.is_empty(), "not in docs/commands.md: {missing:?}");
}
