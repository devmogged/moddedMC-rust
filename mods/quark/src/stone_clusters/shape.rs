//! Zeta ClusterShape.Provider, including the blend across the angle seam.
//!
//! Evaluates Minecraft's -4..=4 `OctaveSimplexNoiseSampler` in-process without
//! host FFI round-trips, checking octaves from coarsest (weight 256/511) to
//! finest (weight 1/511) so points far from the cluster boundary decide in 1-2
//! octaves while points near the boundary fall back to exact forward-order
//! summation for bit-identical parity.
use std::f64::consts::PI;

use moddedmc_api::Pos;

use super::{Cluster, JavaRandom};

const OCTAVE_COUNT: usize = 9;
const CUTOFF: f64 = PI * 3.0 / 4.0;
const SQRT_3: f64 = 1.732_050_807_568_877_2;
const SKEW_2D: f64 = 0.5 * (SQRT_3 - 1.0);
const UNSKEW_2D: f64 = (3.0 - SQRT_3) / 6.0;
const SKEW_3D: f64 = 1.0 / 3.0;
const UNSKEW_3D: f64 = 1.0 / 6.0;

const FREQ: [f64; OCTAVE_COUNT] = [16.0, 8.0, 4.0, 2.0, 1.0, 0.5, 0.25, 0.125, 0.0625];
const WEIGHT: [f64; OCTAVE_COUNT] = [
    1.0 / 511.0,
    2.0 / 511.0,
    4.0 / 511.0,
    8.0 / 511.0,
    16.0 / 511.0,
    32.0 / 511.0,
    64.0 / 511.0,
    128.0 / 511.0,
    256.0 / 511.0,
];
// Strict upper bound on |sum_{j < i} sample_2d_j * WEIGHT[j]| since
// max_{x,y,grads} |Simplex2d::sample_2d(x, y)| < 0.9979 < 1.0.
const REMAINING_MAX: [f64; OCTAVE_COUNT] = [
    0.0,
    1.0 / 511.0,
    3.0 / 511.0,
    7.0 / 511.0,
    15.0 / 511.0,
    31.0 / 511.0,
    63.0 / 511.0,
    127.0 / 511.0,
    255.0 / 511.0,
];
const BOUND_EPS: f64 = 1e-11;
// Tight analytical upper bound on |d/dy Simplex2d(x, y)| is 6.4505 (all 3 corners
// of the 2D simplex triangle combined). Using 6.5 gives a strict safety margin.
const SIMPLEX2D_DY_BOUND: f64 = 6.5;
// Every octave i in 0..9 has FREQ[i] * WEIGHT[i] = 16 / 511.
const OCTAVE_DTHETA_BOUND: f64 = SIMPLEX2D_DY_BOUND * (16.0 / 511.0);
// Abramowitz & Stegun 4-term minimax acos approximation has max error < 7.0e-5 rad
// on [-1, 1]; across all 9 octaves, max noise drift is 9 * OCTAVE_DTHETA_BOUND * 7e-5 < 1.3e-4.
const ACOS_FAST_NOISE_MARGIN: f64 = 2.0e-4;
// For 4 quarter-pi theta bands (half-width PI/8), octaves 8 and 7 combined vary by
// at most 2 * OCTAVE_DTHETA_BOUND * (PI/8), plus REMAINING_MAX[7] = 127/511.
const QUARTER_BAND_MARGIN: f64 =
    (127.0 / 511.0) + 2.0 * OCTAVE_DTHETA_BOUND * (PI / 8.0) + BOUND_EPS;
const QUARTER_MIDS: [f64; 4] = [PI * 0.125, PI * 0.375, PI * 0.625, PI * 0.875];

#[inline(always)]
fn acos_fast(u: f64) -> f64 {
    let a = u.abs();
    let r = (1.0 - a).max(0.0).sqrt()
        * (((-0.018_729_3 * a + 0.074_261_0) * a - 0.212_114_4) * a + 1.570_728_8);
    if u < 0.0 { PI - r } else { r }
}

const GRAD2: [(f64, f64); 12] = [
    (1.0, 1.0),
    (-1.0, 1.0),
    (1.0, -1.0),
    (-1.0, -1.0),
    (1.0, 0.0),
    (-1.0, 0.0),
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (0.0, 1.0),
    (0.0, -1.0),
];

