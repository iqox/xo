use bytes::Bytes;
use xo_protocol::{
    GameMode, GamePacket, PLAYER_EYE_HEIGHT, PackResponse, PlayStatus, PlayStatusKind,
    ProtocolError, RawPacket, RequestChunkRadius, ResourcePackClientResponse, SPAWN_CHUNK_RADIUS,
    SetLocalPlayerAsInitialised, SpawnAction, SpawnCatalog, SpawnSequence, SpawnSettings,
};

fn settings(max_chunk_radius: i32) -> SpawnSettings {
    SpawnSettings {
        runtime_id: 7,
        game_mode: GameMode::Creative,
        position: [0.5, 64.0, 0.5],
        pitch: 0.0,
        yaw: 0.0,
        world_spawn: [0.5, 64.0, 0.5],
        world_name: "xo".to_owned(),
        time: 1_000,
        daylight_cycle: false,
        max_chunk_radius,
        catalog: SpawnCatalog::default(),
    }
}

fn pack(response: PackResponse) -> GamePacket {
    GamePacket::ResourcePackClientResponse(ResourcePackClientResponse { response })
}

fn radius(radius: i32) -> GamePacket {
    GamePacket::RequestChunkRadius(RequestChunkRadius {
        radius,
        max_radius: 32,
    })
}

fn initialised(runtime_id: u64) -> GamePacket {
    GamePacket::SetLocalPlayerAsInitialised(SetLocalPlayerAsInitialised { runtime_id })
}

fn ids(actions: &[SpawnAction]) -> Vec<u16> {
    actions
        .iter()
        .filter_map(|action| match action {
            SpawnAction::Send(packet) => Some(packet.packet_id()),
            SpawnAction::SendChunk { .. } => Some(58),
            SpawnAction::Spawned => None,
        })
        .collect()
}

fn ready_for_radius(max_chunk_radius: i32) -> SpawnSequence {
    let mut spawn = SpawnSequence::new(settings(max_chunk_radius));
    let mut out = Vec::new();
    spawn.start(&mut out);
    assert_eq!(
        spawn.handle(pack(PackResponse::HaveAllPacks), &mut out),
        Ok(())
    );
    assert_eq!(
        spawn.handle(pack(PackResponse::Completed), &mut out),
        Ok(())
    );
    spawn
}

#[test]
fn walks_the_full_spawn_sequence_in_order() {
    let mut spawn = SpawnSequence::new(settings(8));
    let mut out = Vec::new();

    spawn.start(&mut out);
    assert_eq!(ids(&out), [6]);

    out.clear();
    let raw = GamePacket::Raw(RawPacket {
        id: 129,
        payload: Bytes::new(),
    });
    assert_eq!(spawn.handle(raw, &mut out), Ok(()));
    assert_eq!(
        spawn.handle(pack(PackResponse::HaveAllPacks), &mut out),
        Ok(())
    );
    assert_eq!(ids(&out), [7]);

    out.clear();
    assert_eq!(
        spawn.handle(pack(PackResponse::Completed), &mut out),
        Ok(())
    );
    assert_eq!(ids(&out), [313, 337, 11, 162, 122]);
    let Some(SpawnAction::Send(GamePacket::StartGame(start))) = out.get(2) else {
        unreachable!("start game is the third packet");
    };
    assert!(start.server_authoritative_sound);
    assert_eq!(start.entity_runtime_id, 7);
    assert_eq!(start.entity_unique_id, 7);
    assert_eq!(start.player_game_mode, GameMode::Creative);
    assert_eq!(start.player_position, [0.5, 64.0 + PLAYER_EYE_HEIGHT, 0.5]);
    assert_eq!(start.world_spawn, [0, 64, 0]);
    assert_eq!(start.world_name, "xo");
    assert_eq!((start.time, start.daylight_cycle), (1_000, false));
    assert_eq!(start.game_version, "1.26.70");
    assert!(start.block_network_ids_are_hashes);

    out.clear();
    assert_eq!(spawn.handle(radius(2), &mut out), Ok(()));
    let sent = ids(&out);
    assert_eq!(sent.first(), Some(&70));
    assert_eq!(sent.get(1), Some(&121));
    assert_eq!(sent.iter().filter(|id| **id == 58).count(), 13);
    assert_eq!(&sent[sent.len() - 2..], [2, 145]);
    assert!(
        out.contains(&SpawnAction::Send(GamePacket::PlayStatus(PlayStatus {
            status: PlayStatusKind::PlayerSpawn,
        })))
    );
    assert!(!spawn.is_spawned());

    out.clear();
    assert_eq!(spawn.handle(initialised(7), &mut out), Ok(()));
    assert_eq!(out, [SpawnAction::Spawned]);
    assert!(spawn.is_spawned());

    out.clear();
    assert_eq!(spawn.handle(radius(4), &mut out), Ok(()));
    assert!(out.is_empty());
}

