use crate::release_settings as release;

use super::{noise, noise_tables};

const CAVE_BIOME_WIDTH: f64 = release::CAVE_BIOME_MEAN_WIDTH.default * 0.25;
const CAVE_BIOME_SEPARATION: f64 =
    CAVE_BIOME_WIDTH + release::CAVE_BIOME_MEAN_SEPARATION.default as f64 * 0.25;
const CAVE_BIOME_WIDTH_RANDOMNESS: f64 = release::CAVE_BIOME_WIDTH_RANDOMNESS.default;
const CAVE_BIOME_SPACING_RANDOMNESS: f64 = release::CAVE_BIOME_SPACING_RANDOMNESS.default;
const BIOME_COUNT: f64 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BiomeCell {
    pub(super) center_x: i32,
    pub(super) center_z: i32,
    pub(super) rarity_offset: u8,
}

pub(super) fn rare_biome_cell(seed: u64, quart_x: i32, quart_z: i32) -> Option<BiomeCell> {
    let sample_x = f64::from(quart_x) / CAVE_BIOME_SEPARATION;
    let sample_z = f64::from(quart_z) / CAVE_BIOME_SEPARATION;
    let [noise_x, noise_z] = noise::spacing_noise(sample_x, sample_z);
    let x = sample_x + CAVE_BIOME_WIDTH_RANDOMNESS * noise_x;
    let z = sample_z + CAVE_BIOME_WIDTH_RANDOMNESS * noise_z;
    let cell_x = (x + 0.5).floor() as i32;
    let cell_z = (z + 0.5).floor() as i32;
    let jitter = f64::from(0.437_015_95_f32) * CAVE_BIOME_SPACING_RANDOMNESS;
    let max_distance = CAVE_BIOME_WIDTH / CAVE_BIOME_SEPARATION;
    let mut best_distance_sq = max_distance * max_distance;
    let mut best_cell = None;
    for grid_x in cell_x - 1..=cell_x + 1 {
        for grid_z in cell_z - 1..=cell_z + 1 {
            let hash = (seed as i32
                ^ grid_x.wrapping_mul(501_125_321)
                ^ grid_z.wrapping_mul(1_720_413_743))
            .wrapping_mul(0x27d4_eb2d);
            let [direction_x, direction_z] = noise_tables::CELL_VECTORS[(hash as usize >> 1) & 255];
            let offset_x = f64::from(direction_x) * jitter;
            let offset_z = f64::from(direction_z) * jitter;
            let dx = f64::from(grid_x) - x + offset_x;
            let dz = f64::from(grid_z) - z + offset_z;
            let distance_sq = dx * dx + dz * dz;
            if distance_sq < best_distance_sq {
                best_distance_sq = distance_sq;
                let interval = (f64::from(hash) / 2_147_483_648.0 + 1.0) * 0.5;
                best_cell = Some(BiomeCell {
                    center_x: ((f64::from(grid_x) + offset_x) * CAVE_BIOME_SEPARATION).floor()
                        as i32,
                    center_z: ((f64::from(grid_z) + offset_z) * CAVE_BIOME_SEPARATION).floor()
                        as i32,
                    rarity_offset: (interval * BIOME_COUNT) as u8,
                });
            }
        }
    }
    best_cell
}

#[cfg(test)]
#[test]
fn released_layout_defaults_preserve_the_fixed_native_noise_operands() {
    assert_eq!(
        [
            CAVE_BIOME_WIDTH,
            CAVE_BIOME_SEPARATION,
            CAVE_BIOME_WIDTH_RANDOMNESS,
            CAVE_BIOME_SPACING_RANDOMNESS,
        ]
        .map(f64::to_bits),
        [300.0 * 0.25, 300.0 * 0.25 + 900.0 * 0.25, 0.15, 0.45].map(f64::to_bits)
    );
}
