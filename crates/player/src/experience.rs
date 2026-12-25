use xo_protocol::{ATTRIBUTE_EXPERIENCE, ATTRIBUTE_EXPERIENCE_LEVEL, Attribute};

pub const HIGHEST_LEVEL: u16 = 24_791;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Experience {
    pub level: u16,
    pub progress: f32,
}

impl Experience {
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss
    )]
    pub fn plus(self, points: u32) -> Self {
        let Self {
            mut level,
            progress,
        } = self.bounded();
        let started = (progress * points_to_pass(level) as f32).round() as u64;
        let mut points = started + u64::from(points);
        while level < HIGHEST_LEVEL && points >= u64::from(points_to_pass(level)) {
            points -= u64::from(points_to_pass(level));
            level += 1;
        }
        let progress = if level < HIGHEST_LEVEL {
            points as f32 / points_to_pass(level) as f32
        } else {
            0.0
        };
        Self { level, progress }
    }

    pub(crate) fn bounded(self) -> Self {
        Self {
            level: self.level.min(HIGHEST_LEVEL),
            ..self.shown()
        }
    }

    pub(crate) fn shown(self) -> Self {
        let progress = if self.progress.is_finite() {
            self.progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self { progress, ..self }
    }

    pub(crate) fn attributes(self) -> [Attribute; 2] {
        let bar = |name: &str, value, max| Attribute {
            name: name.to_owned(),
            min: 0.0,
            max,
            value,
            default_min: 0.0,
            default_max: max,
            default: 0.0,
        };
        [
            bar(
                ATTRIBUTE_EXPERIENCE_LEVEL,
                f32::from(self.level),
                f32::from(HIGHEST_LEVEL),
            ),
            bar(ATTRIBUTE_EXPERIENCE, self.progress, 1.0),
        ]
    }
}

fn points_to_pass(level: u16) -> u32 {
    let level = u32::from(level);
    match level {
        0..=15 => 2 * level + 7,
        16..=30 => 5 * level - 38,
        _ => 9 * level - 158,
    }
}
