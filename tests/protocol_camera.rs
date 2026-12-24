use bytes::BytesMut;
use xo_protocol::{
    CameraFade, CameraFieldOfView, CameraInstruction, CameraPreset, CameraSet, CameraShake,
    CameraSpline, CameraSplinePoint, CameraTarget, Easing, GamePacket, INPUT_LOCK_CAMERA,
    INPUT_LOCK_MOVEMENT, INPUT_LOCK_RIGHT, MAX_SPLINE_POINTS, ProtocolError, ShakeKind,
};

fn encoded(packet: &GamePacket) -> Result<String, ProtocolError> {
    let mut out = BytesMut::new();
    packet.encode(&mut out)?;
    Ok(out.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn instruction(instruction: CameraInstruction) -> Result<String, ProtocolError> {
    encoded(&GamePacket::CameraInstruction(Box::new(instruction)))
}

fn spline(is_curved: bool, count: usize) -> CameraInstruction {
    let point = |index: usize| {
        let place = index as f32;
        CameraSplinePoint {
            position: [place, 1.0, 2.0],
            rotation: [place, 90.0, 0.0],
            progress: place / 4.0,
            seconds: place,
            easing: Easing::Spring,
        }
    };
    CameraInstruction {
        spline: Some(CameraSpline {
            is_curved,
            seconds: 4.0,
            points: (0..count).map(point).collect(),
        }),
        ..CameraInstruction::default()
    }
}

#[test]
fn camera_presets_match_gophertunnel() {
    static PRESETS: [CameraPreset; 2] = [
        CameraPreset {
            name: "minecraft:free",
            position: Some([1.0, 2.0, 3.0]),
            rotation: Some([4.0, 5.0]),
        },
        CameraPreset {
            name: "minecraft:first_person",
            position: None,
            rotation: None,
        },
    ];
    let expected = concat!(
        "c601020e6d696e6563726166743a6672656500010000803f0100000040010000404001000080",
        "40010000a0400000000000000000000000000000000000166d696e6563726166743a66697273",
        "745f706572736f6e0000000000000000000000000000000000000000000000",
    );
    let presets = GamePacket::CameraPresets(&PRESETS);
    assert_eq!(encoded(&presets).as_deref(), Ok(expected));
}

#[test]
fn camera_instructions_match_gophertunnel() {
    let none = CameraInstruction::default;
    let set = CameraSet {
        preset: 3,
        ease: Some((Easing::InOutSine, 1.5)),
        position: Some([1.0, 2.0, 3.0]),
        rotation: Some([4.0, 5.0]),
        facing: Some([6.0, 7.0, 8.0]),
        view_offset: Some([9.0, 10.0]),
        entity_offset: Some([11.0, 12.0, 13.0]),
        is_default: Some(false),
        ignores_starting_values: true,
    };
    let fade = CameraFade {
        times: Some([1.0, 2.0, 3.0]),
        colour: Some([1.0, 0.0, 0.2]),
    };
    let target = CameraTarget {
        centre_offset: Some([1.0, 2.0, 3.0]),
        unique_id: 300,
    };
    let view = CameraFieldOfView {
        degrees: 40.0,
        seconds: 2.0,
        easing: Easing::OutCubic,
        clears: false,
    };
    let cases = [
        (none(), "ac02000000000000000000"),
        (
            CameraInstruction {
                clear: Some(true),
                ..none()
            },
            "ac0200010100000000000000",
        ),
        (
            CameraInstruction {
                set: Some(set),
                ..none()
            },
            concat!(
                "ac02010300000001100000c03f010000803f000000400000404001000080400000a040010000",
                "c0400000e0400000004101000010410000204101000030410000404100005041010001000000",
                "0000000000",
            ),
        ),
        (
            CameraInstruction {
                fade: Some(fade),
                ..none()
            },
            "ac02000001010000803f0000004000004040010000803f00000000cdcc4c3e000000000000",
        ),
        (
            CameraInstruction {
                target: Some(target),
                remove_target: Some(true),
                attach_to: Some(300),
                detach: Some(true),
                ..none()
            },
            concat!(
                "ac0200000001010000803f00000040000040402c0100000000000001010000012c0100000000",
                "00000101",
            ),
        ),
        (
            CameraInstruction {
                field_of_view: Some(view),
                ..none()
            },
            "ac020000000000010000204200000040096f75745f637562696300000000",
        ),
        (
            spline(true, 4),
            concat!(
                "ac0200000000000001000080400004000000000000803f000000400000803f0000803f000000",
                "40000000400000803f00000040000040400000803f0000004004000000000000000006737072",
                "696e670000803e0000803f06737072696e670000003f0000004006737072696e670000403f00",
                "00404006737072696e6704000000000000b442000000000000000006737072696e670000803f",
                "0000b442000000000000803f06737072696e67000000400000b4420000000000000040067370",
                "72696e67000040400000b442000000000000404006737072696e6700000000",
            ),
        ),
    ];
    for (case, expected) in cases {
        assert_eq!(instruction(case).as_deref(), Ok(expected));
    }
}

#[test]
fn a_spline_that_would_crash_the_client_is_refused() {
    for (is_curved, count) in [
        (true, 3),
        (false, 2),
        (false, 0),
        (true, MAX_SPLINE_POINTS + 1),
    ] {
        let refused = Err(ProtocolError::InvalidSpline(count));
        assert_eq!(instruction(spline(is_curved, count)), refused);
    }
    assert!(instruction(spline(false, 3)).is_ok());
}

#[test]
fn shakes_and_input_locks_match_gophertunnel() {
    let shake = CameraShake::Add {
        intensity: 0.5,
        seconds: 2.0,
        kind: ShakeKind::Rotational,
    };
    let locks = INPUT_LOCK_CAMERA | INPUT_LOCK_MOVEMENT | INPUT_LOCK_RIGHT;
    for (packet, expected) in [
        (GamePacket::CameraShake(shake), "9f010000003f000000400100"),
        (
            GamePacket::CameraShake(CameraShake::Stop),
            "9f0100000000000000000001",
        ),
        (GamePacket::InputLocks(locks), "c4018620"),
    ] {
        assert_eq!(encoded(&packet).as_deref(), Ok(expected));
    }
}

#[test]
fn easings_have_the_order_and_the_names_of_the_game() {
    for (easing, number, name) in [
        (Easing::Linear, 0, "linear"),
        (Easing::OutCubic, 6, "out_cubic"),
        (Easing::InOutSine, 16, "in_out_sine"),
        (Easing::InBounce, 23, "in_bounce"),
        (Easing::InOutElastic, 31, "in_out_elastic"),
    ] {
        assert_eq!((easing.to_wire(), easing.name()), (number, name));
    }
}