#[test]
fn clamps_the_requested_radius() {
    let mut spawn = ready_for_radius(3);
    let mut out = Vec::new();
    assert_eq!(spawn.handle(radius(64), &mut out), Ok(()));
    assert_eq!(
        out.first(),
        Some(&SpawnAction::Send(GamePacket::ChunkRadiusUpdated(
            xo_protocol::ChunkRadiusUpdated { radius: 3 }
        )))
    );
    assert_eq!(ids(&out).iter().filter(|id| **id == 58).count(), 29);

    let mut spawn = ready_for_radius(3);
    out.clear();
    assert_eq!(spawn.handle(radius(-5), &mut out), Ok(()));
    assert_eq!(ids(&out).iter().filter(|id| **id == 58).count(), 5);
}

#[test]
fn rejects_a_foreign_runtime_id() {
    let mut spawn = ready_for_radius(2);
    let mut out = Vec::new();
    assert_eq!(spawn.handle(radius(2), &mut out), Ok(()));
    assert_eq!(
        spawn.handle(initialised(8), &mut out),
        Err(ProtocolError::RuntimeIdMismatch {
            expected: 7,
            actual: 8
        })
    );
    assert!(!spawn.is_spawned());
}

#[test]
fn rejects_packets_out_of_order() {
    let mut spawn = SpawnSequence::new(settings(8));
    let mut out = Vec::new();
    spawn.start(&mut out);
    assert_eq!(
        spawn.handle(radius(4), &mut out),
        Err(ProtocolError::UnexpectedSpawnPacket(69))
    );
    assert_eq!(
        spawn.handle(initialised(7), &mut out),
        Err(ProtocolError::UnexpectedSpawnPacket(113))
    );

    let mut spawn = ready_for_radius(2);
    assert_eq!(
        spawn.handle(pack(PackResponse::Completed), &mut out),
        Err(ProtocolError::UnexpectedSpawnPacket(8))
    );
}

#[test]
fn start_runs_once() {
    let mut spawn = SpawnSequence::new(settings(8));
    let mut out = Vec::new();
    spawn.start(&mut out);
    spawn.start(&mut out);
    assert_eq!(ids(&out), [6]);
}

#[test]
fn honours_the_client_maximum_radius() {
    let mut spawn = ready_for_radius(8);
    let mut out = Vec::new();
    let request = GamePacket::RequestChunkRadius(RequestChunkRadius {
        radius: 12,
        max_radius: 2,
    });
    assert_eq!(spawn.handle(request, &mut out), Ok(()));
    assert_eq!(
        out.first(),
        Some(&SpawnAction::Send(GamePacket::ChunkRadiusUpdated(
            xo_protocol::ChunkRadiusUpdated { radius: 2 }
        )))
    );
    assert_eq!(ids(&out).iter().filter(|id| **id == 58).count(), 13);
}

#[test]
fn sends_the_nearest_chunks_first() {
    let mut spawn = ready_for_radius(4);
    let mut out = Vec::new();
    assert_eq!(spawn.handle(radius(4), &mut out), Ok(()));
    let distances: Vec<i32> = out
        .iter()
        .filter_map(|action| match action {
            SpawnAction::SendChunk { x, z } => Some(x * x + z * z),
            _ => None,
        })
        .collect();
    assert_eq!(distances.first(), Some(&0));
    assert!(distances.windows(2).all(|pair| pair[0] <= pair[1]));
}

