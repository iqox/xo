use std::collections::BTreeMap;
use std::sync::Arc;

use bytes::BytesMut;
use sha2::{Digest, Sha256};
use xo_binary::Writer;
use xo_nbt::{NbtEncoding, NbtTag};
use xo_protocol::{DEFAULT_MAX_STACK_SIZE, EquipmentSlot, GamePacket, ItemEntry, ItemStack};
use xo_vanilla::{
    BLOCK_STATES_NBT, BlockStates, EQUIPMENT_SLOTS, MAX_STACK_SIZES, UNKNOWN_BLOCK,
    UNKNOWN_BLOCK_HASH, VANILLA_ITEMS_NBT, VanillaError, block_palette, creative_content,
    default_block_states, equipment_slots, item_entries, load, network_block_hash, stack_sizes,
};

fn digest(packet: GamePacket) -> String {
    let mut out = BytesMut::new();
    assert_eq!(packet.encode(&mut out), Ok(()));
    Sha256::digest(&out)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn nbt(root: NbtTag) -> Vec<u8> {
    let mut out = BytesMut::new();
    assert_eq!(
        xo_nbt::encode(
            &mut Writer::new(&mut out),
            NbtEncoding::NetworkLittleEndian,
            "",
            &root
        ),
        Ok(())
    );
    out.to_vec()
}

fn compound<const N: usize>(fields: [(&str, NbtTag); N]) -> NbtTag {
    NbtTag::Compound(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

fn states<const N: usize>(fields: [(&str, NbtTag); N]) -> BlockStates {
    fields
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

#[test]
fn loads_the_full_vanilla_catalog() {
    let catalog = load();
    assert!(catalog.is_ok());
    let Ok(catalog) = catalog else {
        return;
    };
    assert_eq!(catalog.items.len(), 2_109);
    assert_eq!(catalog.creative.groups.len(), 124);
    assert_eq!(catalog.creative.items.len(), 2_015);
    assert_eq!(catalog.creative.shield_runtime_id, 358);
    assert_eq!(catalog.voxel_shapes.shapes.len(), 287);
    assert_eq!(catalog.voxel_shapes.names.len(), 220);
    assert!(
        catalog
            .items
            .windows(2)
            .all(|pair| pair[0].name < pair[1].name)
    );
    assert!(
        catalog
            .creative
            .items
            .iter()
            .enumerate()
            .all(|(index, item)| item.network_id as usize == index + 1)
    );
}

#[test]
fn packets_match_the_digests_verified_with_gophertunnel() {
    let Ok(catalog) = load() else {
        unreachable!("embedded catalog loads");
    };
    assert_eq!(
        digest(GamePacket::ItemRegistry(Arc::clone(&catalog.items))),
        "1d050dbbf6306ec01f538525882637cbdfc007d34dd0af1ecf5cd34b3551f5b5"
    );
    assert_eq!(
        digest(GamePacket::CreativeContent(Arc::clone(&catalog.creative))),
        "39272c0911dc49195460482d2f8d35bfe9301c39c5292ca2223877118d215ada"
    );
    assert_eq!(
        digest(GamePacket::VoxelShapes(Arc::clone(&catalog.voxel_shapes))),
        "6b7a5a0c27b572655cc46e5a913496fb223d862f4ef1986b4d1b874e722db3e7"
    );
}

#[test]
fn hashes_block_states_like_dragonfly() {
    assert_eq!(
        network_block_hash("minecraft:stone", &BTreeMap::new()),
        Ok(0x8031_0e21)
    );
    assert_eq!(
        network_block_hash(
            "minecraft:oak_log",
            &states([("pillar_axis", NbtTag::String("y".to_owned()))])
        ),
        Ok(0x313a_7e23)
    );
    assert_eq!(
        network_block_hash(UNKNOWN_BLOCK, &BTreeMap::new()),
        Ok(UNKNOWN_BLOCK_HASH)
    );

    let Ok(defaults) = default_block_states(BLOCK_STATES_NBT) else {
        unreachable!("embedded block states load");
    };
    assert_eq!(defaults.len(), 1_507);
    let door = defaults.get("minecraft:wooden_door");
    assert_eq!(
        door.map(|door| network_block_hash("minecraft:wooden_door", door)),
        Some(Ok(0x26c8_edf0))
    );
}

#[test]
fn rejects_state_types_the_client_does_not_hash() {
    assert_eq!(
        network_block_hash("minecraft:stone", &states([("age", NbtTag::Long(1))])),
        Err(VanillaError::UnsupportedState {
            block: "minecraft:stone".to_owned(),
            state: "age".to_owned(),
        })
    );
}

#[test]
fn creative_stacks_resolve_ids_metadata_and_states() {
    let items = item_entries(&nbt(compound([
        (
            "minecraft:arrow",
            compound([
                ("runtime_id", NbtTag::Int(300)),
                ("component_based", NbtTag::Byte(0)),
                ("version", NbtTag::Int(0)),
            ]),
        ),
        (
            "minecraft:oak_log",
            compound([
                ("runtime_id", NbtTag::Int(17)),
                ("component_based", NbtTag::Byte(0)),
                ("version", NbtTag::Int(2)),
            ]),
        ),
    ])));
    let Ok(items) = items else {
        unreachable!("synthetic items decode");
    };
    let defaults = BTreeMap::from([(
        "minecraft:oak_log".to_owned(),
        states([("pillar_axis", NbtTag::String("y".to_owned()))]),
    )]);
    let source = nbt(compound([
        (
            "groups",
            NbtTag::List(vec![compound([
                ("category", NbtTag::Int(1)),
                ("name", NbtTag::String(String::new())),
                ("icon", compound([("name", NbtTag::String(String::new()))])),
            ])]),
        ),
        (
            "items",
            NbtTag::List(vec![
                compound([
                    ("name", NbtTag::String("minecraft:arrow".to_owned())),
                    ("meta", NbtTag::Short(-1)),
                    ("group_index", NbtTag::Int(0)),
                ]),
                compound([("name", NbtTag::String("minecraft:oak_log".to_owned()))]),
            ]),
        ),
    ]));
    let Ok(creative) = creative_content(&source, &items, &defaults) else {
        unreachable!("synthetic creative content decodes");
    };
    assert_eq!(creative.groups[0].icon, ItemStack::empty());
    assert_eq!(creative.items[0].item.network_id, 300);
    assert_eq!(creative.items[0].item.metadata, 0xffff);
    assert_eq!(creative.items[0].item.block_runtime_id, 0);
    assert_eq!(creative.items[1].network_id, 2);
    assert_eq!(creative.items[1].group_index, 0);
    assert_eq!(creative.items[1].item.block_runtime_id, 0x313a_7e23);
}

#[test]
fn rejects_creative_items_missing_from_the_registry() {
    let source = nbt(compound([
        ("groups", NbtTag::List(Vec::new())),
        (
            "items",
            NbtTag::List(vec![compound([(
                "name",
                NbtTag::String("minecraft:ghost".to_owned()),
            )])]),
        ),
    ]));
    assert_eq!(
        creative_content(&source, &[], &BTreeMap::new()),
        Err(VanillaError::UnknownItem("minecraft:ghost".to_owned()))
    );
}

#[test]
fn rejects_malformed_sources() {
    let mut source = nbt(compound([(
        "minecraft:arrow",
        compound([("runtime_id", NbtTag::Int(70_000))]),
    )]));
    assert_eq!(
        item_entries(&source),
        Err(VanillaError::OutOfRange("runtime_id"))
    );
    source = nbt(compound([]));
    source.push(0);
    assert_eq!(
        item_entries(&source),
        Err(VanillaError::OutOfRange("trailing bytes"))
    );
}

fn runtime_id(items: &[ItemEntry], name: &str) -> i32 {
    items
        .iter()
        .find(|item| item.name == name)
        .map_or(i32::MIN, |item| i32::from(item.runtime_id))
}

#[test]
fn resolves_maximum_stack_sizes_for_every_item() {
    let Ok(catalog) = load() else {
        unreachable!("the vanilla catalog must load");
    };
    for (name, expected) in [
        ("minecraft:stone", 64),
        ("minecraft:diamond_sword", 1),
        ("minecraft:ender_pearl", 16),
        ("minecraft:honey_bottle", 16),
        ("minecraft:music_disc_flurry", 1),
        ("minecraft:ice_ball", 16),
        ("minecraft:oak_sign", 16),
        ("minecraft:water_bucket", 1),
        ("minecraft:bucket", 16),
        ("minecraft:cake", 1),
    ] {
        let id = runtime_id(&catalog.items, name);
        assert_ne!(id, i32::MIN, "{name}");
        assert_eq!(catalog.stack_sizes.max(id), expected, "{name}");
    }
    assert_eq!(catalog.stack_sizes.max(i32::MAX), DEFAULT_MAX_STACK_SIZE);
    assert_eq!(MAX_STACK_SIZES.lines().count(), 291);
}

#[test]
fn rejects_malformed_stack_size_tables() {
    let Ok(items) = item_entries(VANILLA_ITEMS_NBT) else {
        unreachable!("the item registry must decode");
    };
    assert_eq!(
        stack_sizes(&items, "minecraft:not_an_item 1"),
        Err(VanillaError::UnknownItem(
            "minecraft:not_an_item".to_owned()
        ))
    );
    for table in [
        "minecraft:stone 0",
        "minecraft:stone 65",
        "minecraft:stone x",
    ] {
        assert_eq!(
            stack_sizes(&items, table),
            Err(VanillaError::OutOfRange("max_stack_size"))
        );
    }
    assert_eq!(
        stack_sizes(&items, "minecraft:stone"),
        Err(VanillaError::MissingField("max_stack_size"))
    );
    assert_eq!(
        stack_sizes(&items, "minecraft:stone 16\nminecraft:stone 16"),
        Err(VanillaError::DuplicateItem("minecraft:stone".to_owned()))
    );
}

#[test]
fn builds_a_block_palette_with_every_state() {
    let Ok(palette) = block_palette(BLOCK_STATES_NBT) else {
        unreachable!("the block palette must decode");
    };
    assert_eq!(palette.len(), 25_047);
    assert_eq!(palette.default_state("minecraft:stone"), Some(0x8031_0e21));
    let Some(log) = palette.default_state("minecraft:oak_log") else {
        unreachable!("oak logs exist");
    };
    let Some(state) = palette.state(log) else {
        unreachable!("the default state is registered");
    };
    assert_eq!(state.name, "minecraft:oak_log");
    assert_eq!(palette.hash(&state.name, &state.states), Some(log));
    let mut sideways = state.states.clone();
    sideways.insert("pillar_axis".to_owned(), NbtTag::String("x".to_owned()));
    let Some(sideways_hash) = palette.hash(&state.name, &sideways) else {
        unreachable!("sideways logs exist");
    };
    assert_eq!(
        network_block_hash(&state.name, &sideways),
        Ok(sideways_hash)
    );
    assert_eq!(
        palette.hash("minecraft:not_a_block", &BTreeMap::new()),
        None
    );
}

#[test]
fn resolves_equipment_slots() {
    let Ok(catalog) = load() else {
        unreachable!("the vanilla catalog must load");
    };
    for (name, expected) in [
        ("minecraft:turtle_helmet", Some(EquipmentSlot::Head)),
        ("minecraft:carved_pumpkin", Some(EquipmentSlot::Head)),
        ("minecraft:elytra", Some(EquipmentSlot::Chest)),
        ("minecraft:copper_leggings", Some(EquipmentSlot::Legs)),
        ("minecraft:netherite_boots", Some(EquipmentSlot::Feet)),
        ("minecraft:shield", Some(EquipmentSlot::Offhand)),
        ("minecraft:totem_of_undying", Some(EquipmentSlot::Offhand)),
        ("minecraft:pumpkin", None),
        ("minecraft:diamond_sword", None),
    ] {
        let id = runtime_id(&catalog.items, name);
        assert_ne!(id, i32::MIN, "{name}");
        assert_eq!(catalog.equipment.slot(id), expected, "{name}");
    }
    assert_eq!(EQUIPMENT_SLOTS.lines().count(), 46);
}

#[test]
fn rejects_malformed_equipment_tables() {
    let Ok(items) = item_entries(VANILLA_ITEMS_NBT) else {
        unreachable!("the item registry must decode");
    };
    for (table, error) in [
        (
            "minecraft:not_an_item head",
            VanillaError::UnknownItem("minecraft:not_an_item".to_owned()),
        ),
        (
            "minecraft:stone tail",
            VanillaError::OutOfRange("equipment_slot"),
        ),
        (
            "minecraft:stone",
            VanillaError::MissingField("equipment_slot"),
        ),
        (
            "minecraft:stone head\nminecraft:stone feet",
            VanillaError::DuplicateItem("minecraft:stone".to_owned()),
        ),
    ] {
        assert_eq!(equipment_slots(&items, table), Err(error));
    }
}
