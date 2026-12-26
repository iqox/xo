use crate::dropped_item::Terrain;

const FEET: f32 = 0.05;

const LIFT_TICKS_ON_FLOOR: u8 = 40;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fall {
    highest: f32,
    distance: f32,
    lift: Option<Lift>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Lift {
    height: f32,
    ticks_on_floor: u8,
}

impl Fall {
    pub(crate) fn from(height: f32) -> Self {
        Self {
            highest: height,
            distance: 0.0,
            lift: None,
        }
    }

    pub(crate) fn lifted_from(height: f32) -> Self {
        let lift = Lift {
            height,
            ticks_on_floor: LIFT_TICKS_ON_FLOOR,
        };
        Self {
            lift: Some(lift),
            ..Self::from(height)
        }
    }

    pub(crate) fn stand(&mut self, height: f32) {
        let lift = self.lift.and_then(|lift| {
            Some(Lift {
                ticks_on_floor: lift.ticks_on_floor.checked_sub(1)?,
                ..lift
            })
        });
        *self = Self {
            lift,
            ..Self::from(height)
        };
    }

    pub(crate) fn harmful_distance(self) -> f32 {
        let height = self.highest - self.distance;
        self.lift.map_or(self.distance, |lift| {
            self.distance.min((lift.height - height).max(0.0))
        })
    }

    pub(crate) fn distance(self) -> f32 {
        self.distance
    }

    pub(crate) fn pass(&mut self, height: f32) {
        self.highest = self.highest.max(height);
        self.distance = self.highest - height;
    }
}

pub(crate) fn is_held(terrain: &Terrain<'_>, position: [f32; 3]) -> bool {
    terrain.submerges(position)
        || terrain.name_at(position).is_some_and(|name| {
            matches!(
                name,
                "minecraft:lava"
                    | "minecraft:flowing_lava"
                    | "minecraft:ladder"
                    | "minecraft:vine"
                    | "minecraft:weeping_vines"
                    | "minecraft:twisting_vines"
                    | "minecraft:cave_vines"
                    | "minecraft:cave_vines_body_with_berries"
                    | "minecraft:cave_vines_head_with_berries"
                    | "minecraft:scaffolding"
                    | "minecraft:web"
                    | "minecraft:powder_snow"
            )
        })
}

pub(crate) fn softness(terrain: &Terrain<'_>, [x, y, z]: [f32; 3], is_sneaking: bool) -> f32 {
    match terrain.name_at([x, y - FEET, z]) {
        Some("minecraft:hay_block" | "minecraft:honey_block") => 0.2,
        Some("minecraft:slime") if !is_sneaking => 0.0,
        Some("minecraft:bed") => 0.5,
        _ => 1.0,
    }
}