const GRAD3: [(f64, f64, f64); 12] = [
    (1.0, 1.0, 0.0),
    (-1.0, 1.0, 0.0),
    (1.0, -1.0, 0.0),
    (-1.0, -1.0, 0.0),
    (1.0, 0.0, 1.0),
    (-1.0, 0.0, 1.0),
    (1.0, 0.0, -1.0),
    (-1.0, 0.0, -1.0),
    (0.0, 1.0, 1.0),
    (0.0, -1.0, 1.0),
    (0.0, 1.0, -1.0),
    (0.0, -1.0, -1.0),
];

#[inline(always)]
fn floor_i32(x: f64) -> i32 {
    let i = x as i32;
    i - i32::from(x < f64::from(i))
}

#[inline(always)]
#[allow(clippy::suboptimal_flops)]
fn grad2(index: u8, x: f64, y: f64) -> f64 {
    let d = 0.5 - x * x - y * y;
    if d < 0.0 {
        0.0
    } else {
        let d2 = d * d;
        let (gx, gy) = GRAD2[usize::from(index)];
        d2 * d2 * (gx * x + gy * y)
    }
}

#[allow(clippy::suboptimal_flops)]
fn grad3(index: u8, x: f64, y: f64, z: f64) -> f64 {
    let d = 0.6 - x * x - y * y - z * z;
    if d < 0.0 {
        0.0
    } else {
        let d2 = d * d;
        let (gx, gy, gz) = GRAD3[usize::from(index)];
        d2 * d2 * (gx * x + gy * y + gz * z)
    }
}

struct SimplexOctave {
    perm: [u8; 256],
    perm_mod12: [u8; 256],
    x_origin: f64,
    y_origin: f64,
    z_origin: f64,
}

impl SimplexOctave {
    fn new(random: &mut JavaRandom) -> Self {
        let x_origin = random.next_f64() * 256.0;
        let y_origin = random.next_f64() * 256.0;
        let z_origin = random.next_f64() * 256.0;
        let mut perm = [0_u8; 256];
        for (i, slot) in perm.iter_mut().enumerate() {
            *slot = i as u8;
        }
        for i in 0..256 {
            let j = random.next_int(256 - i as i32) as usize;
            perm.swap(i, i + j);
        }
        let mut perm_mod12 = [0_u8; 256];
        for i in 0..256 {
            perm_mod12[i] = perm[i] % 12;
        }
        Self {
            perm,
            perm_mod12,
            x_origin,
            y_origin,
            z_origin,
        }
    }

    #[inline(always)]
    fn perm(&self, v: i32) -> i32 {
        i32::from(self.perm[(v & 0xFF) as usize])
    }

    #[inline(always)]
    fn perm_mod12(&self, v: i32) -> u8 {
        self.perm_mod12[(v & 0xFF) as usize]
    }

    #[inline(always)]
    #[allow(clippy::suboptimal_flops)]
    fn sample_2d(&self, x: f64, y: f64) -> f64 {
        let skew = (x + y) * SKEW_2D;
        let i = floor_i32(x + skew);
        let j = floor_i32(y + skew);
        let unskew = f64::from(i.wrapping_add(j)) * UNSKEW_2D;
        let x0 = x - (f64::from(i) - unskew);
        let y0 = y - (f64::from(j) - unskew);
        let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
        let x1 = x0 - f64::from(i1) + UNSKEW_2D;
        let y1 = y0 - f64::from(j1) + UNSKEW_2D;
        let x2 = 2.0 * UNSKEW_2D + (x0 - 1.0);
        let y2 = 2.0 * UNSKEW_2D + (y0 - 1.0);

        let ii = i & 0xFF;
        let jj = j & 0xFF;
        let g0 = self.perm_mod12(ii.wrapping_add(self.perm(jj)));
        let g1 = self.perm_mod12(
            ii.wrapping_add(i1)
                .wrapping_add(self.perm(jj.wrapping_add(j1))),
        );
        let g2 = self.perm_mod12(
            ii.wrapping_add(1)
                .wrapping_add(self.perm(jj.wrapping_add(1))),
        );
        70.0 * (grad2(g0, x0, y0) + grad2(g1, x1, y1) + grad2(g2, x2, y2))
    }