#[test]
fn rejects_refused_and_download_requests() {
    for response in [PackResponse::Refused, PackResponse::SendPacks(Vec::new())] {
        let mut spawn = SpawnSequence::new(settings(8));
        let mut out = Vec::new();
        spawn.start(&mut out);
        out.clear();
        assert_eq!(
            spawn.handle(pack(response.clone()), &mut out),
            Err(ProtocolError::RejectedPackResponse(response))
        );
        assert!(out.is_empty());
    }
}

#[test]
fn requires_the_pack_stack_before_completion() {
    let mut spawn = SpawnSequence::new(settings(8));
    let mut out = Vec::new();
    spawn.start(&mut out);
    assert_eq!(
        spawn.handle(pack(PackResponse::Completed), &mut out),
        Err(ProtocolError::UnexpectedPackResponse(
            PackResponse::Completed
        ))
    );

    let mut spawn = SpawnSequence::new(settings(8));
    spawn.start(&mut out);
    assert_eq!(
        spawn.handle(pack(PackResponse::HaveAllPacks), &mut out),
        Ok(())
    );
    assert_eq!(
        spawn.handle(pack(PackResponse::HaveAllPacks), &mut out),
        Err(ProtocolError::UnexpectedPackResponse(
            PackResponse::HaveAllPacks
        ))
    );
}

#[test]
fn ignores_gameplay_packets_that_arrive_during_spawn() {
    let mut spawn = SpawnSequence::new(settings(8));
    let mut out = Vec::new();
    spawn.start(&mut out);
    out.clear();
    let interact = GamePacket::Interact(xo_protocol::Interact {
        action: 4,
        target_runtime_id: 0,
        position: None,
    });
    assert_eq!(spawn.handle(interact.clone(), &mut out), Ok(()));
    assert_eq!(
        spawn.handle(pack(PackResponse::HaveAllPacks), &mut out),
        Ok(())
    );
    assert_eq!(spawn.handle(interact, &mut out), Ok(()));
    assert_eq!(ids(&out), [7]);
}

#[test]
fn reports_the_negotiated_chunk_radius() {
    let mut spawn = ready_for_radius(6);
    assert_eq!(spawn.chunk_radius(), 0);
    let mut out = Vec::new();
    assert_eq!(spawn.handle(radius(12), &mut out), Ok(()));
    assert_eq!(spawn.chunk_radius(), 6);
}

#[test]
fn sends_only_the_inner_spawn_circle_before_spawning() {
    let mut spawn = ready_for_radius(8);
    let mut out = Vec::new();
    assert_eq!(spawn.handle(radius(8), &mut out), Ok(()));
    assert_eq!(spawn.chunk_radius(), 8);
    let chunks: Vec<(i32, i32)> = out
        .iter()
        .filter_map(|action| match action {
            SpawnAction::SendChunk { x, z } => Some((*x, *z)),
            _ => None,
        })
        .collect();
    assert_eq!(chunks.len(), 49);
    assert!(
        chunks
            .iter()
            .all(|(x, z)| x * x + z * z <= SPAWN_CHUNK_RADIUS * SPAWN_CHUNK_RADIUS)
    );
    assert!(matches!(
        out.first(),
        Some(SpawnAction::Send(GamePacket::ChunkRadiusUpdated(updated))) if updated.radius == 8
    ));
}

#[test]
fn remembers_a_radius_asked_while_the_world_is_shown() {
    let mut spawn = ready_for_radius(6);
    let mut out = Vec::new();
    assert_eq!(spawn.handle(radius(4), &mut out), Ok(()));
    assert_eq!(spawn.later_radius(), None);
    assert_eq!(spawn.handle(radius(5), &mut out), Ok(()));
    assert_eq!(spawn.later_radius().map(|asked| asked.radius), Some(5));
    assert_eq!(spawn.chunk_radius(), 4);
}
