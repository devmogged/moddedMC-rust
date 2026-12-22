//! Candy Cavity's release terrain: stepped cake plateaus, curved roofs,
//! chocolate strata, cellular candy roads and Purple Soda rivers.

use std::sync::OnceLock;

use moddedmc_api::{
    Pos,
    abi::ProceduralStructureStart,
    content::Content,
    worldgen_procedural_structures::{Piece, PieceContext, Start},
};

use super::{
    caves::{self, CAVE_PAYLOAD_SIZE, CHUNK_SIZE, DIRECTIONS, smooth_min},
    noise::{cellular_spacing_2d, surface_noise_2d},
};

pub(super) const ID: &str = "alexscaves:cake_cave";
pub(super) const BIOME: &str = "alexscaves:candy_cavity";
const CENTER_Y: i32 = -48;
const WIDTH: i32 = 100;
const HEIGHT: i32 = 105;
const BIOME_BELOW_SEA_LEVEL: i32 = 32;
const REPLACE_BIOME_STEP: i32 = 8;
const BANK: f64 = 3000.;
const RIVER: f64 = 1000.;

struct Palette {
    air: [u32; 3],
    bedrock: u32,
    cake: u32,
    crumb: u32,
    frosting: u32,
    soda: u32,
    white: u32,
    road: [u32; 6],
    gingerbread: u32,
    bricks: u32,
}

impl Palette {
    fn load(content: Content) -> Option<Self> {
        let state = |name| content.state(name);
        Some(Self {
            air: [
                state("minecraft:cave_air")?,
                state("minecraft:air")?,
                state("minecraft:void_air")?,
            ],
            bedrock: state("minecraft:bedrock")?,
            cake: state("alexscaves:cake_layer")?,
            crumb: state("alexscaves:block_of_chocolate")?,
            frosting: state("alexscaves:block_of_frosted_chocolate")?,
            soda: state("alexscaves:purple_soda[level=0]")?,
            white: state("alexscaves:rock_candy_white")?,
            road: [
                state("alexscaves:rock_candy_red")?,
                state("alexscaves:rock_candy_purple")?,
                state("alexscaves:rock_candy_yellow")?,
                state("alexscaves:rock_candy_light_blue")?,
                state("alexscaves:rock_candy_orange")?,
                state("alexscaves:rock_candy_lime")?,
            ],
            gingerbread: state("alexscaves:gingerbread_block")?,
            bricks: state("alexscaves:gingerbread_bricks")?,
        })
    }
}

pub(super) fn start(region: &mut Start<'_>, context: ProceduralStructureStart) -> Option<Pos> {
    let center = Pos {
        x: context.chunk_x * CHUNK_SIZE,
        y: CENTER_Y,
        z: context.chunk_z * CHUNK_SIZE,
    };
    if region.biome(Pos {
        x: center.x >> 2,
        y: center.y >> 2,
        z: center.z >> 2,
    }) != Some(BIOME)
    {
        return None;
    }
    caves::add_padded_pieces(
        region,
        context,
        center,
        [HEIGHT, WIDTH],
        BIOME,
        Some(context.sea_level - BIOME_BELOW_SEA_LEVEL - REPLACE_BIOME_STEP),
        [14, 16],
    )
    .then_some(Pos {
        x: center.x + CHUNK_SIZE / 2,
        z: center.z + CHUNK_SIZE / 2,
        ..center
    })
}

fn stepped(value: f32, steps: f32) -> f32 {
    let quantized = (value * steps * steps) as i32;
    ((((quantized as f32 / steps) + 0.5).floor()) / steps).clamp(0., 1.)
}

pub(super) fn plateau(x: i32, z: i32, curved: i32, rough: bool) -> f64 {
    let height = ((0.5 + surface_noise_2d([x, z], 100.)) * 0.5).sqrt();
    let detail = if rough {
        surface_noise_2d([x + 9000, z - 9000], 150.) + surface_noise_2d([x + 18000, z + 9000], 60.)
    } else {
        0.
    };
    f64::from(-48. + stepped(height, 5.) * 48. + stepped(height, 10.) * curved as f32)
        + f64::from(detail)
}

struct Column {
    bottom: i32,
    ceiling: f64,
    radius_sq: f64,
    riveriness: f64,
}

