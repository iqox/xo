use std::sync::Arc;

use bytes::BytesMut;
use xo_binary::Writer;
use xo_protocol::{
    ContainerClose, ContainerOpen, ContainerSetData, ContainerSlots, CraftingData, CraftingRecipe,
    EnchantOption, Enchantment, GamePacket, HeldItem, Interact, InventoryContent, ItemInstance,
    ItemStack, MAX_STACK_ACTIONS_PER_PACKET, MAX_STACK_REQUESTS, MobEquipment, ProtocolError,
    RecipeIngredient, RecipeShape, SlotInfo, SlotRef, StackAction, StackOutcome, StackRequest,
    StackResponse,
};

const STONE: i32 = -2_144_268_767;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .filter_map(|i| text.get(i..i + 2))
        .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect()
}

fn encode(packet: &GamePacket) -> Vec<u8> {
    let mut out = BytesMut::new();
    assert_eq!(packet.encode(&mut out), Ok(()));
    out.to_vec()
}

fn slot(container: u8, slot: u8, stack_id: i32) -> SlotRef {
    SlotRef {
        container,
        dynamic_id: None,
        slot,
        stack_id,
    }
}

fn stack(network_id: i32, count: u16, block_runtime_id: i32) -> ItemStack {
    ItemStack {
        network_id,
        count,
        metadata: 0,
        block_runtime_id,
        nbt: None,
    }
}

#[test]
fn the_recipes_are_written_as_the_client_reads_them() -> Result<(), ProtocolError> {
    let stone = |metadata| RecipeIngredient::Item {
        name: "minecraft:stone".to_owned(),
        metadata,
    };
    let data = CraftingData {
        recipes: vec![
            CraftingRecipe {
                network_id: 1,
                name: "slab".to_owned(),
                shape: Some(RecipeShape {
                    width: 2,
                    height: 1,
                    is_mirrored: true,
                }),
                ingredients: vec![stone(None), RecipeIngredient::Empty],
                results: vec![stack(1, 2, STONE)],
                block: "crafting_table".to_owned(),
                priority: 50,
            },
            CraftingRecipe {
                network_id: 300,
                name: "tag".to_owned(),
                shape: None,
                ingredients: vec![
                    RecipeIngredient::Tag("minecraft:planks".to_owned()),
                    stone(Some(5)),
                ],
                results: vec![stack(1, 1, STONE)],
                block: "furnace".to_owned(),
                priority: -1,
            },
        ],
        shield_runtime_id: 380,
    };
    let expected = concat!(
        "340104736c616204020201046e616d650f6d696e6563726166743a73746f6e65feff030200feff03",
        "000102020000bdc7f7fc0f0a00000000000000000000000000000000000000000000000000000e63",
        "72616674696e675f7461626c6564010102000101037461670201086974656d5f746167106d696e65",
        "63726166743a706c616e6b73feff030201046e616d650f6d696e6563726166743a73746f6e650a02",
        "0102010000bdc7f7fc0f0a0000000000000000000000000000000000000000000000000000076675",
        "726e61636501010200ac0200000000000000000001",
    );
    let mut out = BytesMut::new();
    GamePacket::CraftingData(Arc::new(data)).encode(&mut out)?;
    assert_eq!(out.as_ref(), hex(expected));
    Ok(())
}

#[test]
fn server_inventory_packets_match_gophertunnel_bytes() {
    let cases = [
        (
            GamePacket::ContainerOpen(ContainerOpen {
                window: 0,
                container_type: 0xff,
                position: [0, 64, -3],
                entity_unique_id: -1,
            }),
            "2e00ff0080010501",
        ),
        (
            GamePacket::ContainerClose(ContainerClose {
                window: 0,
                container_type: 0xff,
                server_side: false,
            }),
            "2f00ff00",
        ),
        (
            GamePacket::ContainerSetData(ContainerSetData {
                window: 3,
                key: 1,
                value: 1600,
            }),
            "3303028019",
        ),
        (
            GamePacket::InventoryContent(Box::new(InventoryContent {
                window: 0,
                items: vec![
                    ItemInstance {
                        stack: stack(1, 64, STONE),
                        stack_id: 7,
                    },
                    ItemInstance::empty(),
                    ItemInstance {
                        stack: stack(358, 1, 0),
                        stack_id: 8,
                    },
                ],
                shield_runtime_id: 358,
            })),
            concat!(
                "3100030100400000010ea19cc481080a0000000000000000000000000000000000006601",
                "0100000110001200000000000000000000000000000000000000000000000000000000",
            ),
        ),
        (
            GamePacket::ItemStackResponse(vec![
                StackResponse {
                    request_id: -3,
                    outcome: StackOutcome::Accepted(vec![
                        ContainerSlots {
                            container: 28,
                            dynamic_id: None,
                            slots: vec![
                                SlotInfo {
                                    slot: 2,
                                    count: 64,
                                    stack_id: 5,
                                    damage: 700,
                                },
                                SlotInfo {
                                    slot: 3,
                                    count: 0,
                                    stack_id: 0,
                                    damage: 0,
                                },
                            ],
                        },
                        ContainerSlots {
                            container: 59,
                            dynamic_id: Some(9),
                            slots: vec![SlotInfo {
                                slot: 0,
                                count: 0,
                                stack_id: 0,
                                damage: 0,
                            }],
                        },
                    ]),
                },
                StackResponse {
                    request_id: -5,
                    outcome: StackOutcome::Rejected,
                },
                StackResponse {
                    request_id: -7,
                    outcome: StackOutcome::Accepted(Vec::new()),
                },
            ]),
            "940103000501021c0002020240010a0000f80a030300000000003b01090000000100000000000000010900000d00",
        ),
    ];
    for (packet, expected) in cases {
        assert_eq!(encode(&packet), hex(expected), "{packet:?}");
    }
}

