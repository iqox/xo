use bytes::BytesMut;
use xo_protocol::{
    BossChange, BossEvent, Emote, FormAnswer, FormRequest, FormResponse, GamePacket, HudElement,
    ItemCooldown, MAX_FORM_RESPONSE_BYTES, NetworkStackLatency, PlaySound, ProtocolError,
    SIDEBAR_SLOT, ScoreChange, SetDisplayObjective, SetHud, SetTitle, SpawnParticle, StopSound,
    Text, ToastRequest, Transfer,
};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn encoded(packet: &GamePacket) -> String {
    let mut out = BytesMut::new();
    assert_eq!(packet.encode(&mut out), Ok(()));
    hex(&out)
}

fn answer(payload: &[u8]) -> Result<GamePacket, ProtocolError> {
    GamePacket::decode(&[&[0x65], payload].concat())
}

#[test]
fn titles_match_gophertunnel() {
    let go = || "Go".to_owned();
    let times = SetTitle::Times {
        fade_in: 5,
        stay: 40,
        fade_out: 10,
    };
    for (title, bytes) in [
        (SetTitle::Title(go()), "580402476f000000000000"),
        (SetTitle::Subtitle(go()), "580602476f000000000000"),
        (SetTitle::ActionBar(go()), "580802476f000000000000"),
        (times, "580a000a5014000000"),
        (SetTitle::Clear, "580000000000000000"),
        (SetTitle::Reset, "580200000000000000"),
    ] {
        assert_eq!(encoded(&GamePacket::SetTitle(title)), bytes);
    }
}

#[test]
fn sidebars_and_boss_bars_match_gophertunnel() {
    let objective = "xo";
    let display = SetDisplayObjective {
        slot: SIDEBAR_SLOT,
        objective,
        title: "Spleef".to_owned(),
    };
    assert_eq!(
        encoded(&GamePacket::SetDisplayObjective(display)),
        "6b077369646562617202786f0653706c6565660564756d6d7900"
    );
    assert_eq!(encoded(&GamePacket::RemoveObjective(objective)), "6a02786f");
    let changes = vec![
        ScoreChange::Remove { id: 3, objective },
        ScoreChange::Set {
            id: 3,
            objective,
            score: 3,
            text: "Left: 2".to_owned(),
        },
    ];
    assert_eq!(
        encoded(&GamePacket::SetScore(changes)),
        concat!(
            "6c02000672656d6f7665060102786f03106368616e676566616b65706c61796572",
            "0602786f03000000074c6566743a2032"
        )
    );
    let boss = |change| {
        encoded(&GamePacket::BossEvent(BossEvent {
            unique_id: 1,
            change,
            title: "Dragon".to_owned(),
            progress: 0.5,
            colour: 2,
            overlay: 1,
        }))
    };
    assert_eq!(boss(BossChange::Show), "4a020006447261676f6e000000003f0201");
    assert_eq!(
        boss(BossChange::Style),
        "4a020706447261676f6e000000003f0201"
    );
}

