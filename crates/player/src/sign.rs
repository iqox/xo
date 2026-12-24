use std::collections::BTreeMap;

use xo_nbt::NbtTag;
use xo_protocol::{BlockPalette, CollisionShapes};

use crate::placement::{Direction, Placing, integer, retyped};
use crate::support::{Base, is_set};

pub const MAX_SIGN_CHARACTERS: usize = 256;

pub(crate) const ATTACHED: &str = "attached_bit";
pub(crate) const HANGING: &str = "hanging";
pub(crate) const FACING: &str = "facing_direction";
const GROUND_DIRECTION: &str = "ground_sign_direction";
const FACE_DOWN: u8 = 0;
const FACE_UP: u8 = 1;
const DIRECTIONS: f32 = 16.0;
const WALL_OFFSET: f32 = 0.4375;
const FRONT: &str = "FrontText";
const BACK: &str = "BackText";
const TEXT: &str = "Text";
const OWNER: &str = "TextOwner";
const WAXED: &str = "IsWaxed";
const SIDE_STYLE: [&str; 4] = [
    "SignTextColor",
    "IgnoreLighting",
    "HideGlowOutline",
    "PersistFormatting",
];
const OPAQUE_BLACK: i32 = -16_777_216;

pub(crate) fn is_hanging_sign(name: &str) -> bool {
    name.ends_with("hanging_sign")
}

pub(crate) fn is_sign(palette: &BlockPalette, block: u32) -> bool {
    palette
        .state(block)
        .is_some_and(|state| sign_id(&state.name).is_some())
}

fn sign_id(name: &str) -> Option<&'static str> {
    if is_hanging_sign(name) {
        Some("HangingSign")
    } else {
        (name.ends_with("standing_sign") || name.ends_with("wall_sign")).then_some("Sign")
    }
}

#[must_use]
pub fn sign_block(palette: &BlockPalette, item: &str, placing: &Placing) -> Option<u32> {
    let wood = match item.strip_prefix("minecraft:")?.strip_suffix("_sign")? {
        "oak" => String::new(),
        "dark_oak" => "darkoak_".to_owned(),
        wood => format!("{wood}_"),
    };
    let (kind, key, value) = match placing.face {
        FACE_DOWN => return None,
        FACE_UP => ("standing", GROUND_DIRECTION, ground_direction(placing.yaw)),
        face => ("wall", FACING, i32::from(face)),
    };
    let states = BTreeMap::from([(key.to_owned(), NbtTag::Int(value))]);
    palette.hash(&format!("minecraft:{wood}{kind}_sign"), &states)
}

#[allow(clippy::cast_possible_truncation)]
fn ground_direction(yaw: f32) -> i32 {
    ((yaw + 180.0) * DIRECTIONS / 360.0).round() as i32 & 15
}

pub(crate) fn hanging_sign(
    palette: &BlockPalette,
    shapes: &CollisionShapes,
    block: u32,
    placing: &Placing,
    neighbour: &dyn Fn(u8) -> Option<u32>,
) -> Option<u32> {
    let state = palette.state(block)?;
    let holds = |side: u8, facing: Direction| {
        let base = neighbour(side).and_then(|block| Base::of(palette, shapes, block));
        base.is_some_and(|base| holds_edges(&base, side, i32::from(facing.face())))
    };
    let towards = Direction::from_yaw(placing.yaw);
    let (is_hanging, is_attached, facing) = if placing.face == FACE_DOWN {
        let facing = towards.opposite();
        let is_attached = placing.sneaking || !holds(FACE_UP, facing);
        (true, is_attached, facing)
    } else {
        let side = Direction::from_face(placing.face).unwrap_or(towards.clockwise());
        let held = [side.opposite(), side]
            .into_iter()
            .find(|side| holds(side.face(), side.clockwise()))?;
        let facing = held.opposite().clockwise();
        let facing = if facing == towards {
            facing.opposite()
        } else {
            facing
        };
        (false, false, facing)
    };
    let ground = if is_attached {
        ground_direction(placing.yaw)
    } else {
        0
    };
    let mut states = state.states.clone();
    for (key, value) in [
        (HANGING, i32::from(is_hanging)),
        (ATTACHED, i32::from(is_attached)),
        (FACING, i32::from(facing.face())),
        (GROUND_DIRECTION, ground),
    ] {
        let state = states.get_mut(key)?;
        *state = retyped(state, value);
    }
    palette.hash(&state.name, &states)
}