impl Column {
    fn new(x: i32, z: i32, center_y: i32, height: i32, radius: i32) -> Self {
        let broad = surface_noise_2d([x + 9000, z - 9000], 120.);
        let fine = surface_noise_2d([x + 3000, z + 2000], 40.);
        let ceiling_variation = 1. + (1. + broad) * 10. + (1. + fine) * 4.;
        let wall = 0.9 + broad * 0.1;
        let r = f64::from(radius);
        Self {
            bottom: plateau(x, z, 7, true) as i32,
            ceiling: f64::from(center_y) + f64::from(height as f32 * 0.85)
                - f64::from(ceiling_variation),
            radius_sq: (r * f64::from(wall)) * r,
            riveriness: riveriness(x, z),
        }
    }

    fn contains(&self, y: i32, center_y: i32, height: i32, distance: f64) -> bool {
        if y < self.bottom || f64::from(y) >= self.ceiling {
            return false;
        }
        let normalized = (center_y - y).abs() as f32 / height as f32;
        let curved = f64::from(normalized).powi(4) as f32;
        let dome = smooth_min(1. - curved, 1., 0.2).max(0.);
        distance < f64::from(dome) * self.radius_sq
    }
}

fn riveriness(x: i32, z: i32) -> f64 {
    let bx = x + (350. * surface_noise_2d([x + 1200, z - 1200], 150.)) as i32;
    let bz = z + (350. * surface_noise_2d([x - 1200, z + 1200], 150.)) as i32;
    let width = f64::from(surface_noise_2d([bx + 68200, bz - 2248], 1000.).abs() * 1000.);
    f64::from(width.powi(2) as f32)
}

fn put(region: &mut Piece<'_>, position: Pos, next: u32) {
    if let Some(state) = region.read(position).filter(|&current| current != next) {
        region.replace(position, state, next);
    }
}

fn carve_neighbors(region: &mut Piece<'_>, content: Content, palette: &Palette, p: Pos) {
    for [dx, dy, dz] in DIRECTIONS {
        let neighbor = Pos {
            x: p.x + dx,
            y: p.y + dy,
            z: p.z + dz,
        };
        if !region.has_fluid(neighbor) {
            continue;
        }
        if let Some(state) = region.read(neighbor) {
            let soda = content
                .describe_state(state)
                .is_some_and(|desc| desc.split('[').next() == Some("alexscaves:purple_soda"));
            if !soda || riveriness(neighbor.x, neighbor.z) > RIVER * 0.5 {
                region.replace(neighbor, state, palette.cake);
            }
        }
    }
}

fn river(region: &mut Piece<'_>, palette: &Palette, floor: Pos, width: f64) -> bool {
    if width < RIVER {
        let waterline = plateau(floor.x, floor.z, 0, false) as i32;
        let depth = 3
            + ((1. - (width / RIVER).sqrt()) * 8.) as i32
            + (1.75 * surface_noise_2d([floor.x + 123, floor.z + 120], 10.)) as i32;
        let bed = floor.y - depth;
        if bed < waterline + 15 {
            for y in (bed..waterline + 15).rev() {
                put(
                    region,
                    Pos { y, ..floor },
                    if y < waterline {
                        palette.soda
                    } else {
                        palette.air[0]
                    },
                );
            }
            put(
                region,
                Pos {
                    y: bed - 1,
                    ..floor
                },
                palette.crumb,
            );
        } else {
            put(
                region,
                Pos {
                    y: waterline + 14,
                    ..floor
                },
                palette.crumb,
            );
        }
        true
    } else if width < BANK {
        let mut depth = 0;
        while depth < 2 + region.next_int(2).unwrap_or_default() {
            put(
                region,
                Pos {
                    y: floor.y - depth,
                    ..floor
                },
                palette.crumb,
            );
            depth += 1;
        }
        true
    } else {
        false
    }
}

