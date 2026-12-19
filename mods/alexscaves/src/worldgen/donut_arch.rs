//! Procedural 2.0.2 Donut Arches: an asymmetric hollow ring and native candy sprinkles.

use std::sync::OnceLock;

use moddedmc_api::{
    Pos,
    abi::ProceduralStructureStart,
    content::Content,
    worldgen_procedural_structures::{Piece, PieceContext, Start},
};

use super::{
    cake_cave,
    caves::{CHUNK_SIZE, smooth_min},
    noise::{cellular_point_3d, surface_noise, surface_noise_2d},
};

// The 2.0.2 placement JSON writes salt 22,331,293,834. The release
// JsonOps/Codec.INT calls Number.intValue(), making the actual salt 856,457,354.
pub(super) const ID: &str = "alexscaves:donut_arch";
const Y: i32 = -30;
const SIDES: [[i32; 3]; 4] = [[0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0]];
const COLORS: [&str; 10] = [
    "alexscaves:rock_candy_red",
    "alexscaves:rock_candy_purple",
    "alexscaves:rock_candy_yellow",
    "alexscaves:rock_candy_light_blue",
    "alexscaves:rock_candy_orange",
    "alexscaves:rock_candy_lime",
    "alexscaves:rock_candy_green",
    "alexscaves:rock_candy_blue",
    "alexscaves:rock_candy_magenta",
    "alexscaves:rock_candy_pink",
];
const FROSTING: [&str; 3] = [
    "alexscaves:block_of_frosting",
    "alexscaves:block_of_vanilla_frosting",
    "alexscaves:block_of_chocolate_frosting",
];

#[derive(Clone, Copy)]
struct Shape {
    center: Pos,
    direction: u8,
    width: u8,
    frosting: u8,
}

impl Shape {
    fn bytes(self) -> [u8; 15] {
        let mut out = [0; 15];
        for (i, n) in [self.center.x, self.center.y, self.center.z]
            .into_iter()
            .enumerate()
        {
            out[4 * i..4 * i + 4].copy_from_slice(&n.to_le_bytes());
        }
        out[12..].copy_from_slice(&[self.direction, self.width, self.frosting]);
        out
    }

    fn read(data: &[u8]) -> Option<Self> {
        let (
            &[
                x0,
                x1,
                x2,
                x3,
                y0,
                y1,
                y2,
                y3,
                z0,
                z1,
                z2,
                z3,
                direction,
                width,
                frosting,
            ],
            [],
        ) = data.split_first_chunk::<15>()?
        else {
            return None;
        };
        if direction >= 4 || !matches!(width, 0 | 16 | 32) || frosting >= 3 {
            return None;
        }
        Some(Self {
            center: Pos {
                x: i32::from_le_bytes([x0, x1, x2, x3]),
                y: i32::from_le_bytes([y0, y1, y2, y3]),
                z: i32::from_le_bytes([z0, z1, z2, z3]),
            },
            direction,
            width,
            frosting,
        })
    }
}

fn extent(region: &mut Start<'_>, p: Pos, [dx, dy, dz]: [i32; 3], limit: i32) -> i32 {
    for steps in (0..limit).step_by(CHUNK_SIZE as usize) {
        let at = Pos {
            x: (p.x + dx * steps) >> 2,
            y: (p.y + dy * steps) >> 2,
            z: (p.z + dz * steps) >> 2,
        };
        if region.biome(at) != Some(cake_cave::BIOME) {
            return steps;
        }
    }
    limit
}

pub(super) fn start(region: &mut Start<'_>, context: ProceduralStructureStart) -> Option<Pos> {
    let x = context.chunk_x.checked_mul(CHUNK_SIZE)?;
    let z = context.chunk_z.checked_mul(CHUNK_SIZE)?;
    let center = Pos { x, y: Y, z };
    if region.biome(Pos {
        x: (x + 8) >> 2,
        y: Y >> 2,
        z: (z + 8) >> 2,
    }) != Some(cake_cave::BIOME)
    {
        return None;
    }
    let mut random =
        super::noise::FeatureRandom::new(context.seed, context.chunk_x, context.chunk_z);
    let above = extent(region, center, [0, 1, 0], 25);
    let below = extent(region, center, [0, -1, 0], 16);
    let center = Pos {
        y: Y - below + 5 + random.next_int(above.max(10)),
        ..center
    };
    let direction = random.next_int(4) as u8;
    let east = (usize::from(direction) + 1) & 3;
    let west = (usize::from(direction) + 3) & 3;
    let half_columns = (extent(region, center, SIDES[east], 32)
        + extent(region, center, SIDES[west], 32))
        / 2
        / CHUNK_SIZE;
    let shape = Shape {
        center,
        direction,
        width: (half_columns * CHUNK_SIZE) as u8,
        frosting: random.next_int(3) as u8,
    };
    let [dx, _, dz] = SIDES[usize::from(direction)];
    let shape_bytes = shape.bytes();
    let mut added = false;
    for horizontal in -half_columns..=half_columns {
        for vertical in -half_columns..=half_columns {
            let corner = Pos {
                x: center.x + dx * horizontal * CHUNK_SIZE,
                y: center.y + vertical * CHUNK_SIZE,
                z: center.z + dz * horizontal * CHUNK_SIZE,
            };
            let mut payload = [0; 19];
            payload[..15].copy_from_slice(&shape_bytes);
            payload[15..].copy_from_slice(&corner.y.to_le_bytes());
            added |= region.add_piece(
                Pos {
                    y: (corner.y - 2).max(context.bottom_y),
                    ..corner
                },
                Pos {
                    x: corner.x + 15,
                    y: (corner.y + CHUNK_SIZE).min(context.top_y - 1),
                    z: corner.z + 15,
                },
                &payload,
            );
        }
    }
    added.then_some(Pos {
        x: x + 8,
        y: Y,
        z: z + 8,
    })
}

