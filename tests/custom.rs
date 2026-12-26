use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use xo_nbt::NbtTag;
use xo_player::{
    CustomBlock, CustomItem, Harvest, MAX_CUSTOM_BLOCKS, MAX_CUSTOM_ITEMS, MiningConditions,
    Module, Modules, PlayerRecord, Setup, SetupError, drops_of, progress_per_tick,
};
use xo_plugins::{Plugin, Plugins};
use xo_protocol::{GameMode, SpawnCatalog};
use xo_testing::{GROUND, TestServer, catalog};
use xo_vanilla::network_block_hash;
use xo_world::{BlockUpgrades, Column, DiskRecord};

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

const LAMP: &str = "ruby:lamp";
const LIT: &str = "ruby:lit";

fn ruby_plugin() -> Plugin {
    static PLUGIN: OnceLock<Plugin> = OnceLock::new();
    let load = || {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ruby-plugin");
        let manifest = root.join("examples/ruby-plugin/Cargo.toml");
        let built = Command::new(env!("CARGO"))
            .args(["build", "--release", "--locked"])
            .args(["--target", "wasm32-wasip1"])
            .arg("--manifest-path")
            .arg(&manifest)
            .arg("--target-dir")
            .arg(&target)
            .status();
        assert!(built.is_ok_and(|status| status.success()));
        let code = std::fs::read(target.join("wasm32-wasip1/release/ruby.wasm")).unwrap();
        Plugin::load("ruby", &code).unwrap()
    };
    PLUGIN.get_or_init(load).clone()
}

fn both() -> [Modules; 2] {
    let plugins: Plugins = [ruby_plugin()].into_iter().collect();
    [
        Modules::default().with(ruby::module),
        plugins.add_to(Modules::default()),
    ]
}

fn states(lit: i8) -> BTreeMap<String, NbtTag> {
    BTreeMap::from([(LIT.to_owned(), NbtTag::Byte(lit))])
}

fn field<'a>(tag: &'a NbtTag, path: &[&str]) -> &'a NbtTag {
    path.iter().fold(tag, |tag, name| tag.get(name).unwrap())
}

#[test]
fn blocks_of_modules_are_added_to_the_whole_catalog() {
    let game = catalog().unwrap();
    for modules in both() {
        let mut setup = modules.prepare().unwrap();
        assert!(setup.are_packs_required());
        assert_eq!(setup.take_packs().len(), 1);
        let catalog = completed(&modules);
        assert_eq!(catalog.blocks.len(), game.blocks.len() + 3);
        let [dark, lit] = [0, 1].map(|lit| network_block_hash(LAMP, &states(lit)).unwrap());
        assert_eq!(catalog.blocks.default_state(LAMP), Some(dark));
        assert_eq!(catalog.blocks.hash(LAMP, &states(1)), Some(lit));

        let added = &catalog.items[game.items.len()..];
        let added: Vec<_> = added
            .iter()
            .map(|item| {
                let kind = (item.component_based, item.version);
                (item.name.as_str(), item.runtime_id, kind)
            })
            .collect();
        let expected = [
            ("ruby:block", 1_000, (false, 2)),
            ("ruby:gem", 1_001, (true, 1)),
            (LAMP, 1_002, (false, 2)),
        ];
        assert_eq!(added, expected);
        let created = catalog.creative.items.iter();
        let lamp = created.map(|created| &created.item);
        let lamp = lamp.filter(|item| item.network_id == 1_002);
        let placed: Vec<u32> = lamp
            .map(|item| item.block_runtime_id.cast_unsigned())
            .collect();
        assert_eq!(placed, [dark]);

        let names: Vec<&str> = catalog
            .custom_blocks
            .iter()
            .map(|block| block.name.as_str())
            .collect();
        assert_eq!(names, ["ruby:block", LAMP]);
        let lamp = &catalog.custom_blocks[1].data;
        let number = field(lamp, &["vanilla_block_data", "block_id"]);
        assert_eq!(number.as_i32(), Some(10_001));
        let NbtTag::List(properties) = field(lamp, &["properties"]) else {
            unreachable!("{lamp:?}")
        };
        assert_eq!(field(&properties[0], &["name"]).as_str(), Some(LIT));
        let values = NbtTag::List(vec![NbtTag::Byte(0), NbtTag::Byte(1)]);
        assert_eq!(field(&properties[0], &["enum"]), &values);
        let NbtTag::List(permutations) = field(lamp, &["permutations"]) else {
            unreachable!("{lamp:?}")
        };
        let condition = field(&permutations[0], &["condition"]).as_str();
        assert_eq!(condition, Some("query.block_state('ruby:lit')"));
        let light = ["components", "minecraft:light_emission", "emission"];
        assert_eq!(field(&permutations[0], &light), &NbtTag::Byte(15));
        assert!(game.custom_blocks.is_empty());
    }
}

#[test]
fn a_block_of_a_module_is_placed_switched_and_broken() {
    for modules in both() {
        let mut server = TestServer::with_modules(GameMode::Survival, &modules).unwrap();
        let ana = server.join("Ana");
        assert!(server.hold(ana, LAMP, 1));
        let floor = [2, GROUND, 0];
        let lamp = [2, GROUND + 1, 0];
        server.click_block(ana, floor);
        assert_eq!(server.block_at(lamp), Some(LAMP));
        let lit = |server: &TestServer| {
            let level = server.level();
            level.block_property(level.world().block(lamp).unwrap(), LIT)
        };
        assert_eq!(lit(&server), Some(0));
        server.click_block(ana, lamp);
        server.tick();
        assert_eq!(lit(&server), Some(1));
        server.click_block(ana, lamp);
        server.tick();
        assert_eq!(lit(&server), Some(0));
    }
}

