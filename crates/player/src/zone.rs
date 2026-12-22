use xo_world::column_position;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Zone {
    min: [i32; 3],
    max: [i32; 3],
}

impl Zone {
    #[must_use]
    pub fn between(one: [i32; 3], other: [i32; 3]) -> Self {
        Self {
            min: std::array::from_fn(|axis| one[axis].min(other[axis])),
            max: std::array::from_fn(|axis| one[axis].max(other[axis])),
        }
    }

    #[must_use]
    pub fn min(&self) -> [i32; 3] {
        self.min
    }

    #[must_use]
    pub fn max(&self) -> [i32; 3] {
        self.max
    }

    #[must_use]
    pub fn contains(&self, position: [i32; 3]) -> bool {
        (0..3).all(|axis| (self.min[axis]..=self.max[axis]).contains(&position[axis]))
    }

    #[must_use]
    pub fn contains_point(&self, point: [f32; 3]) -> bool {
        self.contains(point.map(|value| value.floor() as i32))
    }

    #[must_use]
    pub fn touches(&self, positions: &[[i32; 3]]) -> bool {
        positions.iter().any(|position| self.contains(*position))
    }

    #[must_use]
    pub fn volume(&self) -> u64 {
        let side = |axis: usize| u64::from(self.max[axis].abs_diff(self.min[axis])) + 1;
        side(0).saturating_mul(side(1)).saturating_mul(side(2))
    }

    pub fn blocks(&self) -> impl Iterator<Item = [i32; 3]> + use<> {
        let Self { min, max } = *self;
        (min[0]..=max[0]).flat_map(move |x| {
            (min[2]..=max[2]).flat_map(move |z| (min[1]..=max[1]).map(move |y| [x, y, z]))
        })
    }

    pub fn columns(&self) -> impl Iterator<Item = [i32; 2]> + use<> {
        let [first_x, first_z] = column_position(self.min);
        let [last_x, last_z] = column_position(self.max);
        (first_x..=last_x).flat_map(move |x| (first_z..=last_z).map(move |z| [x, z]))
    }

    #[must_use]
    pub fn column_count(&self) -> u64 {
        let [first_x, first_z] = column_position(self.min);
        let [last_x, last_z] = column_position(self.max);
        (u64::from(last_x.abs_diff(first_x)) + 1) * (u64::from(last_z.abs_diff(first_z)) + 1)
    }
}