    #[allow(clippy::suboptimal_flops)]
    fn sample_3d(&self, x: f64, y: f64, z: f64) -> f64 {
        let skew = (x + y + z) * SKEW_3D;
        let i = floor_i32(x + skew);
        let j = floor_i32(y + skew);
        let k = floor_i32(z + skew);
        let unskew = f64::from(i.wrapping_add(j).wrapping_add(k)) * UNSKEW_3D;
        let x0 = x - (f64::from(i) - unskew);
        let y0 = y - (f64::from(j) - unskew);
        let z0 = z - (f64::from(k) - unskew);
        let (i1, j1, k1, i2, j2, k2) = if x0 >= y0 {
            if y0 >= z0 {
                (1, 0, 0, 1, 1, 0)
            } else if x0 >= z0 {
                (1, 0, 0, 1, 0, 1)
            } else {
                (0, 0, 1, 1, 0, 1)
            }
        } else if y0 < z0 {
            (0, 0, 1, 0, 1, 1)
        } else if x0 < z0 {
            (0, 1, 0, 0, 1, 1)
        } else {
            (0, 1, 0, 1, 1, 0)
        };
        let x1 = x0 - f64::from(i1) + UNSKEW_3D;
        let y1 = y0 - f64::from(j1) + UNSKEW_3D;
        let z1 = z0 - f64::from(k1) + UNSKEW_3D;
        let x2 = x0 - f64::from(i2) + 2.0 * UNSKEW_3D;
        let y2 = y0 - f64::from(j2) + 2.0 * UNSKEW_3D;
        let z2 = z0 - f64::from(k2) + 2.0 * UNSKEW_3D;
        let x3 = x0 - 1.0 + 0.5;
        let y3 = y0 - 1.0 + 0.5;
        let z3 = z0 - 1.0 + 0.5;
        let ii = i & 0xFF;
        let jj = j & 0xFF;
        let kk = k & 0xFF;
        let g0 = self.perm_mod12(ii.wrapping_add(self.perm(jj.wrapping_add(self.perm(kk)))));
        let g1 = self.perm_mod12(
            ii.wrapping_add(i1).wrapping_add(
                self.perm(
                    jj.wrapping_add(j1)
                        .wrapping_add(self.perm(kk.wrapping_add(k1))),
                ),
            ),
        );
        let g2 = self.perm_mod12(
            ii.wrapping_add(i2).wrapping_add(
                self.perm(
                    jj.wrapping_add(j2)
                        .wrapping_add(self.perm(kk.wrapping_add(k2))),
                ),
            ),
        );
        let g3 = self.perm_mod12(
            ii.wrapping_add(1).wrapping_add(
                self.perm(
                    jj.wrapping_add(1)
                        .wrapping_add(self.perm(kk.wrapping_add(1))),
                ),
            ),
        );
        32.0 * (grad3(g0, x0, y0, z0)
            + grad3(g1, x1, y1, z1)
            + grad3(g2, x2, y2, z2)
            + grad3(g3, x3, y3, z3))
    }
}

/// Bit-exact replica of `OctaveSimplexNoiseSampler` for fixed octaves `-4..=4`.
pub(super) struct OctaveSimplex {
    octaves: Box<[SimplexOctave; OCTAVE_COUNT]>,
}

impl OctaveSimplex {
    pub(super) fn new(seed: i64) -> Self {
        let mut random = JavaRandom::new(seed);
        let base = SimplexOctave::new(&mut random);
        let neg1 = SimplexOctave::new(&mut random);
        let neg2 = SimplexOctave::new(&mut random);
        let neg3 = SimplexOctave::new(&mut random);
        let neg4 = SimplexOctave::new(&mut random);
        let origin_sample = base.sample_3d(base.x_origin, base.y_origin, base.z_origin);
        let pos_seed = (origin_sample * f64::from(9.223_372e18_f32)) as i64;
        let mut pos_random = JavaRandom::new(pos_seed);
        let pos1 = SimplexOctave::new(&mut pos_random);
        let pos2 = SimplexOctave::new(&mut pos_random);
        let pos3 = SimplexOctave::new(&mut pos_random);
        let pos4 = SimplexOctave::new(&mut pos_random);
        Self {
            octaves: Box::new([pos4, pos3, pos2, pos1, base, neg1, neg2, neg3, neg4]),
        }
    }

    #[cfg(test)]
    #[allow(clippy::suboptimal_flops)]
    pub(super) fn sample_exact(&self, x: f64, y: f64) -> f64 {
        let mut sum = 0.0;
        for i in 0..OCTAVE_COUNT {
            sum += self.octaves[i].sample_2d(x * FREQ[i], y * FREQ[i]) * WEIGHT[i];
        }
        sum
    }

