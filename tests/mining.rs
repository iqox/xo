use std::sync::OnceLock;

use xo_protocol::{DropCondition, DropCount, SpawnCatalog, Tool, ToolKind};
use xo_vanilla::{BLOCK_DROPS, BLOCK_MINING, TOOLS, VanillaError, load, mining_table};

fn catalog() -> &'static SpawnCatalog {
    static CATALOG: OnceLock<SpawnCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| load().unwrap_or_default())
}

fn network_id(name: &str) -> i32 {
    let name = format!("minecraft:{name}");
    let found = catalog().items.iter().find(|item| item.name == name);
    found.map_or(i32::MIN, |item| i32::from(item.runtime_id))
}

fn tool(name: &str) -> Option<&'static Tool> {
    catalog().mining.tool(network_id(name))
}

fn speed(block: &str, held: &str) -> (f32, bool) {
    let Some(mining) = catalog().mining.block(&format!("minecraft:{block}")) else {
        unreachable!("{block} can be mined");
    };
    let tool = tool(held);
    (mining.speed_of(tool), mining.is_harvested_by(tool))
}

#[test]
fn every_breakable_block_has_its_hardness_and_its_drops() {
    let SpawnCatalog { mining, blocks, .. } = catalog();
    assert_eq!(BLOCK_MINING.lines().count(), 1_471);
    let unbreakable: Vec<&str> = blocks
        .hashes()
        .filter_map(|hash| blocks.state(hash))
        .map(|state| state.name.as_str())
        .filter(|name| mining.block(name).is_none())
        .collect();
    for name in [
        "minecraft:bedrock",
        "minecraft:barrier",
        "minecraft:water",
        "minecraft:unknown",
    ] {
        assert!(unbreakable.contains(&name), "{name}");
    }
    for hash in blocks.hashes() {
        let Some(state) = blocks.state(hash) else {
            continue;
        };
        if mining.block(&state.name).is_some() {
            assert!(!mining.drops(&state.name).is_empty(), "{}", state.name);
        }
    }
}

#[test]
fn a_tool_is_fast_only_on_its_blocks_and_with_enough_tier() {
    for (block, held, expected) in [
        ("stone", "air", (1.0, false)),
        ("stone", "wooden_pickaxe", (2.0, true)),
        ("stone", "golden_pickaxe", (12.0, true)),
        ("stone", "copper_pickaxe", (5.0, true)),
        ("stone", "diamond_shovel", (1.0, false)),
        ("iron_ore", "wooden_pickaxe", (1.0, false)),
        ("iron_ore", "golden_pickaxe", (1.0, false)),
        ("iron_ore", "stone_pickaxe", (4.0, true)),
        ("diamond_ore", "copper_pickaxe", (1.0, false)),
        ("diamond_ore", "iron_pickaxe", (6.0, true)),
        ("obsidian", "iron_pickaxe", (1.0, false)),
        ("obsidian", "diamond_pickaxe", (8.0, true)),
        ("dirt", "air", (1.0, true)),
        ("dirt", "iron_shovel", (6.0, true)),
        ("oak_log", "netherite_axe", (9.0, true)),
        ("oak_leaves", "shears", (15.0, true)),
        ("oak_leaves", "iron_hoe", (6.0, true)),
        ("white_wool", "shears", (5.0, true)),
        ("web", "wooden_sword", (15.0, true)),
        ("web", "air", (1.0, false)),
        ("snow_layer", "air", (1.0, false)),
        ("copper_bars", "wooden_pickaxe", (2.0, true)),
    ] {
        assert_eq!(speed(block, held), expected, "{block} with {held}");
    }
}

#[test]
fn tools_have_their_durability_and_damage() {
    for (name, kind, durability, damage) in [
        ("wooden_pickaxe", ToolKind::Pickaxe, 59, 3),
        ("golden_axe", ToolKind::Axe, 32, 4),
        ("copper_shovel", ToolKind::Shovel, 190, 3),
        ("netherite_hoe", ToolKind::Hoe, 2_031, 7),
        ("diamond_sword", ToolKind::Sword, 1_561, 8),
        ("shears", ToolKind::Shears, 238, 1),
        ("trident", ToolKind::Weapon, 250, 9),
    ] {
        let found = tool(name).map(|tool| (tool.kind, tool.durability, tool.damage));
        assert_eq!(found, Some((kind, durability, damage)), "{name}");
    }
    assert_eq!(tool("stick"), None);
}

