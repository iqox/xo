use bytes::BytesMut;
use xo_protocol::{
    BlockAction, BlockChange, GamePacket, HeldItem, InventoryTransaction, ItemDrop,
    MAX_INPUT_FLAGS, MOVE_MODE_RESET, MOVE_MODE_TELEPORT, MovePlayer, PlayerAuthInput,
    ProtocolError, SlotRef, StackAction, StackRequest, UPDATE_BLOCK_NETWORK, UpdateBlock,
    UpdateBlockSynced, UseItem,
};

const STONE: i32 = -2_144_268_767;
const STONE_HASH: u32 = 0x8031_0e21;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .filter_map(|i| text.get(i..i + 2))
        .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect()
}

fn stone() -> HeldItem {
    HeldItem {
        network_id: 1,
        count: 64,
        metadata: 0,
        block_runtime_id: STONE,
        stack_id: 2,
    }
}

fn use_item(action: i32) -> UseItem {
    UseItem {
        action,
        trigger: 1,
        position: [2, 63, -1],
        face: 1,
        hotbar_slot: 0,
        hand: 0,
        held: stone(),
        player_position: [0.5, 65.62, 0.5],
        clicked_position: [0.25, 1.0, 0.75],
        block_runtime_id: STONE_HASH,
        prediction: 1,
    }
}

fn slot(container: u8, slot: u8, stack_id: i32) -> SlotRef {
    SlotRef {
        container,
        dynamic_id: None,
        slot,
        stack_id,
    }
}

#[test]
fn encodes_update_block_like_gophertunnel() {
    let mut out = BytesMut::new();
    let packet = GamePacket::UpdateBlock(UpdateBlock {
        position: [2, 64, -1],
        block: STONE_HASH,
        flags: UPDATE_BLOCK_NETWORK,
        layer: 0,
    });
    assert_eq!(packet.encode(&mut out), Ok(()));
    assert_eq!(out.to_vec(), hex("1504800101a19cc481080200"));
}

#[test]
fn encodes_a_block_that_starts_and_stops_falling_like_gophertunnel() {
    for (change, end) in [
        (BlockChange::BecomesActor, "01"),
        (BlockChange::BecomesBlock, "02"),
    ] {
        let mut out = BytesMut::new();
        let packet = GamePacket::UpdateBlockSynced(UpdateBlockSynced {
            update: UpdateBlock {
                position: [2, 64, -1],
                block: STONE_HASH,
                flags: UPDATE_BLOCK_NETWORK,
                layer: 0,
            },
            actor: 300,
            change,
        });
        assert_eq!(packet.encode(&mut out), Ok(()));
        let expected = format!("6e04800101a19cc481080200ac02{end}");
        assert_eq!(out.to_vec(), hex(&expected));
    }
}

#[test]
fn decodes_inventory_transactions_from_gophertunnel_bytes() {
    let cases = [
        (
            concat!(
                "1e0301011c01000201000100000001004000000104a19cc481080a0000000000000000",
                "000000000000000000000001047e0101000001004000000104a19cc481080a00000000",
                "0000000000000000003f713d83420000003f0000803e0000803f0000403fa19cc48108",
                "0100",
            ),
            InventoryTransaction::UseItem(use_item(0)),
        ),
        (
            concat!(
                "1e00000400000601004000000104a19cc481080a000000000000000000000000803f00",
                "0000400000404000",
            ),
            InventoryTransaction::ReleaseItem,
        ),
        (
            concat!(
                "1e000003000702040000000000000000000000803f0000004000004040000080400000",
                "a0400000c040",
            ),
            InventoryTransaction::Attack {
                target: 7,
                hotbar_slot: 2,
            },
        ),
        (
            concat!(
                "1e000003000700040000000000000000000000803f0000004000004040000080400000",
                "a0400000c040",
            ),
            InventoryTransaction::ClickActor {
                target: 7,
                hotbar_slot: 2,
            },
        ),
        ("1e00000000", InventoryTransaction::Mismatch),
    ];
    for (bytes, expected) in cases {
        assert_eq!(
            GamePacket::decode(&hex(bytes)),
            Ok(GamePacket::InventoryTransaction(expected))
        );
    }
}

