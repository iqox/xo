use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use xo_protocol::{ProtocolError, Skin};

fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

fn client_data() -> Value {
    json!({
        "SkinId": "skin-id",
        "SkinResourcePatch": b64(b"{}"),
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
        "SkinGeometryData": b64(b"geo"),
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
    assert_eq!(skin.resource_patch, b"{}");
    assert_eq!((skin.image.width, skin.image.height), (2, 1));
    assert_eq!(skin.image.data, vec![1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(skin.animations.len(), 1);
    assert_eq!(skin.animations[0].image.data, vec![9, 10, 11, 12]);
    assert!((skin.animations[0].frame_count - 2.0).abs() < f32::EPSILON);
    assert_eq!(skin.cape.data, vec![13, 14, 15, 16]);
    assert_eq!(skin.geometry, b"geo");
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
