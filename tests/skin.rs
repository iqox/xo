use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use xo_protocol::{ProtocolError, Skin};

fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

const MODEL_NAME: &[u8] = br#"{"geometry":{"default":"geometry.x"}}"#;
const MODEL: &[u8] = b"{\"a\": \"\\\" /\x2f text\", /\x2a note */ \"b\": 1} /\x2f end";

fn client_data() -> Value {
    json!({
        "SkinId": "skin-id",
        "SkinResourcePatch": b64(MODEL_NAME),
        "SkinImageWidth": 2,
        "SkinImageHeight": 1,
        "SkinData": b64(&[1, 2, 3, 4, 5, 6, 7, 8]),
        "AnimatedImageData": [{
            "Image": b64(&[9, 10, 11, 12]),
            "ImageWidth": 1,
            "ImageHeight": 1,
            "Type": 1,
            "Frames": 2.0,
            "AnimationExpression": 1
        }],
        "CapeImageWidth": 1,
        "CapeImageHeight": 1,
        "CapeData": b64(&[13, 14, 15, 16]),
        "SkinGeometryData": b64(MODEL),
        "SkinGeometryDataEngineVersion": b64(b"1.26.70"),
        "SkinAnimationData": b64(b"anim"),
        "CapeId": "cape-id",
        "ArmSize": "slim",
        "SkinColor": "#102030",
        "PersonaPieces": [{
            "PieceId": "piece",
            "PieceType": "persona_hair",
            "PackId": "11111111-2222-3333-4444-555555555555",
            "IsDefault": true,
            "ProductId": "product"
        }],
        "PieceTintColors": [{
            "PieceType": "persona_hand",
            "Colors": ["#04010203", "#08050607", "#0c090a0b", "not-a-colour"]
        }],
        "PremiumSkin": true,
        "PersonaSkin": false,
        "CapeOnClassicSkin": true,
        "DeviceOS": 7,
        "GameVersion": "1.26.70"
    })
}

fn parse(value: &Value) -> Result<Skin, ProtocolError> {
    Skin::from_client_data(value.to_string().as_bytes())
}