#[test]
fn decodes_player_auth_input_from_gophertunnel_bytes() {
    let full = hex(concat!(
        "9001000020410000a0410000003f713d83420000003f000000000000803f0000a04103444648",
        "010000000020410000a041d209000000000ad7a3bd00000000010000000401047e0101000001",
        "004000000104a19cc481080a000000000000000000000000003f713d83420000003f0000803e",
        "0000803f0000403fa19cc4810801000111010000011c0000020000003b000000000000000000",
        "0000010200047e010234047e0102010000803f000000400109000000000000803f0000000000",
        "0000000000803f000000000000803f",
    ));
    let expected = PlayerAuthInput {
        flags: (1 << 34) | (1 << 35) | (1 << 36),
        pitch: 10.0,
        yaw: 20.0,
        head_yaw: 20.0,
        position: [0.5, 65.62, 0.5],
        tick: 1234,
        use_item: Some(use_item(2)),
        stack_request: Some(StackRequest {
            id: -9,
            actions: vec![StackAction::Take {
                count: 1,
                source: slot(28, 0, 2),
                destination: slot(59, 0, 0),
            }],
        }),
        block_actions: vec![
            BlockAction {
                action: 0,
                position: [2, 63, -1],
                face: 1,
            },
            BlockAction {
                action: 26,
                position: [2, 63, -1],
                face: 1,
            },
        ],
    };
    assert_eq!(
        GamePacket::decode(&full),
        Ok(GamePacket::PlayerAuthInput(Box::new(expected)))
    );

    let plain = hex(concat!(
        "9001000000000000000000004040713d8542000080c00000000000000000000000000000",
        "000000000000000000000700000000000000000000000000000000000000000000000000",
        "0000000000000000000000000000000000000000",
    ));
    assert_eq!(
        GamePacket::decode(&plain),
        Ok(GamePacket::PlayerAuthInput(Box::new(PlayerAuthInput {
            flags: 0,
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            position: [3.0, 66.62, -4.0],
            tick: 7,
            use_item: None,
            stack_request: None,
            block_actions: Vec::new(),
        })))
    );
}

#[test]
fn rejects_malformed_interaction_packets() {
    assert_eq!(
        GamePacket::decode(&hex("1e00000900")),
        Err(ProtocolError::UnknownTransactionType(9))
    );
    let mut flags = hex("9001");
    flags.extend([0; 32]);
    flags.push(u8::try_from(MAX_INPUT_FLAGS + 1).unwrap_or(0));
    assert_eq!(
        GamePacket::decode(&flags),
        Err(ProtocolError::CollectionLimitExceeded {
            len: MAX_INPUT_FLAGS + 1,
            limit: MAX_INPUT_FLAGS,
        })
    );
}

#[test]
fn encodes_move_player_like_gophertunnel() {
    let reset = MovePlayer {
        runtime_id: 1,
        position: [0.5, 65.62, -3.0],
        pitch: 10.0,
        yaw: -90.0,
        head_yaw: -90.0,
        mode: MOVE_MODE_RESET,
        on_ground: false,
        tick: 1234,
    };
    let teleport = MovePlayer {
        mode: MOVE_MODE_TELEPORT,
        ..reset
    };
    let place = "13010000003f713d8342000040c0000020410000b4c20000b4c2";
    for (moved, rest) in [
        (reset, "01000000d209"),
        (teleport, "020000010000000000000000d209"),
    ] {
        let mut out = BytesMut::new();
        assert_eq!(GamePacket::MovePlayer(moved).encode(&mut out), Ok(()));
        assert_eq!(out.as_ref(), hex(&format!("{place}{rest}")).as_slice());
    }
}

#[test]
fn reads_the_drop_key_and_nothing_else_as_a_drop() {
    let world = "02000100000000000000000000010001000000a19cc481080a00000000000000000000";
    let stack = concat!(
        "01004000000104a19cc481080a00000000000000000000",
        "01003f00000104a19cc481080a00000000000000000000",
    );
    let decode = |head: &str, actions: &[String]| {
        let bytes = format!("1e{head}{:02x}{}", actions.len(), actions.concat());
        GamePacket::decode(&hex(&bytes))
    };
    let hotbar = format!("0001000004{stack}");
    let drop = |request_id| {
        Ok(GamePacket::InventoryTransaction(
            InventoryTransaction::Drop {
                request_id,
                item: ItemDrop {
                    slot: 4,
                    held: stone(),
                    count: 1,
                },
            },
        ))
    };
    let requested = "0701011c010400";
    assert_eq!(
        decode(requested, &[world.to_owned(), hotbar.clone()]),
        drop(-4)
    );
    assert_eq!(
        decode("000000", &[hotbar.clone(), world.to_owned()]),
        drop(0)
    );

    let mismatch = Ok(GamePacket::InventoryTransaction(
        InventoryTransaction::Mismatch,
    ));
    let offhand = format!("0001770004{stack}");
    for actions in [
        vec![world.to_owned()],
        vec![world.to_owned(), world.to_owned()],
        vec![hotbar.clone(), hotbar.clone()],
        vec![world.to_owned(), offhand],
        vec![world.to_owned(), hotbar.clone(), hotbar],
    ] {
        assert_eq!(decode("000000", &actions), mismatch);
    }
}