#[test]
fn a_block_of_a_module_takes_its_time_with_every_tool_and_drops_itself() {
    for modules in both() {
        let catalog = completed(&modules);
        let mining = catalog.mining.block(LAMP).unwrap();
        let item = |name: &str| {
            let mut items = catalog.items.iter();
            i32::from(items.find(|item| item.name == name).unwrap().runtime_id)
        };
        let pickaxe = catalog.mining.tool(item("minecraft:diamond_pickaxe"));
        assert!(pickaxe.is_some());
        for tool in [None, pickaxe] {
            let progress = progress_per_tick(mining, tool, MiningConditions::default());
            assert!((progress - 0.1).abs() < 0.000_001, "{progress}");
        }
        let state = catalog.blocks.hash(LAMP, &states(1)).unwrap();
        let state = catalog.blocks.state(state).unwrap();
        let harvest = Harvest {
            tool: None,
            has_silk_touch: false,
            fortune: 0,
        };
        let drops = drops_of(&catalog.mining, state, harvest, &mut || 0.5);
        assert_eq!(drops.len(), 1);
        assert_eq!((drops[0].network_id, drops[0].count), (item(LAMP), 1));
    }
}

fn saved(column: &Column, catalog: &SpawnCatalog) -> Vec<DiskRecord> {
    column.to_disk([0, 0], &catalog.blocks).unwrap()
}

fn loaded(records: &[DiskRecord], catalog: &SpawnCatalog) -> Column {
    let air = catalog.blocks.default_state("minecraft:air").unwrap();
    let upgrades = BlockUpgrades::decode(xo_vanilla::BLOCK_UPGRADES_NBT).unwrap();
    let records = records
        .iter()
        .filter_map(|record| Some((record.key.as_slice(), record.value.as_deref()?)));
    let column = Column::from_disk([0, 0], air, &catalog.blocks, &upgrades, records);
    column.unwrap().unwrap()
}

#[test]
fn blocks_wait_in_the_world_while_their_module_is_removed() {
    let game = catalog().unwrap();
    for modules in both() {
        let with = completed(&modules);
        let lit = with.blocks.hash(LAMP, &states(1)).unwrap();
        let stone = game.blocks.default_state("minecraft:stone").unwrap();
        let unknown = game.blocks.default_state("minecraft:unknown").unwrap();
        let air = game.blocks.default_state("minecraft:air").unwrap();
        let mut column = Column::empty(air);
        column.set([1, 2, 3], lit);
        let records = saved(&column, &with);

        let mut without = loaded(&records, game);
        assert_eq!(without.block([1, 2, 3]), unknown);
        without.set([1, 3, 3], stone);
        let records = saved(&without, game);

        let again = loaded(&records, &with);
        assert_eq!(again.block([1, 2, 3]), lit);
        assert_eq!(again.block([1, 3, 3]), stone);
    }
}

#[test]
fn wrong_blocks_stop_the_start() {
    let lamp = || CustomBlock::new(LAMP);
    let many = |name: &str| (name.to_owned(), 0..16);
    let crowded = ["ruby:a", "ruby:b", "ruby:c"].map(many);
    let crowded = crowded
        .into_iter()
        .fold(lamp(), |lamp, (name, values)| lamp.property(&name, values));
    for wrong in [
        CustomBlock::new("minecraft:lamp"),
        lamp().name(""),
        lamp().texture(""),
        lamp().light(16),
        lamp().seconds_to_break(-1.0),
        lamp().seconds_to_break(f32::NAN),
        lamp().property("lit", [true]),
        lamp().property("ruby:l'it", [true]),
        lamp().property::<bool>(LIT, []),
        lamp().property(LIT, [true, true]),
        lamp().property(LIT, 0..),
        lamp().property(LIT, [true]).property(LIT, [true]),
        lamp().when(LIT, true, |look| look),
        lamp().property(LIT, [0, 1]).when(LIT, 2, |look| look),
        lamp()
            .property(LIT, [0, 1])
            .when(LIT, 1, |look| look.light(16)),
        crowded,
    ] {
        assert!(Setup::default().block(wrong.clone()).is_err(), "{wrong:?}");
    }
    let mut setup = Setup::default();
    assert!(setup.block(lamp()).is_ok());
    assert!(setup.block(lamp()).is_err());
    assert!(setup.item(CustomItem::new(LAMP)).is_err());
    let full = |number: usize| {
        let block = CustomBlock::new(&format!("ruby:b{number}"));
        block.property("ruby:a", 0..16).property("ruby:b", 0..16)
    };
    let accepted = (0..100).take_while(|number| setup.block(full(*number)).is_ok());
    assert_eq!(accepted.count(), 63);
    let mut setup = Setup::default();
    for number in 0..MAX_CUSTOM_BLOCKS {
        let block = CustomBlock::new(&format!("ruby:b{number}"));
        assert!(setup.block(block).is_ok());
    }
    assert!(setup.block(lamp()).is_err());
}