#[test]
fn reads_the_skin_from_client_data() {
    let Ok(skin) = parse(&client_data()) else {
        unreachable!("the skin must parse");
    };
    assert_eq!(skin.skin_id, "skin-id");
    assert_eq!(skin.full_id, "skin-id");
    assert_eq!(skin.resource_patch, MODEL_NAME);
    assert_eq!((skin.image.width, skin.image.height), (2, 1));
    assert_eq!(skin.image.data, vec![1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(skin.animations.len(), 1);
    assert_eq!(skin.animations[0].image.data, vec![9, 10, 11, 12]);
    assert!((skin.animations[0].frame_count - 2.0).abs() < f32::EPSILON);
    assert_eq!(skin.cape.data, vec![13, 14, 15, 16]);
    assert_eq!(skin.geometry, MODEL);
    assert!(skin.slim_arms);
    assert_eq!(skin.colour, [0x10, 0x20, 0x30, 0xff]);
    assert_eq!(skin.persona_pieces[0].piece_type, 14);
    assert_eq!(skin.persona_pieces[0].pack_id[0], 0x11);
    assert_eq!(
        skin.piece_tints[0].colours,
        [[1, 2, 3, 4], [5, 6, 7, 8], [9, 10, 11, 12], [0, 0, 0, 0]]
    );
    assert!(skin.premium && !skin.persona && skin.cape_on_classic);
}

#[test]
fn accepts_a_skin_without_cape_or_extras() {
    let mut data = client_data();
    for field in [
        "CapeImageWidth",
        "CapeImageHeight",
        "CapeData",
        "AnimatedImageData",
        "PersonaPieces",
        "PieceTintColors",
        "SkinGeometryData",
    ] {
        data.as_object_mut().map(|object| object.remove(field));
    }
    let Ok(skin) = parse(&data) else {
        unreachable!("a plain skin must parse");
    };
    assert!(skin.cape.data.is_empty() && skin.animations.is_empty());
}

#[test]
fn rejects_skins_that_lie_about_their_size() {
    let cases: Vec<(&str, Value)> = vec![
        ("SkinImageWidth", json!(3)),
        ("SkinImageWidth", json!(1024)),
        ("SkinImageWidth", json!(-1)),
        ("SkinData", json!("not base64!")),
        ("SkinData", json!("")),
        ("SkinResourcePatch", json!(b64(b"{}"))),
        ("SkinResourcePatch", json!(b64(b"broken"))),
        ("SkinGeometryData", json!(b64(b"{\"a\": /\x2a 1}"))),
        ("SkinGeometryData", json!(b64(&[b'['; 5_000]))),
        ("CapeImageWidth", json!(2)),
        (
            "AnimatedImageData",
            json!([{"Image": b64(&[1]), "ImageWidth": 1, "ImageHeight": 1, "Type": 1, "Frames": 1.0}]),
        ),
        (
            "AnimatedImageData",
            json!([{"Image": b64(&[1, 2, 3, 4]), "ImageWidth": 1, "ImageHeight": 1, "Type": 7, "Frames": 1.0}]),
        ),
        (
            "AnimatedImageData",
            json!([{"Image": b64(&[1, 2, 3, 4]), "ImageWidth": 1, "ImageHeight": 1, "Type": 1, "Frames": -1.0}]),
        ),
        (
            "AnimatedImageData",
            json!(vec![client_data()["AnimatedImageData"][0].clone(); 65]),
        ),
        (
            "PersonaPieces",
            json!(vec![client_data()["PersonaPieces"][0].clone(); 65]),
        ),
    ];
    for (field, value) in cases {
        let mut data = client_data();
        data[field] = value;
        assert!(
            matches!(parse(&data), Err(ProtocolError::InvalidSkin(_))),
            "{field} must be rejected"
        );
    }
    assert!(matches!(
        Skin::from_client_data(b"{"),
        Err(ProtocolError::InvalidSkin(_))
    ));
}

#[test]
fn a_skin_can_be_made_from_its_pixels() {
    let make = |side, length, slim| Skin::from_pixels(side, side, vec![7; length], slim);
    let (Ok(wide), Ok(slim)) = (make(64, 16_384, false), make(64, 16_384, true)) else {
        unreachable!("the pixels are valid");
    };
    assert_eq!((wide.image.width, wide.image.data.len()), (64, 16_384));
    assert_ne!(wide.skin_id, slim.skin_id);
    let patch = String::from_utf8_lossy(&slim.resource_patch).into_owned();
    let patch: Value = serde_json::from_str(&patch).unwrap_or_default();
    assert_eq!(patch["geometry"]["default"], "geometry.humanoid.customSlim");
    for (skin, name, arm_width) in [
        (&wide, "geometry.humanoid.custom", 4.0),
        (&slim, "geometry.humanoid.customSlim", 3.0),
    ] {
        let model: Value = serde_json::from_slice(&skin.geometry).unwrap_or_default();
        let model = &model["minecraft:geometry"][0];
        assert_eq!(model["description"]["identifier"], name);
        let bones = model["bones"].as_array().cloned().unwrap_or_default();
        let named = |name: &str| bones.iter().find(|bone| bone["name"] == name);
        for bone in ["head", "hat", "body", "leftLeg", "rightLeg", "rightItem"] {
            assert!(named(bone).is_some(), "{bone}");
        }
        for arm in ["leftArm", "rightArm", "leftSleeve", "rightSleeve"] {
            let width = named(arm).map(|bone| bone["cubes"][0]["size"][0].clone());
            assert_eq!(width, Some(arm_width.into()), "{arm}");
        }
        for bone in &bones {
            let parent = bone["parent"].as_str();
            assert!(parent.is_none_or(|parent| named(parent).is_some()));
        }
    }
    let wrong = Err(ProtocolError::InvalidSkin("image size"));
    for (side, length) in [(64, 16_383), (63, 15_876), (0, 0), (512, 1_048_576)] {
        assert_eq!(make(side, length, false), wrong);
    }
}
