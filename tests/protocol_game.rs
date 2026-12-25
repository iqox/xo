use std::sync::Arc;

use bytes::{Bytes, BytesMut};
use xo_protocol::{
    BiomeDefinition, ChunkRadiusUpdated, GameMode, GamePacket, ID_START_GAME, LevelChunk,
    NetworkChunkPublisherUpdate, PackResponse, PlayStatus, PlayStatusKind, ProtocolError,
    RawPacket, RequestChunkRadius, ResourcePackClientResponse, ResourcePackStack,
    SetLocalPlayerAsInitialised, StartGame,
};

const START_GAME: &str = concat!(
    "0b0201020000003f713d83420000003f000020410000b4420000000000000000000000000202",
    "000200800100010000000000000000000000000000000000010100000100000000000000000001",
    "040000000000000000000000000007312e32362e3730000000000000000001000000000000000002",
    "786f0000000070170000000000000000000007312e32362e37300a0000000000000000000000000",
    "0000000000000000000000000000000000000000000",
);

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

fn biome(name: &str, map_water_color: i32) -> BiomeDefinition {
    BiomeDefinition {
        name: name.to_owned(),
        temperature: 1.0,
        downfall: 2.0,
        foliage_snow: 0.0,
        depth: 0.0,
        scale: 0.25,
        map_water_color,
        rain: true,
        tags: vec!["c".to_owned()],
    }
}

fn fixture_start_game() -> StartGame {
    StartGame {
        entity_unique_id: 1,
        entity_runtime_id: 1,
        player_game_mode: GameMode::Creative,
        player_position: [0.5, 65.62, 0.5],
        pitch: 10.0,
        yaw: 90.0,
        world_seed: 0,
        dimension: 0,
        generator: 1,
        world_game_mode: GameMode::Creative,
        hardcore: false,
        difficulty: 1,
        world_spawn: [0, 64, 0],
        achievements_disabled: true,
        day_cycle_lock_time: 0,
        daylight_cycle: true,
        multiplayer_game: true,
        lan_broadcast: true,
        xbox_live_broadcast_mode: 0,
        platform_broadcast_mode: 0,
        commands_enabled: true,
        texture_packs_required: false,
        player_permissions: 1,
        server_chunk_tick_radius: 4,
        persona_disabled: false,
        custom_skins_disabled: false,
        emote_chat_muted: false,
        base_game_version: "1.26.70".to_owned(),
        new_nether: true,
        chat_restriction_level: 0,
        disable_player_interactions: false,
        level_id: String::new(),
        world_name: "xo".to_owned(),
        rewind_history_size: 0,
        server_authoritative_block_breaking: false,
        time: 6_000,
        custom_blocks: Arc::from([]),
        multiplayer_correlation_id: String::new(),
        server_authoritative_inventory: false,
        game_version: "1.26.70".to_owned(),
        client_side_generation: false,
        block_network_ids_are_hashes: false,
        server_authoritative_sound: false,
    }
}

#[test]
fn server_packets_match_gophertunnel_bytes() {
    let cases = [
        (
            GamePacket::ResourcePacksInfo(Arc::default()),
            "0600000000000000000000000000000000000000000000",
        ),
        (
            GamePacket::ResourcePackStack(ResourcePackStack {
                offer: Arc::default(),
                base_game_version: "1.26.70".to_owned(),
            }),
            "07000007312e32362e3730000000000000",
        ),
        (
            GamePacket::StartGame(Box::new(fixture_start_game())),
            START_GAME,
        ),
        (
            GamePacket::LevelChunk(LevelChunk {
                x: 3,
                z: -2,
                sub_chunk_count: 0,
                payload: Bytes::from([[0x01, 0x02].as_slice(), &[0xff; 23], &[0x00]].concat()),
            }),
            "3a060300000000001a0102ffffffffffffffffffffffffffffffffffffffffffffff0000",
        ),
        (
            GamePacket::ChunkRadiusUpdated(ChunkRadiusUpdated { radius: 8 }),
            "4610",
        ),
        (
            GamePacket::NetworkChunkPublisherUpdate(NetworkChunkPublisherUpdate {
                position: [0, 64, 0],
                radius: 128,
            }),
            "7900800100800100000000",
        ),
        (GamePacket::SetTime(6_000), "0ae05d"),
        (GamePacket::VoxelShapes(Arc::default()), "d10200000000"),
        (GamePacket::ItemRegistry(Arc::from(Vec::new())), "a20100"),
        (
            GamePacket::BiomeDefinitionList(Arc::from([biome("a", -1), biome("b", 2)])),
            "7a020000ffff0000803f0000004000000000000000000000803effffffff010101010000\
             0200ffff0000803f0000004000000000000000000000803e020000000101010100000301610163\
             0162",
        ),
        (GamePacket::CreativeContent(Arc::default()), "91010000"),
        (
            GamePacket::PlayStatus(PlayStatus {
                status: PlayStatusKind::PlayerSpawn,
            }),
            "0200000003",
        ),
    ];
    for (packet, expected) in cases {
        assert_eq!(encode(&packet), hex(expected), "{packet:?}");
    }
}

