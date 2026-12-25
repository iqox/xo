use std::collections::BTreeSet;

use xo_player::{CustomItem, MAX_CUSTOM_ITEMS, Module, Modules, PlayerRecord, Setup, SetupError};
use xo_protocol::{GameMode, SpawnCatalog};
use xo_testing::{TestServer, catalog};

const GEM: &str = "ruby:gem";

struct Ruby;

impl Module for Ruby {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.item(CustomItem::new("ruby:wand").max_stack(1))?;
        setup.item(
            CustomItem::new(GEM)
                .name("Ruby")
                .icon("ruby_gem")
                .max_stack(16),
        )
    }
}

fn ruby() -> Modules {
    Modules::default().with(|| Ruby)
}

fn completed(modules: &Modules) -> SpawnCatalog {
    let mut completed = catalog().unwrap().clone();
    let setup = modules.prepare().unwrap();
    setup.complete(&mut completed).unwrap();
    completed
}

#[test]
fn items_of_modules_are_added_after_those_of_the_game() {
    let game = catalog().unwrap();
    let catalog = completed(&ruby());
    let (known, added) = catalog.items.split_at(game.items.len());
    assert_eq!(known, &*game.items);
    let numbered: Vec<_> = added
        .iter()
        .map(|item| (item.name.as_str(), item.runtime_id))
        .collect();
    assert_eq!(numbered, [(GEM, 1_000), ("ruby:wand", 1_001)]);
    assert!(
        added
            .iter()
            .all(|item| item.component_based && item.version == 1)
    );
    let read = |path: &[&str]| {
        let mut tag = &added[0].data;
        for name in path {
            tag = tag.get(name).unwrap();
        }
        tag.clone()
    };
    let properties = ["components", "item_properties"];
    let icon = ["minecraft:icon", "textures", "default"];
    let icon = read(&[properties.as_slice(), icon.as_slice()].concat());
    assert_eq!(icon.as_str(), Some("ruby_gem"));
    let stack = read(&[properties.as_slice(), &["max_stack_size"]].concat());
    assert_eq!(stack.as_i32(), Some(16));
    let name = read(&["components", "minecraft:display_name", "value"]);
    assert_eq!(name.as_str(), Some("Ruby"));

    let sizes = [1_000, 1_001].map(|id| catalog.stack_sizes.max(id));
    assert_eq!(sizes, [16, 1]);
    let created = &catalog.creative.items;
    let numbers: BTreeSet<u32> = created.iter().map(|item| item.network_id).collect();
    assert_eq!(numbers.len(), created.len());
    let last = created.last().unwrap();
    assert_eq!(catalog.creative.item(last.network_id), Some(&last.item));
    assert_eq!(last.item.network_id, 1_001);
    assert!(catalog.creative.groups.len() > last.group_index as usize);
}

#[test]
fn a_server_without_items_of_modules_does_not_change() {
    let game = catalog().unwrap();
    let catalog = completed(&Modules::default());
    assert_eq!(catalog.items, game.items);
    assert_eq!(catalog.creative, game.creative);
    assert_eq!(catalog.stack_sizes, game.stack_sizes);
}

#[test]
fn a_player_uses_an_item_and_keeps_it_without_the_module() {
    let mut server = TestServer::with_modules(GameMode::Survival, &ruby()).unwrap();
    let ana = server.join("Ana");
    assert!(server.hold(ana, GEM, 20));
    let session = server.player(ana).unwrap();
    let counts: Vec<u16> = (0..36)
        .filter_map(|slot| session.inventory().slot(slot))
        .map(|stack| stack.count)
        .collect();
    assert_eq!(counts, [16, 4]);

    let with = completed(&ruby());
    let account = server.level().profile(ana).unwrap().account();
    server.save();
    let record = server.stored(&account).unwrap();
    let saved = record.to_disk(&with).unwrap();
    let without = PlayerRecord::from_disk(&saved, catalog().unwrap()).unwrap();
    assert_eq!(without.set_aside.len(), 2);
    assert!(without.items.slots.iter().all(Option::is_none));
    let saved = without.to_disk(catalog().unwrap()).unwrap();
    let again = PlayerRecord::from_disk(&saved, &with).unwrap();
    assert!(again.set_aside.is_empty());
    let mut counts: Vec<u16> = again
        .items
        .slots
        .iter()
        .flatten()
        .map(|s| s.count)
        .collect();
    counts.sort_unstable();
    assert_eq!(counts, [4, 16]);
}

#[test]
fn wrong_items_stop_the_start() {
    for id in [
        "gem",
        ":gem",
        "ruby:",
        "minecraft:gem",
        "Ruby:gem",
        "ruby:gem:two",
        "ruby:g'em",
        &format!("ruby:{}", "a".repeat(64)),
    ] {
        assert!(Setup::default().item(CustomItem::new(id)).is_err(), "{id}");
    }
    let gem = || CustomItem::new(GEM);
    for wrong in [
        gem().max_stack(0),
        gem().max_stack(65),
        gem().name(""),
        gem().name("a\nb"),
        gem().icon(&"a".repeat(65)),
    ] {
        assert!(Setup::default().item(wrong).is_err());
    }
    let mut setup = Setup::default();
    assert!(setup.item(gem()).is_ok());
    assert!(setup.item(gem()).is_err());
    for number in 1..MAX_CUSTOM_ITEMS {
        assert!(
            setup
                .item(CustomItem::new(&format!("ruby:i{number}")))
                .is_ok()
        );
    }
    assert!(setup.item(CustomItem::new("ruby:more")).is_err());
    let mut full = catalog().unwrap().clone();
    assert!(setup.complete(&mut full).is_ok());
}