#[test]
fn decodes_client_inventory_packets_from_gophertunnel_bytes() {
    let cases = [
        (
            "21060100",
            GamePacket::Interact(Interact {
                action: 6,
                target_runtime_id: 1,
                position: None,
            }),
        ),
        (
            "210409010000c03f00000040000040c0",
            GamePacket::Interact(Interact {
                action: 4,
                target_runtime_id: 9,
                position: Some([1.5, 2.0, -3.0]),
            }),
        ),
        (
            "2f00ff00",
            GamePacket::ContainerClose(ContainerClose {
                window: 0,
                container_type: 0xff,
                server_side: false,
            }),
        ),
        (
            "1f0101004000000108a19cc481080a00000000000000000000030300",
            GamePacket::MobEquipment(MobEquipment {
                runtime_id: 1,
                item: HeldItem {
                    network_id: 1,
                    count: 64,
                    metadata: 0,
                    block_runtime_id: STONE,
                    stack_id: 4,
                },
                inventory_slot: 3,
                hotbar_slot: 3,
                window: 0,
            }),
        ),
    ];
    for (bytes, expected) in cases {
        assert_eq!(GamePacket::decode(&hex(bytes)), Ok(expected));
    }
}

#[test]
fn decodes_every_supported_stack_action() {
    let bytes = hex(concat!(
        "93010201030c0e0c0112140101010f6d696e6563726166743a73746f6e65004000000a",
        "00000000000000000000010000403c0032ffffffff1c0002000000000101780200000005",
        "060101203b0000050000000c00140000000002021c0000050000001d0009000000000303",
        "021c000106000000010404013b010400000000070000000505031d000a08000000060603",
        "0000000000",
    ));
    let expected = vec![
        StackRequest {
            id: -1,
            actions: vec![
                StackAction::CraftCreative {
                    creative_id: 12,
                    crafts: 1,
                },
                StackAction::CraftResultsDeprecated,
                StackAction::Take {
                    count: 64,
                    source: slot(60, 50, -1),
                    destination: slot(28, 2, 0),
                },
            ],
        },
        StackRequest {
            id: -3,
            actions: vec![
                StackAction::Place {
                    count: 32,
                    source: slot(59, 0, 5),
                    destination: slot(12, 20, 0),
                },
                StackAction::Swap {
                    source: slot(28, 0, 5),
                    destination: slot(29, 9, 0),
                },
                StackAction::Drop {
                    count: 2,
                    source: slot(28, 1, 6),
                },
                StackAction::Destroy {
                    count: 1,
                    source: SlotRef {
                        container: 59,
                        dynamic_id: Some(4),
                        slot: 0,
                        stack_id: 7,
                    },
                },
                StackAction::Consume {
                    count: 3,
                    source: slot(29, 10, 8),
                },
                StackAction::Create { results_slot: 3 },
            ],
        },
    ];
    assert_eq!(
        GamePacket::decode(&bytes),
        Ok(GamePacket::ItemStackRequest(expected))
    );
}

#[test]
fn rejects_unsupported_and_oversized_stack_requests() {
    assert!(matches!(
        GamePacket::decode(&hex("93010101010a0a00")),
        Err(ProtocolError::BinaryDecode(_))
    ));
    let mut oversized = hex("9301");
    oversized.push(u8::try_from(MAX_STACK_REQUESTS + 1).unwrap_or(0));
    assert_eq!(
        GamePacket::decode(&oversized),
        Err(ProtocolError::CollectionLimitExceeded {
            len: MAX_STACK_REQUESTS + 1,
            limit: MAX_STACK_REQUESTS,
        })
    );
}

