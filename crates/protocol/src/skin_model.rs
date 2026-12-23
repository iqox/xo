use serde_json::{Value, json};

const TEXTURE_SIDE: u32 = 64;
const SLEEVE: f32 = 0.25;
const HAT: f32 = 0.5;

type Point = [f32; 3];

struct Cube {
    origin: Point,
    size: Point,
    texture: [u32; 2],
    inflate: f32,
}

struct Bone(&'static str, Option<&'static str>, Point, Option<Cube>);

pub(crate) fn skin_model(identifier: &str, slim_arms: bool) -> Vec<u8> {
    let bones: Vec<Value> = bones(slim_arms).iter().map(bone).collect();
    let model = json!({
        "format_version": "1.12.0",
        "minecraft:geometry": [{
            "description": {
                "identifier": identifier,
                "texture_width": TEXTURE_SIDE,
                "texture_height": TEXTURE_SIDE,
                "visible_bounds_width": 1,
                "visible_bounds_height": 2,
                "visible_bounds_offset": [0, 1, 0],
            },
            "bones": bones,
        }],
    });
    model.to_string().into_bytes()
}

fn bone(Bone(name, parent, pivot, cube): &Bone) -> Value {
    let mut bone = json!({ "name": name, "pivot": pivot });
    if let Some(parent) = parent {
        bone["parent"] = json!(parent);
    }
    if let Some(cube) = cube {
        bone["cubes"] = json!([{
            "origin": cube.origin,
            "size": cube.size,
            "uv": cube.texture,
            "inflate": cube.inflate,
        }]);
    }
    bone
}

fn bones(slim_arms: bool) -> Vec<Bone> {
    let (arm_width, drop) = if slim_arms { (3.0, 0.5) } else { (4.0, 0.0) };
    let shoulder = 22.0 - drop;
    let hand = 15.0 - drop;
    let cube = |origin, size, texture, inflate| {
        Some(Cube {
            origin,
            size,
            texture,
            inflate,
        })
    };
    let head = |texture, inflate| cube([-4.0, 24.0, -4.0], [8.0, 8.0, 8.0], texture, inflate);
    let chest = |texture, inflate| cube([-4.0, 12.0, -2.0], [8.0, 12.0, 4.0], texture, inflate);
    let arm = |x, texture, inflate| {
        let origin = [x, 12.0 - drop, -2.0];
        cube(origin, [arm_width, 12.0, 4.0], texture, inflate)
    };
    let leg = |x, texture, inflate| cube([x, 0.0, -2.0], [4.0, 12.0, 4.0], texture, inflate);
    let (left, right) = (4.0, -4.0 - arm_width);
    let (body, root) = (Some("body"), Some("root"));
    let neck = [0.0, 24.0, 0.0];
    let (left_arm, right_arm) = ([5.0, shoulder, 0.0], [-5.0, shoulder, 0.0]);
    let (left_leg, right_leg) = ([1.9, 12.0, 0.0], [-1.9, 12.0, 0.0]);
    vec![
        Bone("root", None, [0.0; 3], None),
        Bone("waist", root, [0.0, 12.0, 0.0], None),
        Bone("body", Some("waist"), neck, chest([16, 16], 0.0)),
        Bone("jacket", body, neck, chest([16, 32], SLEEVE)),
        Bone("cape", body, [0.0, 24.0, 3.0], None),
        Bone("head", body, neck, head([0, 0], 0.0)),
        Bone("hat", Some("head"), neck, head([32, 0], HAT)),
        Bone("leftArm", body, left_arm, arm(left, [32, 48], 0.0)),
        Bone(
            "leftSleeve",
            Some("leftArm"),
            left_arm,
            arm(left, [48, 48], SLEEVE),
        ),
        Bone("leftItem", Some("leftArm"), [6.0, hand, 1.0], None),
        Bone("rightArm", body, right_arm, arm(right, [40, 16], 0.0)),
        Bone(
            "rightSleeve",
            Some("rightArm"),
            right_arm,
            arm(right, [40, 32], SLEEVE),
        ),
        Bone("rightItem", Some("rightArm"), [-6.0, hand, 1.0], None),
        Bone("leftLeg", root, left_leg, leg(-0.1, [16, 48], 0.0)),
        Bone(
            "leftPants",
            Some("leftLeg"),
            left_leg,
            leg(-0.1, [0, 48], SLEEVE),
        ),
        Bone("rightLeg", root, right_leg, leg(-3.9, [0, 16], 0.0)),
        Bone(
            "rightPants",
            Some("rightLeg"),
            right_leg,
            leg(-3.9, [0, 32], SLEEVE),
        ),
    ]
}
