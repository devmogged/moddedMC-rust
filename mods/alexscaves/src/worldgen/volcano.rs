//! The original 2.0.2 Primordial volcano, clipped to one piece per chunk.
use std::sync::OnceLock;

use moddedmc_api::{
    Pos,
    abi::ProceduralStructureStart,
    tags,
    worldgen_procedural_structures::{Piece, PieceContext, Start},
};

use super::{PRIMORDIAL_CAVES, caves::CHUNK_SIZE, noise::surface_noise_fractional};

pub(super) const ID: &str = "alexscaves:volcano";
const BASE: i32 = -34;
const HALF_BAND: i32 = 30;
const PAYLOAD: usize = 16;

pub(super) fn start(region: &mut Start<'_>, context: ProceduralStructureStart) -> Option<Pos> {
    let x = context.chunk_x * CHUNK_SIZE;
    let z = context.chunk_z * CHUNK_SIZE;
    // The release asks for all quart biomes in a square at this specific Y,
    // centred nine blocks into the start chunk, not a surface/midpoint match.
    for qx in (x + 9 - HALF_BAND).div_euclid(4)..=(x + 9 + HALF_BAND).div_euclid(4) {
        for qz in (z + 9 - HALF_BAND).div_euclid(4)..=(z + 9 + HALF_BAND).div_euclid(4) {
            if region.biome(Pos {
                x: qx,
                y: BASE.div_euclid(4),
                z: qz,
            }) != Some(PRIMORDIAL_CAVES)
            {
                return None;
            }
        }
    }
    let radius = 30 + region.next_int(15)?;
    let height = radius + 8 + region.next_int(5)?;
    let mut packed = [0_u8; PAYLOAD];
    for (bytes, value) in packed
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip([x, z, radius, height])
    {
        bytes.copy_from_slice(&value.to_le_bytes());
    }
    let footprint = (radius + CHUNK_SIZE - 1) / CHUNK_SIZE;
    for dx in -footprint..=footprint {
        for dz in -footprint..=footprint {
            let px = x + dx * CHUNK_SIZE;
            let pz = z + dz * CHUNK_SIZE;
            let min = Pos {
                x: px,
                y: (-64).max(context.bottom_y),
                z: pz,
            };
            let max = Pos {
                x: px + CHUNK_SIZE - 1,
                y: 256.min(context.top_y),
                z: pz + CHUNK_SIZE - 1,
            };
            if !region.add_piece(min, max, &packed) {
                return None;
            }
        }
    }
    Some(Pos {
        x: x + CHUNK_SIZE / 2,
        y: -1,
        z: z + CHUNK_SIZE / 2,
    })
}

fn shape(height: i32, distance: f64) -> Option<(i32, i32, f64, f32)> {
    if distance >= 1. {
        return None;
    }
    let closeness = 1. - distance;
    let phase = 2. * closeness - 1.;
    let wave = 0.5
        * (f64::from(0.85_f32) * (phase * f64::from(std::f32::consts::PI)).sin()
            + phase.powi(3)
            + 0.5);
    let curve = if closeness > f64::from(0.85_f32) {
        wave
    } else {
        wave.max(closeness * closeness)
    };
    let crater = if curve < 1. && distance < f64::from(0.15_f32) {
        2
    } else {
        0
    };
    let top = (f64::from(BASE) + f64::from(height) * curve - f64::from(crater)) as i32;
    Some((
        top,
        crater,
        curve,
        (closeness * std::f64::consts::PI).sin() as f32,
    ))
}