#[test]
fn bounds_the_stack_actions_of_a_whole_packet() {
    let packet = |counts: &[u8]| {
        let mut bytes = hex("9301");
        bytes.push(u8::try_from(counts.len()).unwrap());
        for count in counts {
            bytes.extend([1, *count]);
            for _ in 0..*count {
                bytes.extend([6, 6, 0]);
            }
            bytes.extend([0; 5]);
        }
        GamePacket::decode(&bytes)
    };
    assert!(matches!(
        packet(&[64; 4]),
        Ok(GamePacket::ItemStackRequest(requests)) if requests.len() == 4
    ));
    assert_eq!(
        packet(&[64, 64, 64, 64, 1]),
        Err(ProtocolError::CollectionLimitExceeded {
            len: MAX_STACK_ACTIONS_PER_PACKET + 1,
            limit: MAX_STACK_ACTIONS_PER_PACKET,
        })
    );
}

#[test]
fn client_inventory_packets_cannot_be_encoded() {
    let mut out = BytesMut::new();
    let packet = GamePacket::ItemStackRequest(Vec::new());
    assert_eq!(
        packet.encode(&mut out),
        Err(ProtocolError::UnencodablePacket(147))
    );
    assert!(out.is_empty());
}

#[test]
fn decodes_every_remaining_stack_action_as_unsupported_or_mine_block() {
    let bytes = hex(concat!(
        "930101150a0709080a0203090b06f0012a0000000a0cac02020b0d070104000000000101146d",
        "696e6563726166743a6f616b5f706c616e6b7306020002020e712e616e795f74616728277827",
        "290a0001000303106d696e6563726166743a706c616e6b7304000d0f09000000000e100b0000",
        "0001090f1103627269011012097265636f72642e313301111301046e616d6500000000",
    ));
    let expected = StackRequest {
        id: -11,
        actions: vec![
            StackAction::Unsupported(9),
            StackAction::Unsupported(10),
            StackAction::MineBlock {
                hotbar_slot: 3,
                predicted_durability: 120,
                stack_id: 42,
            },
            StackAction::CraftRecipe {
                recipe_id: 300,
                times: 2,
            },
            StackAction::CraftRecipeAuto {
                recipe_id: 7,
                times: 1,
            },
            StackAction::CraftRecipeOptional {
                recipe_id: 9,
                name: Some("name".to_owned()),
            },
            StackAction::Unsupported(16),
            StackAction::Unsupported(17),
            StackAction::Unsupported(18),
            StackAction::Unsupported(19),
        ],
    };
    assert_eq!(
        GamePacket::decode(&bytes),
        Ok(GamePacket::ItemStackRequest(vec![expected]))
    );
    assert_eq!(
        GamePacket::decode(&hex("9301010101131300")),
        Err(ProtocolError::UnsupportedStackAction(19))
    );
}

#[test]
fn an_item_with_a_lot_of_data_can_be_held() {
    let mut bytes = BytesMut::new();
    let mut writer = Writer::new(&mut bytes);
    writer.write_var_u32(31);
    writer.write_var_u64(1);
    writer.write_i16_le(5);
    writer.write_u16_le(1);
    writer.write_var_u32(0);
    writer.write_bool(false);
    writer.write_var_u32(7);
    writer.write_var_u32(200_000);
    let header = writer.len();
    writer.write_slice(&vec![1; 200_000]);
    writer.write_slice(&[2, 2, 0]);
    let decoded = GamePacket::decode(&bytes);
    let Ok(GamePacket::MobEquipment(equipment)) = decoded else {
        unreachable!("{decoded:?}");
    };
    assert_eq!((equipment.item.network_id, equipment.hotbar_slot), (5, 2));
    assert!(GamePacket::decode(&bytes[..header + 10]).is_err());
}

#[test]
fn enchant_options_match_gophertunnel_bytes() {
    let option = EnchantOption {
        id: 100_000,
        levels: 30,
        enchantments: vec![(Enchantment::Sharpness, 5), (Enchantment::Unbreaking, 3)],
        name: "ab".to_owned(),
    };
    let packet = GamePacket::PlayerEnchantOptions(vec![option]);
    let expected = "9201011e0000000002090511030000026162a08d06";
    assert_eq!(encode(&packet), hex(expected));
    let packet = GamePacket::PlayerEnchantOptions(Vec::new());
    assert_eq!(encode(&packet), hex("920100"));
}

#[test]
fn the_name_of_an_anvil_is_read_with_its_request() {
    let read = |index: &str, texts: &str| {
        let bytes = hex(&format!("93010105010d0f07{index}{texts}03000000"));
        let Ok(GamePacket::ItemStackRequest(requests)) = GamePacket::decode(&bytes) else {
            unreachable!("{index} {texts}");
        };
        requests[0].actions[0].clone()
    };
    let named = |name: Option<&str>| StackAction::CraftRecipeOptional {
        recipe_id: 7,
        name: name.map(str::to_owned),
    };
    assert_eq!(read("00000000", "010456617261"), named(Some("Vara")));
    assert_eq!(read("01000000", "0201610162"), named(Some("b")));
    assert_eq!(read("00000000", "00"), named(None));
    assert_eq!(read("ffffffff", "00"), named(None));
    for outside in ["ffffffff", "01000000", "ffffff7f"] {
        assert_eq!(read(outside, "0100"), StackAction::Unsupported(15));
    }
}