    #[inline]
    #[allow(clippy::suboptimal_flops)]
    fn coarse_pair_single(&self, x_scaled: &[f64; OCTAVE_COUNT], y: f64) -> f64 {
        self.octaves[8].sample_2d(x_scaled[8], y * FREQ[8]) * WEIGHT[8]
            + self.octaves[7].sample_2d(x_scaled[7], y * FREQ[7]) * WEIGHT[7]
    }

    #[inline]
    #[allow(clippy::suboptimal_flops)]
    fn coarse_pair_blended(
        &self,
        x_scaled: &[f64; OCTAVE_COUNT],
        edge_x_scaled: &[f64; OCTAVE_COUNT],
        y: f64,
        blend: f64,
    ) -> f64 {
        let y8 = y * FREQ[8];
        let y7 = y * FREQ[7];
        let a = self.octaves[8].sample_2d(x_scaled[8], y8) * WEIGHT[8]
            + self.octaves[7].sample_2d(x_scaled[7], y7) * WEIGHT[7];
        let b = self.octaves[8].sample_2d(edge_x_scaled[8], y8) * WEIGHT[8]
            + self.octaves[7].sample_2d(edge_x_scaled[7], y7) * WEIGHT[7];
        a + blend * (b - a)
    }

    #[inline]
    #[allow(clippy::suboptimal_flops)]
    fn try_exceeds_single_scaled(
        &self,
        x_scaled: &[f64; OCTAVE_COUNT],
        y: f64,
        distance: f64,
        extra_margin: f64,
    ) -> Option<bool> {
        let threshold = distance - 0.5;
        let mut partial = 0.0;
        let mut terms = [0.0_f64; OCTAVE_COUNT];
        for i in (0..OCTAVE_COUNT).rev() {
            let term = self.octaves[i].sample_2d(x_scaled[i], y * FREQ[i]) * WEIGHT[i];
            terms[i] = term;
            partial += term;
            let margin = REMAINING_MAX[i] + BOUND_EPS + extra_margin;
            if partial + margin <= threshold {
                return Some(false);
            }
            if partial - margin > threshold {
                return Some(true);
            }
        }
        if extra_margin > 0.0 {
            return None;
        }
        let mut exact = 0.0;
        for term in terms {
            exact += term;
        }
        Some(exact + 0.5 > distance)
    }

    #[inline]
    #[allow(clippy::suboptimal_flops)]
    fn try_exceeds_blended_scaled(
        &self,
        x_scaled: &[f64; OCTAVE_COUNT],
        edge_x_scaled: &[f64; OCTAVE_COUNT],
        y: f64,
        blend: f64,
        distance: f64,
        extra_margin: f64,
    ) -> Option<bool> {
        let threshold = distance - 0.5;
        let mut partial_a = 0.0;
        let mut partial_b = 0.0;
        let mut terms_a = [0.0_f64; OCTAVE_COUNT];
        let mut terms_b = [0.0_f64; OCTAVE_COUNT];
        for i in (0..OCTAVE_COUNT).rev() {
            let w = WEIGHT[i];
            let y_scaled = y * FREQ[i];
            let ta = self.octaves[i].sample_2d(x_scaled[i], y_scaled) * w;
            let tb = self.octaves[i].sample_2d(edge_x_scaled[i], y_scaled) * w;
            terms_a[i] = ta;
            terms_b[i] = tb;
            partial_a += ta;
            partial_b += tb;
            let blended = partial_a + blend * (partial_b - partial_a);
            let margin = REMAINING_MAX[i] + BOUND_EPS + extra_margin;
            if blended + margin <= threshold {
                return Some(false);
            }
            if blended - margin > threshold {
                return Some(true);
            }
        }
        if extra_margin > 0.0 {
            return None;
        }
        let mut exact_a = 0.0;
        let mut exact_b = 0.0;
        for i in 0..OCTAVE_COUNT {
            exact_a += terms_a[i];
            exact_b += terms_b[i];
        }
        let noise = exact_a + blend * (exact_b - exact_a);
        Some(noise + 0.5 > distance)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Column {
    x_scaled: [f64; OCTAVE_COUNT],
    blend: f64,
    // Squared radial accept/reject bounds per quarter-pi theta band:
    // distance_sq < r_lo_sq[b] => guaranteed inside; distance_sq >= r_hi_sq[b] => guaranteed outside.
    r_lo_sq: [f64; 4],
    r_hi_sq: [f64; 4],
}

impl Default for Column {
    fn default() -> Self {
        Self {
            x_scaled: [0.0; OCTAVE_COUNT],
            blend: -1.0,
            r_lo_sq: [0.0; 4],
            r_hi_sq: [f64::INFINITY; 4],
        }
    }
}

pub(super) struct Shape<'a> {
    noise: &'a OctaveSimplex,
    center_x: f64,
    center_z: f64,
    edge_x_scaled: [f64; OCTAVE_COUNT],
    pub radius: [i32; 3],
}

fn radii(center: Pos, size: [i32; 2], variation: [i32; 2]) -> [i32; 3] {
    let seed = 31 * (31 * (31 + i64::from(center.x)) + i64::from(center.y)) + i64::from(center.z);
    let mut random = JavaRandom::new(seed);
    [0, 1, 0].map(|axis| size[axis] + random.next_int(variation[axis]))
}

impl<'a> Shape<'a> {
    pub fn around(cluster: &'a Cluster, center: Pos) -> Self {
        let center_x = f64::from(center.x);
        let edge_x = -PI + center_x;
        let mut edge_x_scaled = [0.0_f64; OCTAVE_COUNT];
        for i in 0..OCTAVE_COUNT {
            edge_x_scaled[i] = edge_x * FREQ[i];
        }
        Self {
            noise: &cluster.noise,
            center_x,
            center_z: f64::from(center.z),
            edge_x_scaled,
            radius: radii(center, cluster.size, cluster.variation),
        }
    }