pub(super) fn place(piece: &mut Piece<'_>, context: PieceContext<'_>) {
    let Ok(raw) = <[u8; PAYLOAD]>::try_from(context.payload) else {
        return;
    };
    let [cx, cz, radius, height] =
        std::array::from_fn(|i| i32::from_le_bytes(std::array::from_fn(|j| raw[i * 4 + j])));
    if !(30..=44).contains(&radius) || !(radius + 8..=radius + 12).contains(&height) {
        return;
    }
    let (Some(content), Ok(tags)) = (crate::CONTENT.get(), tags::require()) else {
        return;
    };
    static STATES: OnceLock<[Option<u32>; 8]> = OnceLock::new();
    let [
        Some(air),
        Some(bedrock),
        Some(core),
        Some(lava),
        Some(hot),
        Some(magma),
        Some(basalt),
        Some(fringe),
    ] = *STATES.get_or_init(|| {
        [
            "minecraft:air",
            "minecraft:bedrock",
            crate::volcanic_core::CORE,
            "minecraft:lava[level=0]",
            "alexscaves:primal_magma[active=true,permanent=true]",
            "alexscaves:primal_magma[active=false,permanent=false]",
            "alexscaves:flood_basalt",
            "minecraft:smooth_basalt",
        ]
        .map(|state| content.state(state))
    })
    else {
        return;
    };
    let Some(limestone) = content.state("alexscaves:limestone") else {
        return;
    };
    let [lo, hi] = context.bounds;
    let [chunk_min, chunk_max] = context.chunk_bounds;
    let core_depth = (f64::from(height) * 0.35).floor() as i32;
    for x in lo.x.max(chunk_min.x)..=hi.x.min(chunk_max.x) {
        for z in lo.z.max(chunk_min.z)..=hi.z.min(chunk_max.z) {
            let distance = f64::from(x - cx).hypot(f64::from(z - cz)) / f64::from(radius);
            let Some((top, crater, curve, shoulder)) = shape(height, distance) else {
                continue;
            };
            for y in BASE.max(chunk_min.y)..top.min(chunk_max.y + 1) {
                let at = Pos { x, y, z };
                let Some(current) = piece.read(at) else { break };
                if current == bedrock {
                    break;
                }
                let depth = top - y;
                let rise = y - BASE;
                if depth == core_depth && x == cx && z == cz {
                    let data = fastnbt::to_bytes(&fastnbt::nbt!({ "BossSpawnCooldown": 0i32 }));
                    if let Ok(data) = data {
                        piece.replace_with_block_entity(at, current, core, &data);
                    }
                    continue;
                }
                let block =
                    if depth as f32 > 3. + shoulder * 20. && rise as f32 > 3. + shoulder * 10. {
                        lava
                    } else if crater != 0 || depth > 6 && rise > 3 {
                        hot
                    } else if curve < f64::from(0.035_f32) {
                        // The release fringe uses the piece stream's next float.
                        let roll = piece.next_int(1 << 24).unwrap_or_default() as f32 / 16_777_216.;
                        if f64::from(roll * 0.13) < curve {
                            fringe
                        } else {
                            limestone
                        }
                    } else {
                        let noise = surface_noise_fractional(
                            [
                                (x - 19_000) as f32,
                                y as f32 * 0.5 + 120.,
                                (z + 19_000) as f32,
                            ],
                            20.,
                        );
                        if noise > -0.075 && noise < 0.075 {
                            magma
                        } else {
                            basalt
                        }
                    };
                piece.replace(at, current, block);
            }
            let floor = lo.y.max(chunk_min.y);
            for (depth, y) in (floor + 1..BASE).rev().enumerate() {
                let at = Pos { x, y, z };
                let Some(current) = piece.read(at) else { break };
                let soft = current == air
                    || super::block_id(current)
                        .is_some_and(|id| tags.contains("block", "minecraft:dirt", &id));
                if depth >= 3 && !soft {
                    break;
                }
                piece.replace(at, current, limestone);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_profile_contains_a_sunken_crater_and_a_lower_outer_ring() {
        let centre = shape(44, 0.).unwrap();
        let shoulder = shape(44, 0.16).unwrap();
        assert_eq!(centre.1, 2);
        assert_eq!(shoulder.1, 0);
        assert!(centre.0 < shoulder.0);
        assert!(shape(44, 0.85).unwrap().0 < centre.0);
        assert!(shape(44, 1.).is_none());
    }
}
