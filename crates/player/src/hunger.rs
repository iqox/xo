use xo_protocol::{ATTRIBUTE_EXHAUSTION, ATTRIBUTE_FOOD, ATTRIBUTE_SATURATION, Attribute};

pub const FULL_FOOD: u8 = 20;
pub const HIGHEST_EXHAUSTION: f32 = 40.0;

const FIRST_SATURATION: f32 = 5.0;
const MOST_SHOWN_EXHAUSTION: f32 = 5.0;
const TOO_HUNGRY_TO_SPRINT: u8 = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hunger {
    pub food: u8,
    pub saturation: f32,
    pub exhaustion: f32,
}

impl Default for Hunger {
    fn default() -> Self {
        Self {
            food: FULL_FOOD,
            saturation: FIRST_SATURATION,
            exhaustion: 0.0,
        }
    }
}

impl Hunger {
    pub(crate) fn bounded(self) -> Self {
        let food = self.food.min(FULL_FOOD);
        Self {
            food,
            saturation: within(self.saturation, f32::from(food)),
            exhaustion: within(self.exhaustion, HIGHEST_EXHAUSTION),
        }
    }

    pub(crate) const fn allows_sprinting(self) -> bool {
        self.food > TOO_HUNGRY_TO_SPRINT
    }

    pub(crate) fn food_attribute(self) -> Attribute {
        let most = f32::from(FULL_FOOD);
        attribute(ATTRIBUTE_FOOD, f32::from(self.food), most, most)
    }

    pub(crate) fn attributes(self) -> [Attribute; 3] {
        let most = f32::from(FULL_FOOD);
        let exhaustion = self.exhaustion.min(MOST_SHOWN_EXHAUSTION);
        [
            self.food_attribute(),
            attribute(ATTRIBUTE_SATURATION, self.saturation, most, most),
            attribute(ATTRIBUTE_EXHAUSTION, exhaustion, MOST_SHOWN_EXHAUSTION, 0.0),
        ]
    }
}

fn within(value: f32, most: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, most)
    } else {
        0.0
    }
}

fn attribute(name: &str, value: f32, max: f32, default: f32) -> Attribute {
    Attribute {
        name: name.to_owned(),
        min: 0.0,
        max,
        value,
        default_min: 0.0,
        default_max: max,
        default,
    }
}
