const DIAGONAL: f64 = 1.0;
const STRAIGHT: f64 = 1.4;
const DIRECTIONS: [[f64; 2]; 8] = [
    [DIAGONAL, DIAGONAL],
    [DIAGONAL, -DIAGONAL],
    [-DIAGONAL, DIAGONAL],
    [-DIAGONAL, -DIAGONAL],
    [STRAIGHT, 0.0],
    [-STRAIGHT, 0.0],
    [0.0, STRAIGHT],
    [0.0, -STRAIGHT],
];
const MAX_SHIFT: u64 = 1 << 20;

#[derive(Clone, Copy)]
pub(crate) struct Noise {
    pub(crate) layer: u64,
    pub(crate) size: i64,
    pub(crate) octaves: u32,
}

impl Noise {
    pub(crate) fn at(self, seed: u64, [x, z]: [i64; 2]) -> f64 {
        let mut total = 0.0;
        let mut strength = 1.0;
        let mut strengths = 0.0;
        for octave in 0..self.octaves {
            let layer = scramble(seed, self.layer << 8 | u64::from(octave), [0, 0]);
            let size = (self.size >> octave).max(1);
            total += strength * smooth_gradients(layer, size, [x, z]);
            strengths += strength;
            strength /= 2.0;
        }
        total / strengths
    }
}

pub(crate) fn scramble(seed: u64, layer: u64, [x, z]: [i64; 2]) -> u64 {
    let mut mixed = seed;
    for part in [layer, x.cast_unsigned(), z.cast_unsigned()] {
        mixed = (mixed ^ part).wrapping_add(0x9e37_79b9_7f4a_7c15);
        mixed = (mixed ^ mixed >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ mixed >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^= mixed >> 31;
    }
    mixed
}

pub(crate) fn ease(part: f64) -> f64 {
    let part = part.clamp(0.0, 1.0);
    part * part * part * (part * (part * 6.0 - 15.0) + 10.0)
}

fn smooth_gradients(layer: u64, size: i64, [x, z]: [i64; 2]) -> f64 {
    let x = x + (layer % MAX_SHIFT) as i64;
    let z = z + ((layer >> 32) % MAX_SHIFT) as i64;
    let cell = [x.div_euclid(size), z.div_euclid(size)];
    let inside = [x, z].map(|axis| axis.rem_euclid(size) as f64 / size as f64);
    let corner = |dx: i64, dz: i64| {
        let picked = scramble(layer, 0, [cell[0] + dx, cell[1] + dz]) >> 61;
        let [slope_x, slope_z] = DIRECTIONS[picked as usize];
        slope_x * (inside[0] - dx as f64) + slope_z * (inside[1] - dz as f64)
    };
    let [across, along] = inside.map(ease);
    let near = blend(corner(0, 0), corner(1, 0), across);
    let far = blend(corner(0, 1), corner(1, 1), across);
    blend(near, far, along)
}

fn blend(from: f64, to: f64, part: f64) -> f64 {
    from + (to - from) * part
}
