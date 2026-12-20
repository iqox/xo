use std::collections::BTreeMap;
use std::sync::LazyLock;

use bytes::BytesMut;
use xo_binary::Writer;
use xo_nbt::{NbtEncoding, NbtTag};
use xo_protocol::BlockPalette;
use xo_world::{BLOCK_STATE_VERSION, BlockUpgrades, UpgradeError};

type States = BTreeMap<String, NbtTag>;

static PALETTE: LazyLock<BlockPalette> =
    LazyLock::new(|| xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).unwrap_or_default());

static UPGRADES: LazyLock<BlockUpgrades> = LazyLock::new(|| {
    let upgrades = BlockUpgrades::decode(xo_vanilla::BLOCK_UPGRADES_NBT);
    assert!(upgrades.is_ok());
    upgrades.unwrap_or_default()
});

fn version(major: i32, minor: i32, patch: i32, revision: i32) -> i32 {
    major << 24 | minor << 16 | patch << 8 | revision
}

fn text(value: &str) -> NbtTag {
    NbtTag::String(value.to_owned())
}

fn compound(fields: &[(&str, NbtTag)]) -> NbtTag {
    NbtTag::Compound(states(fields))
}

fn states(fields: &[(&str, NbtTag)]) -> States {
    fields
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn encode(root: &NbtTag) -> Vec<u8> {
    let mut bytes = BytesMut::new();
    let mut writer = Writer::new(&mut bytes);
    assert_eq!(
        xo_nbt::encode(&mut writer, NbtEncoding::NetworkLittleEndian, "", root),
        Ok(())
    );
    bytes.to_vec()
}

#[test]
fn only_full_stems_change_among_the_current_blocks() {
    let mut changed = Vec::new();
    for hash in PALETTE.hashes() {
        let Some(state) = PALETTE.state(hash) else {
            unreachable!("every hash has a state");
        };
        let upgraded = UPGRADES.apply(&state.name, &state.states, BLOCK_STATE_VERSION);
        if upgraded != (state.name.clone(), state.states.clone()) {
            assert_eq!(upgraded.0, "minecraft:mushroom_stem");
            let bits = state.states.get("huge_mushroom_bits");
            changed.push((state.name.as_str(), bits.and_then(NbtTag::as_i32)));
        }
    }
    changed.sort_unstable();
    let name = "minecraft:red_mushroom_block";
    assert_eq!(changed, [(name, Some(10)), (name, Some(15))]);
}

#[test]
fn old_blocks_become_current_ones() {
    let first = version(1, 18, 10, 1);
    let int = NbtTag::Int;
    let byte = NbtTag::Byte;
    for (name, old, stored, expected) in [
        (
            "stone",
            vec![("stone_type", text("granite"))],
            first,
            "granite",
        ),
        ("grass", vec![], first, "grass_block"),
        (
            "wool",
            vec![("color", text("silver"))],
            first,
            "light_gray_wool",
        ),
        (
            "log",
            vec![("old_log_type", text("birch")), ("pillar_axis", text("x"))],
            first,
            "birch_log",
        ),
        (
            "leaves",
            vec![
                ("old_leaf_type", text("spruce")),
                ("persistent_bit", byte(0)),
                ("update_bit", byte(1)),
            ],
            first,
            "spruce_leaves",
        ),
        (
            "pumpkin",
            vec![("direction", int(1))],
            version(1, 19, 80, 11),
            "pumpkin",
        ),
        (
            "chain",
            vec![("pillar_axis", text("y"))],
            BLOCK_STATE_VERSION,
            "iron_chain",
        ),
    ] {
        let (found, upgraded) = UPGRADES.apply(&format!("minecraft:{name}"), &states(&old), stored);
        assert_eq!(found, format!("minecraft:{expected}"));
        assert!(
            PALETTE.hash(&found, &upgraded).is_some(),
            "{found} {upgraded:?}"
        );
    }
    let (_, pumpkin) = UPGRADES.apply(
        "minecraft:pumpkin",
        &states(&[("direction", int(1))]),
        first,
    );
    assert_eq!(
        pumpkin,
        states(&[("minecraft:cardinal_direction", text("west"))])
    );
}

#[test]
fn properties_the_block_gained_later_take_their_default() {
    let resolve = |name: &str, old: &[(&str, NbtTag)]| {
        UPGRADES.resolve(&PALETTE, name, &states(old), BLOCK_STATE_VERSION)
    };
    let stairs = [
        ("weirdo_direction", NbtTag::Int(2)),
        ("upside_down_bit", NbtTag::Byte(1)),
    ];
    let Ok(found) = resolve("minecraft:oak_stairs", &stairs) else {
        unreachable!("old stairs are known");
    };
    assert!(found.is_completed);
    let mut expected = states(&stairs);
    expected.insert("minecraft:corner".to_owned(), text("none"));
    let state = PALETTE.state(found.block);
    assert_eq!(state.map(|state| &state.states), Some(&expected));
    let Ok(again) = resolve(
        "minecraft:oak_stairs",
        &[
            ("weirdo_direction", NbtTag::Int(2)),
            ("upside_down_bit", NbtTag::Byte(1)),
            ("minecraft:corner", text("none")),
        ],
    ) else {
        unreachable!("current stairs are known");
    };
    assert_eq!((again.block, again.is_completed), (found.block, false));
    for unknown in [
        resolve("minecraft:oak_stairs", &[("other", NbtTag::Int(2))]),
        resolve(
            "minecraft:oak_stairs",
            &[("weirdo_direction", NbtTag::Int(9))],
        ),
        resolve("example:chair", &[]),
    ] {
        assert!(unknown.is_err());
    }
}

#[test]
fn steps_apply_only_to_older_blocks_unless_they_share_a_version() {
    let step = |version, old: &str, new: &str| {
        let rules = compound(&[(old, compound(&[("renamed", text(new))]))]);
        encode(&compound(&[
            ("version", NbtTag::Int(version)),
            ("blocks", rules),
        ]))
    };
    let source = [step(1, "a", "b"), step(2, "b", "c"), step(2, "c", "d")].concat();
    let Ok(upgrades) = BlockUpgrades::decode(&source) else {
        unreachable!("the steps are valid");
    };
    let name = |name, version| upgrades.apply(name, &States::new(), version).0;
    assert_eq!(name("a", 0), "d");
    assert_eq!(name("a", 1), "a");
    assert_eq!(name("b", 1), "d");
    assert_eq!(name("c", 2), "d");
    assert_eq!(name("c", 3), "c");

    let unordered = [step(2, "a", "b"), step(1, "b", "c")].concat();
    assert_eq!(
        BlockUpgrades::decode(&unordered).err(),
        Some(UpgradeError::InvalidField("version"))
    );
    for end in 1..source.len() / 3 {
        assert!(BlockUpgrades::decode(&source[..end]).is_err());
    }
}