pub(crate) fn holds_edges(base: &Base<'_>, side: u8, facing: i32) -> bool {
    let is_aligned = is_hanging_sign(base.name)
        && !is_set(base.states, ATTACHED)
        && (side == FACE_UP || !is_set(base.states, HANGING))
        && base
            .states
            .get(FACING)
            .and_then(integer)
            .is_some_and(|face| face / 2 == facing / 2);
    is_aligned || base.is_whole(side ^ 1)
}

#[allow(clippy::cast_precision_loss)]
pub(crate) fn faces_front(
    palette: &BlockPalette,
    block: u32,
    position: [i32; 3],
    feet: [f32; 3],
) -> Option<bool> {
    let state = palette.state(block)?;
    let angle = match state.states.get(GROUND_DIRECTION).and_then(integer) {
        Some(direction) if !is_hanging_sign(&state.name) || is_set(&state.states, ATTACHED) => {
            direction as f32 * 360.0 / DIRECTIONS
        }
        _ => match state.states.get(FACING).and_then(integer)? {
            3 => 0.0,
            4 => 90.0,
            5 => 270.0,
            _ => 180.0,
        },
    };
    let (sin, cos) = angle.to_radians().sin_cos();
    let front = [-sin, cos];
    let behind = if state.name.ends_with("wall_sign") {
        WALL_OFFSET
    } else {
        0.0
    };
    let away = [(0, 0), (1, 2)].map(|(index, axis)| {
        let center = position[axis] as f32 + 0.5 - front[index] * behind;
        (feet[axis] - center) * front[index]
    });
    Some(away[0] + away[1] >= 0.0)
}

pub(crate) fn new_sign_data(name: &str) -> Option<NbtTag> {
    let side = || side_with(BTreeMap::new(), String::new());
    let fields = [
        ("id", NbtTag::String(sign_id(name)?.to_owned())),
        (FRONT, side()),
        (BACK, side()),
        (WAXED, NbtTag::Byte(0)),
        ("LockedForEditingBy", NbtTag::Long(-1)),
    ];
    Some(NbtTag::Compound(
        fields.map(|(name, value)| (name.to_owned(), value)).into(),
    ))
}

fn side_with(mut fields: BTreeMap<String, NbtTag>, text: String) -> NbtTag {
    for (name, value) in SIDE_STYLE.into_iter().zip([
        NbtTag::Int(OPAQUE_BLACK),
        NbtTag::Byte(0),
        NbtTag::Byte(0),
        NbtTag::Byte(1),
    ]) {
        fields.entry(name.to_owned()).or_insert(value);
    }
    fields.insert(TEXT.to_owned(), NbtTag::String(text));
    fields.insert(OWNER.to_owned(), NbtTag::String(String::new()));
    NbtTag::Compound(fields)
}

pub(crate) fn is_waxed(data: &NbtTag) -> bool {
    data.get(WAXED).and_then(NbtTag::as_i8).unwrap_or(0) != 0
}

pub(crate) fn written_text(data: &NbtTag, is_front: bool) -> Option<String> {
    text_of(data.get(if is_front { FRONT } else { BACK })?)
}

pub(crate) fn shown_text(data: &NbtTag) -> Option<String> {
    let id = data.get("id").and_then(NbtTag::as_str);
    let is_sign = id.is_some_and(|id| matches!(id, "Sign" | "HangingSign"));
    text_of(data.get(FRONT).unwrap_or(data)).filter(|_| is_sign)
}

fn text_of(side: &NbtTag) -> Option<String> {
    let text: String = side
        .get(TEXT)?
        .as_str()?
        .trim_end_matches('\n')
        .chars()
        .filter(|letter| *letter == '\n' || !letter.is_control())
        .collect();
    (text.chars().count() <= MAX_SIGN_CHARACTERS).then_some(text)
}

pub(crate) fn with_text(data: &NbtTag, is_front: bool, text: String) -> Option<NbtTag> {
    let NbtTag::Compound(mut fields) = data.clone() else {
        return None;
    };
    if !fields.contains_key(FRONT) {
        let mut front = BTreeMap::new();
        let old = fields.remove(TEXT);
        let old = old.as_ref().and_then(NbtTag::as_str).unwrap_or_default();
        for name in SIDE_STYLE {
            front.extend(fields.remove_entry(name));
        }
        fields.insert(FRONT.to_owned(), side_with(front, old.to_owned()));
    }
    let name = if is_front { FRONT } else { BACK };
    let side = match fields.remove(name) {
        Some(NbtTag::Compound(side)) => side,
        _ => BTreeMap::new(),
    };
    let current = side.get(TEXT).and_then(NbtTag::as_str).unwrap_or_default();
    if current == text {
        return None;
    }
    fields.insert(name.to_owned(), side_with(side, text));
    Some(NbtTag::Compound(fields))
}
