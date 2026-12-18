use std::collections::BTreeMap;
use std::sync::Arc;

use bytes::BytesMut;
use sha2::{Digest, Sha256};
use xo_binary::Writer;
use xo_nbt::{NbtEncoding, NbtTag};
use xo_protocol::{GamePacket, ItemStack};
use xo_vanilla::{
    BLOCK_STATES_NBT, BlockStates, UNKNOWN_BLOCK, UNKNOWN_BLOCK_HASH, VanillaError,
    creative_content, default_block_states, item_entries, load, network_block_hash,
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
