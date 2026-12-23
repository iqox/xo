use std::sync::Arc;

use bytes::BytesMut;
use xo_protocol::{
    ABILITY_ALL, ABILITY_LAYER_BASE, ANIMATE_SWING_ARM, AbilityLayer, ActorMetadata, AddPlayer,
    Animate, BLOCK_EVENT_LID, BlockEvent, GameMode, GamePacket, HeldItemUpdate, InventorySlot,
    ItemInstance, ItemStack, METADATA_FLAGS_TWO, METADATA_NAME, METADATA_PLAYER_FLAGS,
    MOVE_FLAG_ON_GROUND, MetadataValue, MobArmourEquipment, MoveActorAbsolute, OpenSign,
    PersonaPiece, PieceTint, PlayerList, PlayerListEntry, RemoveActor, SOUND_PLACE, Skin,
    SkinAnimation, SkinImage, UpdateAbilities, WORLD_EVENT_DESTROY_BLOCK, WorldEvent, WorldSound,
    rotation_byte,
};

const PLAYER: [u8; 16] = [
    0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef,
];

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

fn skin() -> Skin {
    Skin {
        skin_id: "skin-id".to_owned(),
        resource_patch: b"{}".to_vec(),
        image: SkinImage {
            width: 2,
            height: 1,
            data: vec![1, 2, 3, 4, 5, 6, 7, 8],
        },
        animations: vec![SkinAnimation {
            image: SkinImage {
                width: 1,
                height: 1,
                data: vec![9, 10, 11, 12],
            },
            animation_type: 1,
            frame_count: 2.0,
            expression_type: 1,
        }],
        cape: SkinImage {
            width: 1,
            height: 1,
            data: vec![13, 14, 15, 16],
        },
        geometry: b"geo".to_vec(),
        geometry_engine_version: b"1.26.70".to_vec(),
        animation_data: b"anim".to_vec(),
        cape_id: "cape-id".to_owned(),
        full_id: "skin-id".to_owned(),
        slim_arms: true,
        colour: [0x10, 0x20, 0x30, 0xff],
        persona_pieces: vec![PersonaPiece {
            piece_id: "piece".to_owned(),
            piece_type: 14,
            pack_id: [
                0x11, 0x11, 0x11, 0x11, 0x22, 0x22, 0x33, 0x33, 0x44, 0x44, 0x55, 0x55, 0x55, 0x55,
                0x55, 0x55,
            ],
            default: true,
            product_id: "product".to_owned(),
        }],
        piece_tints: vec![PieceTint {
            piece_type: "persona_hand".to_owned(),
            colours: [
                [1, 2, 3, 4],
                [5, 6, 7, 8],
                [9, 10, 11, 12],
                [13, 14, 15, 16],
            ],
        }],
        premium: true,
        persona: false,
        cape_on_classic: true,
    }
}

#[test]
fn encodes_player_list_entries_like_gophertunnel() {
    let add = GamePacket::PlayerList(PlayerList::Add(vec![PlayerListEntry {
        uuid: PLAYER,
        unique_id: 2,
        name: "pqtic".to_owned(),
        xuid: "2535".to_owned(),
        play_fab_id: "pf".to_owned(),
        skin: Arc::new(skin()),
    }]));
    assert_eq!(
        encoded(&add),
        hex(concat!(
            "3f010100efcdab8967452301efcdab896745230104057071746963043235333502706600ffffffff",
            "07736b696e2d6964027b7d020000000100000008010203040506070801010000000100000004",
            "090a0b0c0100000040010100000001000000040d0e0f100367656f07312e32362e373004616e",
            "696d07636170652d696407736b696e2d696400302010ff010570696563650e00000033332222",
            "111111115555555555554444010770726f64756374010568616e647303020104070605080b0a",
            "090c0f0e0d100100010101045472756500000000ffffffff"
        ))
    );
    let remove = GamePacket::PlayerList(PlayerList::Remove(vec![PLAYER]));
    assert_eq!(
        encoded(&remove),
        hex("3f010001efcdab8967452301efcdab8967452301")
    );
}

#[test]
fn encodes_add_player_like_gophertunnel() {
    let mut metadata = ActorMetadata::default();
    metadata.set_flag(49);
    metadata.0.extend([
        (METADATA_NAME, MetadataValue::String("pqtic".to_owned())),
        (METADATA_PLAYER_FLAGS, MetadataValue::Byte(0)),
        (METADATA_FLAGS_TWO, MetadataValue::Long(0)),
    ]);
    let packet = GamePacket::AddPlayer(Box::new(AddPlayer {
        uuid: PLAYER,
        name: "pqtic".to_owned(),
        runtime_id: 2,
        position: [0.5, 64.0, -3.0],
        pitch: 10.0,
        yaw: 90.0,
        head_yaw: 90.0,
        held: ItemInstance::empty(),
        shield_runtime_id: 0,
        game_mode: GameMode::Creative,
        metadata,
        abilities: UpdateAbilities {
            unique_id: 2,
            player_permissions: 1,
            command_permissions: 0,
            layers: vec![AbilityLayer {
                kind: ABILITY_LAYER_BASE,
                abilities: ABILITY_ALL,
                values: 63,
                fly_speed: 0.05,
                vertical_fly_speed: 1.0,
                walk_speed: 0.1,
            }],
        },
    }));
    assert_eq!(
        encoded(&packet),
        hex(concat!(
            "0cefcdab8967452301efcdab896745230105707174696302000000003f00008042000040c0",
            "000000000000000000000000000020410000b4420000b4420000000000000000020400070780",
            "808080808080020404040570717469631a0000005c0707000000020000000000000001000101",
            "00ffff0f003f000000cdcc4c3d0000803fcdcccc3d000000ffffffff"
        ))
    );
}