    #[inline]
    pub fn column(&self, phi: f64) -> Column {
        let x = phi + self.center_x;
        let mut x_scaled = [0.0_f64; OCTAVE_COUNT];
        for i in 0..OCTAVE_COUNT {
            x_scaled[i] = x * FREQ[i];
        }
        let blend = if phi > CUTOFF {
            (phi - CUTOFF) / (PI - CUTOFF)
        } else {
            -1.0
        };
        let mut r_lo_sq = [0.0_f64; 4];
        let mut r_hi_sq = [f64::INFINITY; 4];
        for b in 0..4 {
            let y_mid = QUARTER_MIDS[b] + self.center_z;
            let coarse = if blend >= 0.0 {
                self.noise
                    .coarse_pair_blended(&x_scaled, &self.edge_x_scaled, y_mid, blend)
            } else {
                self.noise.coarse_pair_single(&x_scaled, y_mid)
            };
            let lo = 0.5 + coarse - QUARTER_BAND_MARGIN;
            let hi = 0.5 + coarse + QUARTER_BAND_MARGIN;
            r_lo_sq[b] = if lo > 0.0 { lo * lo } else { 0.0 };
            r_hi_sq[b] = if hi > 0.0 { hi * hi } else { 0.0 };
        }
        Column {
            x_scaled,
            blend,
            r_lo_sq,
            r_hi_sq,
        }
    }

    #[inline]
    pub fn contains_unit_col(&self, col: &Column, dy: f64, distance_sq: f64) -> bool {
        // Select quarter-pi theta band without sqrt or acos:
        // cos(PI/4)^2 = 0.5, so 2*dy^2 >= distance_sq iff |cos(theta)| >= sqrt(0.5).
        let polar = 2.0 * dy * dy >= distance_sq;
        let band = if dy >= 0.0 {
            usize::from(!polar)
        } else {
            2 + usize::from(polar)
        };
        if distance_sq >= col.r_hi_sq[band] {
            return false;
        }
        if distance_sq < col.r_lo_sq[band] {
            return true;
        }

        let distance = distance_sq.sqrt();
        let u = if distance == 0.0 { 1.0 } else { dy / distance };
        let y_fast = acos_fast(u) + self.center_z;
        let fast = if col.blend >= 0.0 {
            self.noise.try_exceeds_blended_scaled(
                &col.x_scaled,
                &self.edge_x_scaled,
                y_fast,
                col.blend,
                distance,
                ACOS_FAST_NOISE_MARGIN,
            )
        } else {
            self.noise.try_exceeds_single_scaled(
                &col.x_scaled,
                y_fast,
                distance,
                ACOS_FAST_NOISE_MARGIN,
            )
        };
        if let Some(decision) = fast {
            return decision;
        }

        let theta = if distance == 0.0 { 0.0 } else { u.acos() };
        let y = theta + self.center_z;
        if col.blend >= 0.0 {
            self.noise
                .try_exceeds_blended_scaled(
                    &col.x_scaled,
                    &self.edge_x_scaled,
                    y,
                    col.blend,
                    distance,
                    0.0,
                )
                .unwrap_or(false)
        } else {
            self.noise
                .try_exceeds_single_scaled(&col.x_scaled, y, distance, 0.0)
                .unwrap_or(false)
        }
    }

