use std::collections::BTreeMap;

use bytes::BytesMut;
use xo_nbt::NbtTag;
use xo_protocol::{
    ABILITY_ALL, ABILITY_ATTACK_MOBS, ABILITY_ATTACK_PLAYERS, ABILITY_BUILD,
    ABILITY_DOORS_AND_SWITCHES, ABILITY_INSTANT_BUILD, ABILITY_INVULNERABLE, ABILITY_LAYER_BASE,
    ABILITY_MAY_FLY, ABILITY_MINE, ABILITY_OPEN_CONTAINERS, ACTOR_EVENT_FIREWORK,
    ACTOR_EVENT_STACK_SIZE, ACTOR_FLAG_BREATHING, ACTOR_FLAG_CLIMB, ACTOR_FLAG_HAS_COLLISION,
    ACTOR_FLAG_HAS_GRAVITY, ATTRIBUTE_MOVEMENT, AbilityLayer, ActorEvent, ActorMetadata, AddActor,
    AddItemActor, Attribute, BASE_FLY_SPEED, BASE_VERTICAL_FLY_SPEED, BASE_WALK_SPEED,
    COMMAND_PERMISSION_ANY, GamePacket, INPUT_START_FLYING, INPUT_STOP_FLYING, ItemInstance,
    ItemStack, METADATA_AIR_SUPPLY, METADATA_BED_POSITION, METADATA_FIREWORK, METADATA_FLAGS,
    METADATA_FLAGS_TWO, METADATA_HEIGHT, METADATA_MAX_AIR_SUPPLY, METADATA_PLAYER_FLAGS,
    METADATA_WIDTH, MetadataValue, PERMISSION_MEMBER, ProtocolError, SetActorData, SetActorMotion,
    TakeItemActor, UpdateAbilities, UpdateAttributes,
};

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .filter_map(|i| text.get(i..i + 2))
        .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect()
}

fn encoded(packet: &GamePacket) -> Vec<u8> {
    let mut out = BytesMut::new();
    assert_eq!(packet.encode(&mut out), Ok(()));
    out.to_vec()
}

#[test]
fn encodes_player_actor_data_like_gophertunnel() {
    let mut metadata = ActorMetadata::default();
    metadata
        .0
        .insert(METADATA_FLAGS_TWO, MetadataValue::Long(0));
    for flag in [
        ACTOR_FLAG_HAS_GRAVITY,
        ACTOR_FLAG_CLIMB,
        ACTOR_FLAG_BREATHING,
    ] {
        metadata.set_flag(flag);
    }
    metadata.0.extend([
        (METADATA_AIR_SUPPLY, MetadataValue::Short(300)),
        (METADATA_PLAYER_FLAGS, MetadataValue::Byte(0)),
        (METADATA_MAX_AIR_SUPPLY, MetadataValue::Short(300)),
        (METADATA_WIDTH, MetadataValue::Float(0.6)),
        (METADATA_HEIGHT, MetadataValue::Float(1.8)),
    ]);
    assert_eq!(
        metadata.0.get(&METADATA_FLAGS),
        Some(&MetadataValue::Long((1 << 49) | (1 << 19) | (1 << 35)))
    );
    let packet = GamePacket::SetActorData(SetActorData {
        runtime_id: 1,
        metadata,
        tick: 0,
    });
    assert_eq!(
        encoded(&packet),
        hex(concat!(
            "27",
            "01070007078080c080808280020701012c011a0000002a01012c013503039a99193f",
            "3603036666e63f5c070700000000"
        ))
    );
}

#[test]
fn sets_flags_beyond_the_first_word_in_the_second_key() {
    let mut metadata = ActorMetadata::default();
    metadata.set_flag(64 + 3);
    metadata.set_flag(63);
    assert_eq!(
        metadata.0.get(&METADATA_FLAGS_TWO),
        Some(&MetadataValue::Long(1 << 3))
    );
    assert_eq!(
        metadata.0.get(&METADATA_FLAGS),
        Some(&MetadataValue::Long(i64::MIN))
    );
}

#[test]
fn encodes_creative_abilities_like_gophertunnel() {
    let packet = GamePacket::UpdateAbilities(UpdateAbilities {
        unique_id: 1,
        player_permissions: PERMISSION_MEMBER,
        command_permissions: COMMAND_PERMISSION_ANY,
        layers: vec![AbilityLayer {
            kind: ABILITY_LAYER_BASE,
            abilities: ABILITY_ALL,
            values: ABILITY_BUILD
                | ABILITY_MINE
                | ABILITY_DOORS_AND_SWITCHES
                | ABILITY_OPEN_CONTAINERS
                | ABILITY_ATTACK_PLAYERS
                | ABILITY_ATTACK_MOBS
                | ABILITY_MAY_FLY
                | ABILITY_INSTANT_BUILD
                | ABILITY_INVULNERABLE,
            fly_speed: BASE_FLY_SPEED,
            vertical_fly_speed: BASE_VERTICAL_FLY_SPEED,
            walk_speed: BASE_WALK_SPEED,
        }],
    });
    assert_eq!(
        encoded(&packet),
        hex("bb0101000000000000000100010100ffff0f003f0d0000cdcc4c3d0000803fcdcccc3d")
    );
}

#[test]
fn encodes_movement_speed_like_gophertunnel() {
    let packet = GamePacket::UpdateAttributes(UpdateAttributes {
        runtime_id: 1,
        attributes: vec![Attribute {
            name: ATTRIBUTE_MOVEMENT.to_owned(),
            min: 0.0,
            max: f32::MAX,
            value: 0.1,
            default_min: 0.0,
            default_max: f32::MAX,
            default: 0.1,
        }],
        tick: 0,
    });
    assert_eq!(
        encoded(&packet),
        hex(concat!(
            "1d010100000000ffff7f7fcdcccc3d00000000ffff7f7fcdcccc3d",
            "126d696e6563726166743a6d6f76656d656e740000"
        ))
    );
}

