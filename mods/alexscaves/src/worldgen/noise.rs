//! Simplex samplers for the fixed seeds in ACBiomeRarity and ACSimplexNoise.

use super::noise_tables::SURFACE_PERMUTATION;

const GRADIENTS: [[i8; 3]; 12] = [
    [1, 1, 0],
    [-1, 1, 0],
    [1, -1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [-1, 0, 1],
    [1, 0, -1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, -1, 1],
    [0, 1, -1],
    [0, -1, -1],
];

const NOISE_X: [u8; 256] = permutation(1234);
const NOISE_Z: [u8; 256] = permutation(4321);

const fn stafford_mix(mut n: u64) -> u64 {
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    n ^ (n >> 31)
}

const fn next_xoroshiro([low, high]: &mut [u64; 2]) -> u64 {
    let result = low.wrapping_add(*high).rotate_left(17).wrapping_add(*low);
    let mixed = *high ^ *low;
    *low = low.rotate_left(49) ^ mixed ^ (mixed << 21);
    *high = mixed.rotate_left(28);
    result
}

const fn permutation(seed: u64) -> [u8; 256] {
    let seed = seed ^ 0x6a09_e667_f3bc_c909;
    let mut random = [
        stafford_mix(seed),
        stafford_mix(seed.wrapping_add(0x9e37_79b9_7f4a_7c15)),
    ];
    // SimplexNoise draws three origin coordinates even when sampling without them.
    let _ = next_xoroshiro(&mut random);
    let _ = next_xoroshiro(&mut random);
    let _ = next_xoroshiro(&mut random);
    let mut permutation = [0; 256];
    let mut index = 0;
    while index < 256 {
        permutation[index] = index as u8;
        index += 1;
    }
    index = 0;
    while index < 256 {
        let bound = (256 - index) as u32;
        let threshold = bound.wrapping_neg() % bound;
        let mut product = (next_xoroshiro(&mut random) as u32 as u64) * bound as u64;
        while (product as u32) < threshold {
            product = (next_xoroshiro(&mut random) as u32 as u64) * bound as u64;
        }
        permutation.swap(index, index + (product >> 32) as usize);
        index += 1;
    }
    permutation
}

fn perm(table: &[u8; 256], coord: i32) -> i32 {
    i32::from(table[(coord & 255) as usize])
}

fn corner_2d(table: &[u8; 256], [i, j]: [i32; 2], [x, y]: [f64; 2]) -> f64 {
    let weight = 0.5 - x * x - y * y;
    if weight < 0.0 {
        return 0.0;
    }
    let [gx, gy, _] = GRADIENTS[(perm(table, i + perm(table, j)) % 12) as usize];
    let squared = weight * weight;
    squared * squared * (f64::from(gx) * x + f64::from(gy) * y)
}

fn simplex_2d(table: &[u8; 256], x: f64, y: f64) -> f64 {
    const SKEW: f64 = (1.732_050_807_568_877_2 - 1.0) * 0.5;
    const UNSKEW: f64 = (3.0 - 1.732_050_807_568_877_2) / 6.0;
    let skew = (x + y) * SKEW;
    let i = (x + skew).floor() as i32;
    let j = (y + skew).floor() as i32;
    let unskew = f64::from(i + j) * UNSKEW;
    let x = x - (f64::from(i) - unskew);
    let y = y - (f64::from(j) - unskew);
    let step_x = i32::from(x > y);
    let step_y = 1 - step_x;
    70.0 * (corner_2d(table, [i, j], [x, y])
        + corner_2d(
            table,
            [i + step_x, j + step_y],
            [
                x - f64::from(step_x) + UNSKEW,
                y - f64::from(step_y) + UNSKEW,
            ],
        )
        + corner_2d(
            table,
            [i + 1, j + 1],
            [x - 1.0 + 2.0 * UNSKEW, y - 1.0 + 2.0 * UNSKEW],
        ))
}

pub(super) fn spacing_noise(x: f64, z: f64) -> [f64; 2] {
    [simplex_2d(&NOISE_X, x, z), simplex_2d(&NOISE_Z, x, z)]
}

fn corner_3d([i, j, k]: [i32; 3], [x, y, z]: [f64; 3]) -> f64 {
    let weight = 0.6 - x * x - y * y - z * z;
    if weight < 0.0 {
        return 0.0;
    }
    let table = &SURFACE_PERMUTATION;
    let [gx, gy, gz] = GRADIENTS[(perm(table, i + perm(table, j + perm(table, k))) % 12) as usize];
    let squared = weight * weight;
    squared * squared * (f64::from(gx) * x + f64::from(gy) * y + f64::from(gz) * z)
}

fn simplex_3d(pos @ [x, y, z]: [f64; 3]) -> f64 {
    const UNSKEW: f64 = 1.0 / 6.0;
    let skew = (x + y + z) * (1.0 / 3.0);
    let cell = pos.map(|axis| (axis + skew).floor() as i32);
    let unskew = f64::from(cell[0] + cell[1] + cell[2]) * UNSKEW;
    let relative = std::array::from_fn(|axis| pos[axis] - (f64::from(cell[axis]) - unskew));
    let [x, y, z] = relative;
    // The 3-D simplex walks its axes in descending order, breaking ties X, Y, Z.
    let rank = [
        i32::from(x >= y) + i32::from(x >= z),
        i32::from(y > x) + i32::from(y >= z),
        i32::from(z > x) + i32::from(z > y),
    ];
    let mut sum = corner_3d(cell, relative);
    for step in 1..=3 {
        let offset = rank.map(|rank| i32::from(rank >= 3 - step));
        sum += corner_3d(
            std::array::from_fn(|axis| cell[axis] + offset[axis]),
            std::array::from_fn(|axis| {
                relative[axis] - f64::from(offset[axis]) + f64::from(step) * UNSKEW
            }),
        );
    }
    32.0 * sum
}

pub(crate) fn surface_noise(pos: [i32; 3], scale: f32) -> f32 {
    surface_noise_fractional(pos.map(|coord| coord as f32), scale)
}

pub(super) fn surface_noise_fractional(pos: [f32; 3], scale: f32) -> f32 {
    simplex_3d(pos.map(|coord| f64::from((coord + scale) / scale))) as f32
}

pub(super) fn surface_noise_2d(pos: [i32; 2], scale: f32) -> f32 {
    let [x, z] = pos.map(|coord| f64::from((coord as f32 + scale) / scale));
    simplex_2d(&SURFACE_PERMUTATION, x, z) as f32
}

pub(super) fn cellular_spacing_2d(seed: i64, x: f64, z: f64) -> f64 {
    use super::noise_tables::CELL_VECTORS;

    // Candy's road colors use the Euclidean nearest site, not its hash or
    // the runner-up. Round the search cell like Java Math.round.
    let rx = (x + 0.5).floor() as i32;
    let rz = (z + 0.5).floor() as i32;
    let jitter = f64::from(0.437_015_95_f32);
    let mut nearest = f64::INFINITY;
    for sx in (rx - 1)..=(rx + 1) {
        let px = sx.wrapping_mul(501_125_321);
        for sz in (rz - 1)..=(rz + 1) {
            let pz = sz.wrapping_mul(1_720_413_743);
            let index = ((seed as i32 ^ px ^ pz).wrapping_mul(0x27d4_eb2d) as usize) & 510;
            let dx = f64::from(sx) - x + f64::from(CELL_VECTORS[index / 2][0]) * jitter;
            let dz = f64::from(sz) - z + f64::from(CELL_VECTORS[index / 2][1]) * jitter;
            nearest = nearest.min(dx * dx + dz * dz);
        }
    }
    nearest.sqrt()
}

/// Non-cryptographic LegacyRandomSource stream seeded like WorldgenRandom's
/// setLargeFeatureSeed. The Donut placement explicitly starts a fresh stream.
pub(super) struct FeatureRandom(u64);

impl FeatureRandom {
    const MULTIPLIER: u64 = 0x5_deec_e66d;
    const MASK: u64 = (1 << 48) - 1;

    pub(super) fn new(seed: u64, chunk_x: i32, chunk_z: i32) -> Self {
        let mut source = Self((seed ^ Self::MULTIPLIER) & Self::MASK);
        let x = source.next_long().wrapping_mul(i64::from(chunk_x));
        let z = source.next_long().wrapping_mul(i64::from(chunk_z));
        Self((x.cast_unsigned() ^ z.cast_unsigned() ^ seed ^ Self::MULTIPLIER) & Self::MASK)
    }

    fn next_bits(&mut self, bits: u32) -> u32 {
        self.0 = self.0.wrapping_mul(Self::MULTIPLIER).wrapping_add(11) & Self::MASK;
        (self.0 >> (48 - bits)) as u32
    }

    fn next_long(&mut self) -> i64 {
        let hi = i64::from(self.next_bits(32) as i32);
        let lo = i64::from(self.next_bits(32) as i32);
        (hi << 32).wrapping_add(lo)
    }

    pub(super) fn next_int(&mut self, positive: i32) -> i32 {
        debug_assert!(positive > 0);
        if positive.count_ones() == 1 {
            return ((i64::from(positive) * i64::from(self.next_bits(31))) >> 31) as i32;
        }
        loop {
            let raw = self.next_bits(31) as i32;
            let value = raw % positive;
            if (raw - value).wrapping_add(positive - 1) >= 0 {
                return value;
            }
        }
    }
}

pub(super) fn cellular_point_3d(seed: u64, [x, y, z]: [f64; 3]) -> (f64, f64) {
    use super::noise_tables::CELL_VECTORS_3D;

    let [rx, ry, rz] = [x, y, z].map(|coord| (coord + 0.5).floor() as i32);
    let jitter = f64::from(0.396_143_53_f32);
    let mut closest = f64::INFINITY;
    let mut selected = 0;
    for sx in (rx - 1)..=(rx + 1) {
        let px = sx.wrapping_mul(501_125_321);
        for sy in (ry - 1)..=(ry + 1) {
            let py = sy.wrapping_mul(1_136_930_381);
            for sz in (rz - 1)..=(rz + 1) {
                let pz = sz.wrapping_mul(1_720_413_743);
                let hash = (seed as i32 ^ px ^ py ^ pz).wrapping_mul(0x27d4_eb2d);
                let [vx, vy, vz] = CELL_VECTORS_3D[((hash as usize) & 1020) / 4];
                let dx = f64::from(sx) - x + f64::from(vx) * jitter;
                let dy = f64::from(sy) - y + f64::from(vy) * jitter;
                let dz = f64::from(sz) - z + f64::from(vz) * jitter;
                let distance = dx * dx + dy * dy + dz * dz;
                if distance < closest {
                    closest = distance;
                    selected = hash;
                }
            }
        }
    }
    (closest.sqrt(), f64::from(selected) / 2_147_483_648.)
}