#[test]
fn effects_and_notices_match_gophertunnel() {
    let position = [0.5, 64.0, -3.3];
    let cooldown = ItemCooldown {
        category: "A".to_owned(),
        ticks: 100,
    };
    let toast = ToastRequest {
        title: "A".to_owned(),
        message: "B".to_owned(),
    };
    let sound = PlaySound {
        name: "random.orb".to_owned(),
        position,
        volume: 1.0,
        pitch: 1.5,
    };
    let particle = SpawnParticle {
        name: "minecraft:heart_particle".to_owned(),
        position,
        variables: None,
    };
    let particle_with_vars = SpawnParticle {
        name: "minecraft:heart_particle".to_owned(),
        position,
        variables: Some("[]".to_owned()),
    };
    let transfer = Transfer {
        address: "play.example.com".to_owned(),
        port: 19133,
    };
    let latency = NetworkStackLatency {
        timestamp: 300,
        needs_response: true,
    };
    let hi = || "Hi".to_owned();
    for (packet, bytes) in [
        (GamePacket::ToastRequest(toast), "ba0101410142"),
        (GamePacket::ItemCooldown(cooldown), "b0010141c801"),
        (
            GamePacket::PlaySound(sound),
            "560a72616e646f6d2e6f7262088008330000803f0000c03f000000000000",
        ),
        (
            GamePacket::StopSound(StopSound::Named("random.orb".to_owned())),
            "570a72616e646f6d2e6f72620000",
        ),
        (GamePacket::StopSound(StopSound::All), "57000100"),
        (
            GamePacket::SpawnParticle(particle),
            concat!(
                "7600010000003f00008042333353c0186d696e6563726166743a68656172",
                "745f7061727469636c6500"
            ),
        ),
        (
            GamePacket::SpawnParticle(particle_with_vars),
            concat!(
                "7600010000003f00008042333353c0186d696e6563726166743a68656172",
                "745f7061727469636c6501025b5d"
            ),
        ),
        (
            GamePacket::SetSpawnPosition([1, 64, -2]),
            "2b02028001030002800103",
        ),
        (
            GamePacket::SetHud(SetHud {
                elements: vec![HudElement::Health, HudElement::Food],
                is_shown: false,
            }),
            "b402020c1000",
        ),
        (
            GamePacket::Emote(Emote {
                runtime_id: 2,
                emote: "ab".to_owned(),
                ticks: 60,
            }),
            "8a01020261623c000003",
        ),
        (
            GamePacket::Transfer(transfer),
            "5510706c61792e6578616d706c652e636f6dbd4a000000",
        ),
        (
            GamePacket::NetworkStackLatency(latency),
            "732c0100000000000001",
        ),
        (GamePacket::Text(Text::Tip(hi())), "09000005024869000000"),
        (
            GamePacket::Text(Text::Popup(hi())),
            "090002030248690000000000",
        ),
        (
            GamePacket::Text(Text::JukeboxPopup(hi())),
            "090002040248690000000000",
        ),
    ] {
        assert_eq!(encoded(&packet), bytes);
    }
}

#[test]
fn forms_match_gophertunnel() {
    let form = FormRequest {
        id: 7,
        json: "{}".to_owned(),
    };
    assert_eq!(encoded(&GamePacket::FormRequest(form)), "6407027b7d");
    assert_eq!(encoded(&GamePacket::CloseForms), "b602");
    for (payload, expected) in [
        (
            &[7, 1, 2, b'1', b'\n', 0][..],
            FormAnswer::Submitted("1\n".to_owned()),
        ),
        (&[7, 0, 1, 0], FormAnswer::Closed),
        (&[7, 0, 0], FormAnswer::Closed),
        (&[7, 0, 1, 1], FormAnswer::Busy),
    ] {
        let response = FormResponse {
            id: 7,
            answer: expected,
        };
        assert_eq!(answer(payload), Ok(GamePacket::FormResponse(response)));
    }
}

#[test]
fn form_answers_have_limits() {
    assert_eq!(
        answer(&[7, 0, 1, 2]),
        Err(ProtocolError::UnknownFormCancelReason(2))
    );
    let mut payload = vec![7, 1, 0x81, 0x50];
    payload.resize(payload.len() + MAX_FORM_RESPONSE_BYTES + 1, b' ');
    payload.push(0);
    assert!(answer(&payload).is_err());
    assert!(answer(&[7, 1, 5, b'1']).is_err());
    assert!(answer(&[7, 0, 0, 0]).is_err());
}

#[test]
fn a_latency_answer_is_decoded() {
    let packet = GamePacket::NetworkStackLatency(NetworkStackLatency {
        timestamp: 300,
        needs_response: false,
    });
    let mut out = BytesMut::new();
    assert_eq!(packet.encode(&mut out), Ok(()));
    assert_eq!(GamePacket::decode(&out), Ok(packet));
}