fn frosting_depth(direction: u8, x: i32, z: i32) -> i32 {
    match direction {
        0 => -x,
        1 => z,
        2 => x,
        _ => -z,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Surface {
    Dough,
    Frosting,
}

fn slice(shape: Shape, p: Pos) -> Option<Surface> {
    let center = shape.center;
    let [dx, dz] = [p.x - (center.x + 8), p.z - (center.z + 8)];
    let axis_x = shape.direction & 1 != 0;
    let (in_plane, thickness, world_thickness) = if axis_x { (dx, dz, p.z) } else { (dz, dx, p.x) };
    let thickness = f64::from(thickness.abs());
    let sample = |scale| (f64::from(surface_noise_2d([world_thickness, p.y], scale)) + 1.) * 0.5;
    let max_thickness = 15. - 4. * sample(20.);
    if thickness >= max_thickness {
        return None;
    }
    let coarse = sample(10.);
    let iced = f64::from(frosting_depth(shape.direction, dx, dz)) >= 2. + 4. * coarse;
    let cut = if iced { 0. } else { 25. };
    // The original Vec3i distance is measured from the center of this voxel.
    let radial =
        (f64::from(in_plane) + 0.5).powi(2) + (f64::from(p.y - center.y) + 0.5).powi(2) + 0.25;
    let falloff = smooth_min((thickness / max_thickness).powi(2) as f32, 1., 0.3);
    let width = f64::from(shape.width);
    let outer = (width.powi(2) - cut) * f64::from(1. - falloff);
    let inner = ((0.6 * width).powi(2) + cut) * f64::from(falloff + 0.5);
    (radial < outer && radial > inner).then_some(if iced {
        Surface::Frosting
    } else {
        Surface::Dough
    })
}

struct Palette {
    bedrock: u32,
    dough: u32,
    icing: [u32; 3],
    sprinkles: [u32; 10],
}

fn palette(content: Content) -> Option<Palette> {
    fn load<const N: usize>(content: Content, names: [&str; N]) -> Option<[u32; N]> {
        let mut states = [0; N];
        for (state, name) in states.iter_mut().zip(names) {
            *state = content.state(name)?;
        }
        Some(states)
    }
    Some(Palette {
        bedrock: content.state("minecraft:bedrock")?,
        dough: content.state("alexscaves:dough_block")?,
        icing: load(content, FROSTING)?,
        sprinkles: load(content, COLORS)?,
    })
}

fn sprinkle(seed: u64, pos: Pos) -> Option<usize> {
    let xy = [pos.x, pos.y, pos.z].map(|n| f64::from(n as f32 * 0.3));
    let (distance, hash) = cellular_point_3d(seed, xy);
    if distance >= 0.5
        || f64::from(surface_noise([pos.x + 3334, pos.y - 200, pos.z + 22223], 1.).abs()) >= 0.1
    {
        return None;
    }
    Some((((hash + 1.) * 0.5 * COLORS.len() as f64) as usize).min(COLORS.len() - 1))
}

pub(super) fn place(piece: &mut Piece<'_>, context: PieceContext<'_>) {
    let Some((shape, band)) = context.payload.split_at_checked(15) else {
        return;
    };
    let (Some(shape), Ok(band)) = (Shape::read(shape), <[u8; 4]>::try_from(band)) else {
        return;
    };
    let band = i32::from_le_bytes(band);
    let Some(content) = crate::CONTENT.get().copied() else {
        return;
    };
    static PALETTE: OnceLock<Option<Palette>> = OnceLock::new();
    let Some(palette) = PALETTE.get_or_init(|| palette(content)) else {
        return;
    };
    let [min, max] = context.bounds;
    let [lo, hi] = context.chunk_bounds;
    for x in min.x.max(lo.x)..=max.x.min(hi.x) {
        for z in min.z.max(lo.z)..=max.z.min(hi.z) {
            // The structure box has two lower and one upper padding cells;
            // only the original 16 unpadded template rows may emit blocks.
            for y in (min.y.max(lo.y).max(band)..=max.y.min(hi.y).min(band + 15)).rev() {
                let p = Pos { x, y, z };
                let Some(surface) = slice(shape, p) else {
                    continue;
                };
                let next = match surface {
                    Surface::Dough => palette.dough,
                    Surface::Frosting => sprinkle(context.seed, p)
                        .map_or(palette.icing[usize::from(shape.frosting)], |i| {
                            palette.sprinkles[i]
                        }),
                };
                if let Some(state) = piece
                    .read(p)
                    .filter(|&state| state != palette.bedrock && state != next)
                {
                    piece.replace(p, state, next);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_released_shape_leaves_an_open_middle_and_frosts_one_face() {
        let shape = Shape {
            center: Pos { x: 0, y: -30, z: 0 },
            direction: 1,
            width: 16,
            frosting: 0,
        };
        assert_eq!(slice(shape, Pos { x: 8, y: -30, z: 8 }), None);
        assert_eq!(
            slice(
                shape,
                Pos {
                    x: 20,
                    y: -30,
                    z: 8
                }
            ),
            Some(Surface::Dough)
        );
        assert_eq!(
            slice(
                shape,
                Pos {
                    x: 20,
                    y: -30,
                    z: 14
                }
            ),
            Some(Surface::Frosting)
        );
        assert_eq!(
            slice(
                shape,
                Pos {
                    x: 32,
                    y: -30,
                    z: 14
                }
            ),
            None
        );
    }
}