fn decorate(region: &mut Piece<'_>, palette: &Palette, seed: i64, floor: Pos, width: f64) {
    let mut strata = 1 + region.next_int(2).unwrap_or_default();
    let line = f64::from(surface_noise_2d([floor.x + 1200, floor.z + 10222], 100.).abs());
    let road = f64::from(line.powi(3) as f32);
    let wet = river(region, palette, floor, width);
    let mut top = palette.frosting;
    let mut bottom = palette.crumb;
    if road < 0.001 {
        let normalized = cellular_spacing_2d(
            seed,
            f64::from(floor.x as f32 * 0.025),
            f64::from(floor.z as f32 * 0.025),
        ) * palette.road.len() as f64;
        let ring = normalized.fract();
        let edge = road >= 0.00025;
        bottom = palette.white;
        if wet {
            top = if edge {
                palette.gingerbread
            } else {
                palette.bricks
            };
            strata = 0;
        } else if edge || (ring > f64::from(0.45_f32) && ring < f64::from(0.65_f32)) {
            top = palette.white;
            strata = 0;
        } else {
            top = palette.road[((normalized + 0.5).floor() as usize).min(palette.road.len() - 1)];
            strata = 1;
        }
    }
    if !wet || road < 0.001 {
        put(region, floor, top);
    }
    if !wet {
        for depth in 1..=strata {
            put(
                region,
                Pos {
                    y: floor.y - depth,
                    ..floor
                },
                bottom,
            );
        }
    }
}

pub(super) fn carve(region: &mut Piece<'_>, context: PieceContext<'_>) {
    let Some((cave, top)) = context.payload.split_at_checked(CAVE_PAYLOAD_SIZE) else {
        return;
    };
    let (Some([corner_y, center_x, center_y, center_z, height, radius]), Ok(top)) =
        (caves::decode(cave), <[u8; 4]>::try_from(top))
    else {
        return;
    };
    let Some(content) = crate::CONTENT.get().copied() else {
        return;
    };
    static PALETTE: OnceLock<Option<Palette>> = OnceLock::new();
    let Some(palette) = PALETTE.get_or_init(|| Palette::load(content)) else {
        return;
    };
    if height <= 0 || radius <= 0 {
        return;
    }
    let [min, max] = context.bounds;
    let [chunk_min, chunk_max] = context.chunk_bounds;
    let bottom = corner_y.max(min.y).max(chunk_min.y);
    let top_y = (corner_y + CHUNK_SIZE - 1).min(max.y).min(chunk_max.y);
    let mut carved = false;
    for x in min.x.max(chunk_min.x)..=max.x.min(chunk_max.x) {
        for z in min.z.max(chunk_min.z)..=max.z.min(chunk_max.z) {
            let shape = Column::new(x, z, center_y, height, radius);
            let dist = f64::from(x - center_x).powi(2) + f64::from(z - center_z).powi(2);
            let mut floor = None;
            for y in (bottom.max(shape.bottom)..=top_y).rev() {
                let p = Pos { x, y, z };
                if shape.contains(y, center_y, height, dist)
                    && let Some(current) = region.read(p).filter(|&state| state != palette.bedrock)
                {
                    if current != palette.air[0] {
                        region.replace(p, current, palette.air[0]);
                    }
                    carve_neighbors(region, content, palette, p);
                    floor = Some(Pos { y: y - 1, ..p });
                    carved = true;
                }
            }
            if let Some(p) = floor
                && region
                    .read(p)
                    .is_some_and(|state| !palette.air.contains(&state))
            {
                decorate(region, palette, context.seed as i64, p, shape.riveriness);
            }
        }
    }
    if carved {
        region.fill_biome_sections(chunk_min.y, i32::from_le_bytes(top).min(chunk_max.y), BIOME);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candy_profile_admits_the_plateau_and_rejects_its_two_boundaries() {
        for [x, z] in [[0, 0], [12345, -6789], [-230_000, -7]] {
            let c = Column::new(x, z, CENTER_Y, HEIGHT, WIDTH);
            assert!(!c.contains(c.bottom - 1, CENTER_Y, HEIGHT, 0.));
            assert!(c.contains(c.bottom, CENTER_Y, HEIGHT, 0.));
            assert!(!c.contains(c.ceiling.ceil() as i32, CENTER_Y, HEIGHT, 0.));
            assert!(!c.contains(c.bottom, CENTER_Y, HEIGHT, 10_000_000.));
        }
    }

    #[test]
    fn step_quantization_keeps_the_java_nan_and_endpoint_behavior() {
        assert_eq!(stepped(f32::NAN, 5.), 0.);
        assert_eq!(stepped(0., 5.), 0.);
        assert_eq!(stepped(0.18, 5.), 0.2);
        assert_eq!(stepped(1.4, 5.), 1.);
    }
}
