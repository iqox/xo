use bytes::{Bytes, BytesMut};
use xo_protocol::{
    ANIMATE_CRITICAL_HIT, Animate, DeathInfo, EffectChange, GamePacket, InventoryTransaction,
    MobEffect, PLAYER_ACTION_RESPAWN, PlayerAction, ProtocolError, RESPAWN_CLIENT_READY,
    RESPAWN_SEARCHING, Respawn, ScoreChange, WorldSound,
};

const POSITION: [f32; 3] = [0.5, 64.0, -3.3];

fn encoded(packet: &GamePacket) -> String {
    let mut out = BytesMut::new();
    assert_eq!(packet.encode(&mut out), Ok(()));
    out.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .filter_map(|start| u8::from_str_radix(hex.get(start..start + 2)?, 16).ok())
        .collect()
}

#[test]
fn encodes_combat_packets_like_gophertunnel() {
    let respawn = Respawn {
        position: POSITION,
        state: RESPAWN_SEARCHING,
        runtime_id: 300,
    };
    let death = DeathInfo {
        cause: "death.attack.player".to_owned(),
        parameters: vec!["Bea".to_owned(), "Ana".to_owned()],
    };
    let effect = MobEffect {
        runtime_id: 300,
        change: EffectChange::Added,
        effect: 14,
        amplifier: 1,
        has_particles: true,
        ticks: 600,
    };
    let removed = MobEffect {
        change: EffectChange::Removed,
        amplifier: 0,
        has_particles: false,
        ticks: 0,
        ..effect
    };
    let score = ScoreChange::SetPlayer {
        id: 5,
        unique_id: 5,
        objective: "xo",
        score: 20,
    };
    let critical = Animate {
        action: ANIMATE_CRITICAL_HIT,
        runtime_id: 300,
        data: 55,
    };
    let attack = WorldSound {
        sound: "attack.strong",
        position: POSITION,
        data: -1,
        is_from_player: true,
    };
    for (packet, expected) in [
        (
            GamePacket::Respawn(respawn),
            "2d0000003f00008042333353c000ac02",
        ),
        (
            GamePacket::DeathInfo(death),
            "bd011364656174682e61747461636b2e706c61796572020342656103416e61",
        ),
        (GamePacket::MobEffect(effect), "1cac02011c0201b0090000"),
        (GamePacket::MobEffect(removed), "1cac02031c0000000000"),
        (
            GamePacket::SetScore(vec![score]),
            "6c01010c6368616e6765706c617965720a02786f140000000a",
        ),
        (GamePacket::Animate(critical), "2c04ac0200005c420000"),
        (
            GamePacket::WorldSound(attack),
            concat!(
                "7b0d61747461636b2e7374726f6e670000003f00008042333353c001",
                "106d696e6563726166743a706c617965720000ffffffffffffffff00"
            ),
        ),
    ] {
        assert_eq!(encoded(&packet), expected);
    }
}

#[test]
fn decodes_what_a_fighting_client_sends() {
    let ready = Respawn {
        position: POSITION,
        state: RESPAWN_CLIENT_READY,
        runtime_id: 300,
    };
    let action = PlayerAction {
        runtime_id: 300,
        action: PLAYER_ACTION_RESPAWN,
    };
    let attack = InventoryTransaction::Attack {
        target: 300,
        hotbar_slot: 2,
    };
    let click = InventoryTransaction::ClickActor {
        target: 300,
        hotbar_slot: 2,
    };
    for (hex, packet) in [
        (
            "2d0000003f00008042333353c002ac02",
            GamePacket::Respawn(ready),
        ),
        ("24ac020e0280010500000001", GamePacket::PlayerAction(action)),
        (
            "1e00000300ac0202040000000000000000000000003f00008242333353c0000000000000000000000000",
            GamePacket::InventoryTransaction(attack),
        ),
        (
            "1e00000300ac020004000000000000000000000000000000000000000000000000000000000000000000",
            GamePacket::InventoryTransaction(click),
        ),
        (
            "1e00000300ac020404000000000000000000000000000000000000000000000000000000000000000000",
            GamePacket::InventoryTransaction(InventoryTransaction::Other),
        ),
    ] {
        let payload = Bytes::from(bytes(hex));
        assert_eq!(GamePacket::decode(&payload), Ok(packet));
        for end in 1..payload.len() {
            assert!(GamePacket::decode(&payload[..end]).is_err(), "{hex} {end}");
        }
    }
    assert!(matches!(
        GamePacket::PlayerAction(action).encode(&mut BytesMut::new()),
        Err(ProtocolError::UnencodablePacket(_))
    ));
}