fn auth_input_with_flags(flags: &str) -> Vec<u8> {
    hex(&format!(
        "{}{}{}",
        "9001000000000000000000004040713d8542000080c0000000000000000000000000",
        flags,
        concat!(
            "000000000000000000000007000000000000000000000000000000000000000000000000",
            "000000000000000000000000000000000000000000"
        )
    ))
}

#[test]
fn decodes_flight_input_flags() {
    let Ok(GamePacket::PlayerAuthInput(input)) =
        GamePacket::decode(&auth_input_with_flags("025456"))
    else {
        unreachable!("the input must decode");
    };
    assert!(input.has_flag(INPUT_START_FLYING));
    assert!(input.has_flag(INPUT_STOP_FLYING));
    assert!(!input.has_flag(0));
    assert!(!input.has_flag(500));
    assert_eq!(
        GamePacket::decode(&auth_input_with_flags("025454")),
        Err(ProtocolError::InvalidInputFlag(42))
    );
    assert_eq!(
        GamePacket::decode(&auth_input_with_flags("018002")),
        Err(ProtocolError::InvalidInputFlag(128))
    );
    assert_eq!(
        GamePacket::decode(&auth_input_with_flags("0101")),
        Err(ProtocolError::InvalidInputFlag(-1))
    );
}

#[test]
fn encodes_dropped_items_like_gophertunnel() {
    let runtime_id = (1 << 32) + 5;
    let velocity = [0.25, 0.5, -0.125];
    let mut metadata = ActorMetadata::default();
    metadata.set_flag(ACTOR_FLAG_HAS_COLLISION);
    metadata.set_flag(ACTOR_FLAG_HAS_GRAVITY);
    metadata
        .0
        .extend([METADATA_WIDTH, METADATA_HEIGHT].map(|side| (side, MetadataValue::Float(0.25))));
    let added = GamePacket::AddItemActor(Box::new(AddItemActor {
        runtime_id,
        item: ItemInstance {
            stack: ItemStack {
                network_id: 1,
                count: 3,
                metadata: 0,
                block_runtime_id: -2_144_268_767,
                nbt: None,
            },
            stack_id: 0,
        },
        shield_runtime_id: 0,
        position: [0.5, 65.25, -1.5],
        velocity,
        metadata,
    }));
    assert_eq!(
        encoded(&added),
        hex(concat!(
            "0f8a808080208580808010010003000000a19cc481080a000000000000000000000000003f00",
            "8082420000c0bf0000803e0000003f000000be0300070780808080808080033503030000803e",
            "3603030000803e00"
        ))
    );
    let taken = GamePacket::TakeItemActor(TakeItemActor {
        item_runtime_id: runtime_id,
        taker_runtime_id: 2,
    });
    assert_eq!(encoded(&taken), hex("11858080801002"));
    let resized = GamePacket::ActorEvent(ActorEvent {
        runtime_id,
        event: ACTOR_EVENT_STACK_SIZE,
        data: 64,
    });
    assert_eq!(encoded(&resized), hex("1b858080801045800100"));
    let moved = GamePacket::SetActorMotion(SetActorMotion {
        runtime_id,
        velocity,
    });
    assert_eq!(
        encoded(&moved),
        hex("2885808080100000803e0000003f000000be00")
    );
}

#[test]
fn encodes_actors_like_gophertunnel() {
    let added = GamePacket::AddActor(Box::new(AddActor {
        runtime_id: 5,
        kind: "a:b".to_owned(),
        position: [0.5, 65.25, -1.5],
        velocity: [0.25, 0.5, -0.125],
        rotation: [1.0, 2.0, 3.0],
        metadata: ActorMetadata::default(),
    }));
    assert_eq!(
        encoded(&added),
        hex(concat!(
            "0d0a0503613a62",
            "0000003f008082420000c0bf",
            "0000803e0000003f000000be",
            "0000803f000000400000404000000040",
            "000000000000"
        ))
    );
}

#[test]
fn encodes_firework_metadata_and_event_like_gophertunnel() {
    let mut metadata = ActorMetadata::default();
    metadata.0.insert(
        METADATA_FIREWORK,
        MetadataValue::Compound(NbtTag::Compound(BTreeMap::new())),
    );
    let data = GamePacket::SetActorData(SetActorData {
        runtime_id: 1,
        metadata,
        tick: 0,
    });
    assert_eq!(encoded(&data), hex("2701011005050a0000000000"));
    let burst = GamePacket::ActorEvent(ActorEvent {
        runtime_id: 5,
        event: ACTOR_EVENT_FIREWORK,
        data: 0,
    });
    assert_eq!(encoded(&burst), hex("1b05190000"));

    let mut invalid = ActorMetadata::default();
    invalid
        .0
        .insert(METADATA_FIREWORK, MetadataValue::Compound(NbtTag::Byte(1)));
    let bad = GamePacket::SetActorData(SetActorData {
        runtime_id: 1,
        metadata: invalid,
        tick: 0,
    });
    let mut out = BytesMut::new();
    assert!(bad.encode(&mut out).is_err());
    assert!(out.is_empty());
}

#[test]
fn encodes_the_place_of_a_bed_like_gophertunnel() {
    let mut metadata = ActorMetadata::default();
    metadata.0.insert(
        METADATA_BED_POSITION,
        MetadataValue::BlockPosition([2, 64, -3]),
    );
    let data = GamePacket::SetActorData(SetActorData {
        runtime_id: 1,
        metadata,
        tick: 0,
    });
    assert_eq!(encoded(&data), hex("2701011c060604800105000000"));
}
