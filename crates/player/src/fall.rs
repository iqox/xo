use crate::dropped_item::Terrain;

const SAFE_DISTANCE: f32 = 3.0;
const FEET: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fall {
    highest: f32,
    distance: f32,
}

impl Fall {
    pub(crate) fn from(height: f32) -> Self {
        Self {
            highest: height,
            distance: 0.0,
        }
    }

    pub(crate) fn distance(self) -> f32 {
        self.distance
    }

    pub(crate) fn pass(&mut self, height: f32) {
        self.highest = self.highest.max(height);
        self.distance = self.highest - height;
    }
}

pub(crate) fn damage(distance: f32, jump_level: f32) -> f32 {
    (distance - SAFE_DISTANCE - jump_level).ceil().max(0.0)
}

pub(crate) fn is_held(terrain: &Terrain<'_>, position: [f32; 3]) -> bool {
    terrain.submerges(position)
        || terrain.name_at(position).is_some_and(|name| {
            matches!(
                name,
                "minecraft:ladder"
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
