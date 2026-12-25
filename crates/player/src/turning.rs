use xo_nbt::NbtTag;

use crate::structure::{Mirror, States};

const NAMES: [&str; 4] = ["north", "east", "south", "west"];
const FACES: [i32; 4] = [2, 5, 3, 4];
const QUARTERS: [i32; 4] = [2, 3, 0, 1];
const STAIRS: [i32; 4] = [3, 0, 2, 1];
const CORALS: [i32; 4] = [2, 1, 3, 0];
const VINES: [i32; 4] = [4, 8, 1, 2];
const LICHENS: [i32; 4] = [16, 32, 4, 8];
const SLOPES: [i32; 4] = [4, 2, 5, 3];
const CURVES: [i32; 4] = [9, 6, 7, 8];
const MUSHROOM_SIDES: [i32; 4] = [2, 6, 8, 4];
const MUSHROOM_CORNERS: [i32; 4] = [3, 9, 7, 1];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Turning {
    pub(crate) mirror: Option<Mirror>,
    pub(crate) quarters: u8,
}

impl Turning {
    fn side(self, side: usize) -> usize {
        let mirrored = match self.mirror {
            None => side,
            Some(Mirror::EastWest) => (4 - side) % 4,
            Some(Mirror::NorthSouth) => (6 - side) % 4,
        };
        (mirrored + usize::from(self.quarters)) % 4
    }

    fn corner(self, corner: usize) -> usize {
        let (one, other) = (self.side(corner), self.side((corner + 1) % 4));
        if (one + 1) % 4 == other { one } else { other }
    }

    fn swaps_axes(self) -> bool {
        self.quarters % 2 == 1
    }

    pub(crate) fn size(self, [width, height, length]: [i32; 3]) -> [i32; 3] {
        if self.swaps_axes() {
            [length, height, width]
        } else {
            [width, height, length]
        }
    }

    pub(crate) fn position(self, [x, y, z]: [i32; 3], [width, _, length]: [i32; 3]) -> [i32; 3] {
        let (x, z) = match self.mirror {
            None => (x, z),
            Some(Mirror::EastWest) => ((width - 1).saturating_sub(x), z),
            Some(Mirror::NorthSouth) => (x, (length - 1).saturating_sub(z)),
        };
        match self.quarters % 4 {
            1 => [(length - 1).saturating_sub(z), y, x],
            2 => [
                (width - 1).saturating_sub(x),
                y,
                (length - 1).saturating_sub(z),
            ],
            3 => [z, y, (width - 1).saturating_sub(x)],
            _ => [x, y, z],
        }
    }

    pub(crate) fn angle(self, angle: f32) -> f32 {
        let mirrored = match self.mirror {
            None => angle,
            Some(Mirror::EastWest) => -angle,
            Some(Mirror::NorthSouth) => 180.0 - angle,
        };
        (mirrored + 90.0 * f32::from(self.quarters)).rem_euclid(360.0)
    }

    pub(crate) fn face(self, face: i8) -> i8 {
        i8::try_from(self.coded(i32::from(face), FACES)).unwrap_or(face)
    }

    fn sixteenth(self, turn: i32) -> i32 {
        let mirrored = match self.mirror {
            None => turn,
            Some(Mirror::EastWest) => -turn,
            Some(Mirror::NorthSouth) => 8 - turn,
        };
        (mirrored + 4 * i32::from(self.quarters)).rem_euclid(16)
    }

    fn coded(self, value: i32, codes: [i32; 4]) -> i32 {
        let side = codes.iter().position(|code| *code == value);
        side.map_or(value, |side| codes[self.side(side)])
    }

    fn bits(self, value: i32, codes: [i32; 4]) -> i32 {
        let kept = value & !codes.iter().sum::<i32>();
        let sides = (0..4).filter(|side| value & codes[*side] != 0);
        sides.fold(kept, |bits, side| bits | codes[self.side(side)])
    }

    fn cornered(self, value: i32, sides: [i32; 4], corners: [i32; 4]) -> i32 {
        let corner = corners.iter().position(|code| *code == value);
        corner.map_or_else(
            || self.coded(value, sides),
            |corner| corners[self.corner(corner)],
        )
    }

    fn word(self, word: &str) -> String {
        let side = NAMES.iter().position(|name| *name == word);
        side.map_or(word, |side| NAMES[self.side(side)]).to_owned()
    }

    fn words(self, text: &str) -> String {
        let turned = match text {
            "x" if self.swaps_axes() => "z",
            "z" if self.swaps_axes() => "x",
            "up_north_south" if self.swaps_axes() => "up_east_west",
            "up_east_west" if self.swaps_axes() => "up_north_south",
            "down_north_south" if self.swaps_axes() => "down_east_west",
            "down_east_west" if self.swaps_axes() => "down_north_south",
            _ if text.ends_with("_north_south") || text.ends_with("_east_west") => text,
            "inner_left" if self.mirror.is_some() => "inner_right",
            "inner_right" if self.mirror.is_some() => "inner_left",
            "outer_left" if self.mirror.is_some() => "outer_right",
            "outer_right" if self.mirror.is_some() => "outer_left",
            _ => {
                let words: Vec<String> = text.split('_').map(|word| self.word(word)).collect();
                return words.join("_");
            }
        };
        turned.to_owned()
    }
}

pub(crate) fn turned_states(name: &str, states: &States, turning: Turning) -> States {
    let turned = states.iter().map(|(key, value)| {
        let is_sided = NAMES.iter().any(|side| key.ends_with(side));
        let new_key = match key.rsplit_once('_') {
            Some((start, side)) if is_sided => format!("{start}_{}", turning.word(side)),
            _ => key.clone(),
        };
        let new_value = match value {
            NbtTag::String(text) if is_directional(key) => NbtTag::String(turning.words(text)),
            NbtTag::Int(number) => NbtTag::Int(turned_number(name, key, *number, turning)),
            NbtTag::Byte(hinge) if key == "door_hinge_bit" && turning.mirror.is_some() => {
                NbtTag::Byte(i8::from(*hinge == 0))
            }
            _ => value.clone(),
        };
        (new_key, new_value)
    });
    turned.collect()
}

fn is_directional(key: &str) -> bool {
    let words = ["direction", "axis", "block_face", "corner", "orientation"];
    words.iter().any(|word| key.ends_with(word))
}

fn turned_number(name: &str, key: &str, number: i32, turning: Turning) -> i32 {
    match key {
        "facing_direction" => turning.coded(number, FACES),
        "weirdo_direction" => turning.coded(number, STAIRS),
        "direction" if name.ends_with("trapdoor") => turning.coded(number, STAIRS),
        "direction" => turning.coded(number, QUARTERS),
        "coral_direction" => turning.coded(number, CORALS),
        "coral_fan_direction" if matches!(number, 0 | 1) && turning.swaps_axes() => 1 - number,
        "ground_sign_direction" => turning.sixteenth(number),
        "vine_direction_bits" => turning.bits(number, VINES),
        "multi_face_direction_bits" => turning.bits(number, LICHENS),
        "rail_direction" if matches!(number, 0 | 1) && turning.swaps_axes() => 1 - number,
        "rail_direction" => turning.cornered(number, SLOPES, CURVES),
        "huge_mushroom_bits" => turning.cornered(number, MUSHROOM_SIDES, MUSHROOM_CORNERS),
        _ => number,
    }
}