#[test]
fn jigsaw_structure_data_carries_four_empty_sorted_lists() {
    let mut expected = hex("b9020a00");
    for name in ["jigsaws", "processors", "structure_sets", "template_pools"] {
        expected.push(0x09);
        expected.push(u8::try_from(name.len()).unwrap_or(0));
        expected.extend_from_slice(name.as_bytes());
        expected.extend_from_slice(&[0x00, 0x00]);
    }
    expected.push(0x00);
    assert_eq!(encode(&GamePacket::JigsawStructureData), expected);
}

#[test]
fn a_stopped_daylight_cycle_is_a_game_rule() {
    let mut start = fixture_start_game();
    start.daylight_cycle = false;
    let mut rule = vec![0x0f];
    rule.extend_from_slice(b"dodaylightcycle");
    rule.extend_from_slice(&[0x00, 0x01, 0x00]);
    let stopped = encode(&GamePacket::StartGame(Box::new(start)));
    let running = hex(START_GAME);
    let shared = stopped.iter().zip(&running).take_while(|(a, b)| a == b);
    let shared = shared.count();
    assert_eq!(stopped[shared], 0x01);
    assert_eq!(stopped[shared + 1..][..rule.len()], rule);
    assert_eq!(stopped[shared + 1 + rule.len()..], running[shared + 1..]);
}

#[test]
fn start_game_has_its_packet_id() {
    let packet = GamePacket::StartGame(Box::new(fixture_start_game()));
    assert_eq!(packet.packet_id(), ID_START_GAME);
}

#[test]
fn decodes_client_spawn_packets_from_gophertunnel_bytes() {
    let cases = [
        (
            "080213646f776e6c6f6164696e6766696e6973686564",
            GamePacket::ResourcePackClientResponse(ResourcePackClientResponse {
                response: PackResponse::HaveAllPacks,
            }),
        ),
        (
            "0803197265736f757263657061636b737461636b66696e6973686564",
            GamePacket::ResourcePackClientResponse(ResourcePackClientResponse {
                response: PackResponse::Completed,
            }),
        ),
        (
            "451810",
            GamePacket::RequestChunkRadius(RequestChunkRadius {
                radius: 12,
                max_radius: 16,
            }),
        ),
        (
            "7101",
            GamePacket::SetLocalPlayerAsInitialised(SetLocalPlayerAsInitialised { runtime_id: 1 }),
        ),
    ];
    for (bytes, expected) in cases {
        assert_eq!(GamePacket::decode(&hex(bytes)), Ok(expected));
    }
}

#[test]
fn decodes_the_packs_a_client_wants() {
    let bytes = hex("08010b646f776e6c6f6164696e670201610162");
    assert_eq!(
        GamePacket::decode(&bytes),
        Ok(GamePacket::ResourcePackClientResponse(
            ResourcePackClientResponse {
                response: PackResponse::SendPacks(vec!["a".to_owned(), "b".to_owned()]),
            }
        ))
    );
}

#[test]
fn unknown_packets_keep_their_payload_and_can_be_sent() {
    let bytes = hex("8101ffffff");
    let raw = GamePacket::Raw(RawPacket {
        id: 129,
        payload: Bytes::from_static(&[0xFF; 3]),
    });
    assert_eq!(GamePacket::decode(&bytes), Ok(raw.clone()));
    let mut encoded = BytesMut::new();
    assert_eq!(raw.encode(&mut encoded), Ok(()));
    assert_eq!(encoded[..], bytes[..]);
}

#[test]
fn rejects_malformed_client_packets() {
    assert_eq!(
        GamePacket::decode(&hex("0804")),
        Err(ProtocolError::UnknownPackResponse(4))
    );
    assert_eq!(
        GamePacket::decode(&hex("0801008102")),
        Err(ProtocolError::TooManyPacks(257))
    );
    assert!(GamePacket::decode(&hex("010101")).is_ok());
    assert!(GamePacket::decode(&hex("4518")).is_err());
    assert_eq!(
        GamePacket::decode(&hex("710100")),
        Err(ProtocolError::TrailingBytes { remaining: 1 })
    );
}

#[test]
fn client_only_packets_cannot_be_encoded() {
    let mut out = BytesMut::from(&b"keep"[..]);
    let packet = GamePacket::RequestChunkRadius(RequestChunkRadius {
        radius: 4,
        max_radius: 4,
    });
    assert_eq!(
        packet.encode(&mut out),
        Err(ProtocolError::UnencodablePacket(69))
    );
    assert_eq!(&out[..], b"keep");
}