#[test]
fn blocks_drop_themselves_unless_listed() {
    let mining = &catalog().mining;
    let [case] = mining.drops("minecraft:oak_planks") else {
        unreachable!("planks have one case");
    };
    let [drop] = case.drops.as_slice() else {
        unreachable!("planks drop one item");
    };
    assert_eq!(drop.item.network_id, network_id("oak_planks"));
    assert_eq!(drop.count, DropCount::Between { min: 1, max: 1 });
    let default = catalog().blocks.default_state("minecraft:oak_planks");
    assert_eq!(Some(drop.item.block_runtime_id.cast_unsigned()), default);

    let [silk, rest] = mining.drops("minecraft:stone") else {
        unreachable!("stone has two cases");
    };
    assert_eq!(silk.conditions, [DropCondition::SilkTouch]);
    assert_eq!(rest.drops[0].item.network_id, network_id("cobblestone"));
    assert_eq!(mining.drops("minecraft:mob_spawner")[0].drops, []);
}

#[test]
fn a_path_keeps_its_shape_only_with_silk_touch() {
    let [silk, rest] = catalog().mining.drops("minecraft:grass_path") else {
        unreachable!("a path has two cases");
    };
    assert_eq!(silk.conditions, [DropCondition::SilkTouch]);
    let dropped = [silk, rest].map(|case| case.drops[0].item.network_id);
    assert_eq!(dropped, ["grass_path", "dirt"].map(network_id));
}

#[test]
fn dropped_seeds_can_be_planted() {
    let mining = &catalog().mining;
    let wheat = mining.drops("minecraft:wheat");
    let seeds = wheat.last().and_then(|case| case.drops.first());
    let crop = catalog().blocks.default_state("minecraft:wheat");
    assert_eq!(
        seeds.map(|drop| drop.item.block_runtime_id.cast_unsigned()),
        crop
    );
}

#[test]
fn damaged_tables_are_refused() {
    let SpawnCatalog {
        items,
        creative,
        blocks,
        ..
    } = catalog();
    let twice = "minecraft:stone 1.5 required pickaxe 1\n".repeat(2);
    let pickaxes = "minecraft:iron_pickaxe pickaxe 3 6 250 5\n".repeat(2);
    let read = |tables| mining_table(items, creative, blocks, tables).err();
    let stone = "minecraft:stone 1.5 required pickaxe 1";
    let range = VanillaError::OutOfRange;
    let missing = VanillaError::MissingField;
    for (table, error) in [
        ("minecraft:stone 1.5 required", missing("block_mining")),
        ("minecraft:stone -1 any - 0", range("block_mining")),
        ("minecraft:stone NaN any - 0", range("block_mining")),
        ("minecraft:stone 1 maybe - 0", range("block_mining")),
        ("minecraft:stone 1 any spoon 0", range("tools")),
        (
            "minecraft:nothing 1 any - 0",
            VanillaError::UnknownBlock("minecraft:nothing".to_owned()),
        ),
    ] {
        assert_eq!(read([table, "", ""]), Some(error), "{table}");
    }
    assert_eq!(
        read([&twice, "", ""]),
        Some(VanillaError::DuplicateBlock("minecraft:stone".to_owned()))
    );
    for (table, error) in [
        ("minecraft:stone", missing("block_drops")),
        ("minecraft:stone - cobblestone", missing("block_drops")),
        ("minecraft:stone - cobblestone:3-2", range("block_drops")),
        ("minecraft:stone - cobblestone:100", range("block_drops")),
        ("minecraft:stone %101 cobblestone:1", range("block_drops")),
        ("minecraft:stone lucky cobblestone:1", range("block_drops")),
        ("minecraft:wheat growth=8 wheat:1", range("block_drops")),
        (
            "minecraft:stone - nothing:1",
            VanillaError::UnknownItem("minecraft:nothing".to_owned()),
        ),
    ] {
        assert_eq!(read([stone, table, ""]), Some(error), "{table}");
    }
    assert_eq!(
        read([stone, "", &pickaxes]),
        Some(VanillaError::DuplicateItem(
            "minecraft:iron_pickaxe".to_owned()
        ))
    );
    assert_eq!(read([BLOCK_MINING, BLOCK_DROPS, TOOLS]), None);
}