#[test]
fn encodes_actor_movement_and_removal_like_gophertunnel() {
    let movement = GamePacket::MoveActorAbsolute(MoveActorAbsolute {
        runtime_id: 2,
        flags: MOVE_FLAG_ON_GROUND,
        position: [0.5, 65.62, -3.0],
        rotation: [10.0, 90.0, 180.0],
    });
    assert_eq!(
        encoded(&movement),
        hex("1202010000003f713d8342000040c0074080")
    );
    let remove = GamePacket::RemoveActor(RemoveActor { unique_id: 2 });
    assert_eq!(encoded(&remove), hex("0e04"));
}

#[test]
fn wraps_rotation_into_one_byte() {
    assert_eq!(rotation_byte(-90.0), rotation_byte(270.0));
    assert_eq!(rotation_byte(360.0), 0);
    assert_eq!(rotation_byte(f32::NAN), 0);
    assert_eq!(rotation_byte(359.9), 255);
}

#[test]
fn encodes_arm_swing_and_held_item_like_gophertunnel() {
    let swing = GamePacket::Animate(Animate {
        action: ANIMATE_SWING_ARM,
        runtime_id: 2,
        data: 0,
    });
    assert_eq!(encoded(&swing), hex("2c0102000000000000"));
    let held = GamePacket::HeldItemUpdate(Box::new(HeldItemUpdate {
        runtime_id: 2,
        item: ItemInstance {
            stack: ItemStack {
                network_id: 1,
                count: 64,
                metadata: 0,
                block_runtime_id: -2_144_268_767,
                nbt: None,
            },
            stack_id: 0,
        },
        shield_runtime_id: 0,
        hotbar_slot: 3,
        window: 0,
    }));
    assert_eq!(
        encoded(&held),
        hex("1f02010040000000a19cc481080a00000000000000000000030300")
    );
}

fn single(network_id: i32) -> ItemInstance {
    ItemInstance {
        stack: ItemStack {
            network_id,
            count: 1,
            metadata: 0,
            block_runtime_id: 0,
            nbt: None,
        },
        stack_id: 0,
    }
}

#[test]
fn encodes_armour_and_offhand_like_gophertunnel() {
    let armour = GamePacket::MobArmourEquipment(Box::new(MobArmourEquipment {
        runtime_id: 2,
        armour: [single(346), single(574), ItemInstance::empty(), single(349)],
        shield_runtime_id: 358,
    }));
    assert_eq!(
        encoded(&armour),
        hex(concat!(
            "20",
            "025a0101000000000a000000000000000000003e0201000000000a000000000000000000",
            "0000000000000000005d0101000000000a000000000000000000000000000000000000"
        ))
    );
    let offhand = GamePacket::HeldItemUpdate(Box::new(HeldItemUpdate {
        runtime_id: 2,
        item: single(601),
        shield_runtime_id: 358,
        hotbar_slot: 0,
        window: 119,
    }));
    assert_eq!(
        encoded(&offhand),
        hex("1f02590201000000000a00000000000000000000000077")
    );
}

#[test]
fn encodes_lids_and_single_slots_like_gophertunnel() {
    let lid = GamePacket::BlockEvent(BlockEvent {
        position: [3, 64, -3],
        event: BLOCK_EVENT_LID,
        data: 1,
    });
    assert_eq!(encoded(&lid), hex("1a068001050202"));
    let editor = GamePacket::OpenSign(OpenSign {
        position: [3, 64, -3],
        is_front: true,
    });
    assert_eq!(encoded(&editor), hex("af020680010501"));
    let cleared = GamePacket::InventorySlot(Box::new(InventorySlot {
        window: 1,
        slot: 26,
        item: ItemInstance::empty(),
        shield_runtime_id: 0,
    }));
    let bytes = encoded(&cleared);
    assert_eq!(bytes[..5], hex("32011a0000"));
}

#[test]
fn encodes_block_effects_like_gophertunnel() {
    let broken = GamePacket::WorldEvent(WorldEvent {
        event: WORLD_EVENT_DESTROY_BLOCK,
        position: [1.5, 64.5, -2.5],
        data: -2_144_268_767,
    });
    assert_eq!(
        encoded(&broken),
        hex("19a21f0000c03f00008142000020c0bdc7f7fc0f")
    );
    let placed = GamePacket::WorldSound(WorldSound {
        sound: SOUND_PLACE,
        position: [1.0, 64.0, -3.0],
        data: -2_144_268_767,
        is_from_player: false,
    });
    assert_eq!(
        encoded(&placed),
        hex("7b05706c6163650000803f00008042000040c0bdc7f7fc0f013a0000ffffffffffffffff00")
    );
}