    #[cfg(test)]
    #[inline]
    pub fn contains_unit(&self, dy: f64, distance_sq: f64, phi: f64) -> bool {
        let col = self.column(phi);
        self.contains_unit_col(&col, dy, distance_sq)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        stone_clusters::{config, source_pos, styles},
        world_generation::chunk_seeds,
    };
    use moddedmc_api::worldgen_features::Source;

    #[test]
    fn zeta_source_and_palette_match_java_across_negative_chunks() {
        let src = Source {
            world_seed: 12345,
            seed: 0,
            chunk_x: -4,
            chunk_z: -7,
            bottom_y: -64,
            top_y: 320,
            tag: 0,
        };
        let seed = chunk_seeds(src.world_seed as i64, config::hash("corundum"));
        let mut rng = JavaRandom::new(seed(src.chunk_x, src.chunk_z));
        let pos = Pos {
            x: -51,
            y: 54,
            z: -97,
        };
        assert_eq!(source_pos(&mut rng, src, 400, 0, 64), Some(pos));
        assert_eq!(radii(pos, [36, 14], [8, 6]), [42, 16, 43]);
        assert_eq!(styles::colors(pos), [8, 5]);
        assert_eq!(
            styles::colors(Pos {
                x: 46,
                y: 34,
                z: -22
            }),
            [5, 6]
        );
    }

    #[test]
    fn octave_simplex_matches_java_reference_vector() {
        let sampler = OctaveSimplex::new(-1_504_156_436);
        let value = sampler.sample_exact(-23.75, 292.8125);
        assert!(
            (value - -0.328_338_579_653_619_4).abs() < 1e-12,
            "got {value}"
        );
    }

    #[test]
    fn progressive_early_out_matches_exact_across_sphere() {
        let sampler = OctaveSimplex::new(config::hash("quark:limestone"));
        let center = Pos {
            x: -51,
            y: 54,
            z: -97,
        };
        let edge_x = -PI + f64::from(center.x);
        let mut edge_x_scaled = [0.0_f64; OCTAVE_COUNT];
        for i in 0..OCTAVE_COUNT {
            edge_x_scaled[i] = edge_x * FREQ[i];
        }
        let shape = Shape {
            noise: &sampler,
            center_x: f64::from(center.x),
            center_z: f64::from(center.z),
            edge_x_scaled,
            radius: [19, 17, 21],
        };
        let [rx, ry, rz] = shape.radius;
        let mut checked = 0_usize;
        for x in (center.x - rx)..=(center.x + rx) {
            let dx = f64::from(x - center.x) / f64::from(rx);
            for y in (center.y - ry)..=(center.y + ry) {
                let dy = f64::from(y - center.y) / f64::from(ry);
                for z in (center.z - rz)..=(center.z + rz) {
                    let dz = f64::from(z - center.z) / f64::from(rz);
                    let distance_sq = dx * dx + dy * dy + dz * dz;
                    if distance_sq > 1.0 {
                        continue;
                    }
                    let distance = distance_sq.sqrt();
                    let phi = dz.atan2(dx);
                    let theta = if distance == 0.0 {
                        0.0
                    } else {
                        (dy / distance).acos()
                    };
                    let sx = phi + f64::from(center.x);
                    let sy = theta + f64::from(center.z);
                    let mut exact = sampler.sample_exact(sx, sy);
                    if phi > CUTOFF {
                        let edge = sampler.sample_exact(-PI + f64::from(center.x), sy);
                        exact += (phi - CUTOFF) / (PI - CUTOFF) * (edge - exact);
                    }
                    let expected = exact + 0.5 > distance;
                    let actual = shape.contains_unit(dy, distance_sq, phi);
                    assert_eq!(actual, expected, "mismatch at ({x}, {y}, {z})");
                    checked += 1;
                }
            }
        }
        assert!(checked > 20_000);
    }
}
