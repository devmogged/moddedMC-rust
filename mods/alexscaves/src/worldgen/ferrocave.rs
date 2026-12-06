use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::ProceduralStructureStart,
    worldgen_procedural_structures::{Piece, PieceContext, Start, Structures},
};

use super::{MAGNETIC_CAVES, noise::surface_noise};

const ID: &str = "alexscaves:ferrocave";
const CHUNK_SIZE: i32 = 16;
const CEILING: i32 = 320;
const DIRECTIONS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

pub(crate) fn register(
    structures: Structures,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    structures.register(registry, ID, 0, start, carve)
}

fn start(region: &mut Start<'_>, context: ProceduralStructureStart) -> Option<Pos> {
    let x = context.chunk_x * CHUNK_SIZE;
    let z = context.chunk_z * CHUNK_SIZE;
    let start_y = region.next_int(40)? - 20;
    // The Java generation stub and its piece builder consume separate height draws.
    let center = Pos {
        x,
        y: region.next_int(40)? - 20,
        z,
    };
    let max_height = 80 + region.next_int(25)?;
    let max_width = 45 + region.next_int(25)?;
    let above = biome_distance(region, center, DIRECTIONS[1], max_height) - 5;
    let below = biome_distance(region, center, DIRECTIONS[0], max_height) - 5;
    let ground = Pos {
        y: center.y - below + 2,
        ..center
    };
    let width = DIRECTIONS[2..]
        .iter()
        .map(|direction| biome_distance(region, ground, *direction, max_width))
        .sum::<i32>()
        / 4;
    let height = (above + below) / 2;
    let width_chunks = div_ceil(width + CHUNK_SIZE, CHUNK_SIZE * 2) + 2;
    let height_chunks = div_ceil(height + CHUNK_SIZE, CHUNK_SIZE * 2);
    let bottom_chunk = div_ceil(context.bottom_y, CHUNK_SIZE);
    let top_chunk = CEILING / CHUNK_SIZE;
    for chunk_x in -width_chunks..=width_chunks {
        for chunk_z in -width_chunks..=width_chunks {
            for chunk_y in (-height_chunks).max(bottom_chunk)..=height_chunks.min(top_chunk) {
                let corner_x = x + chunk_x * CHUNK_SIZE;
                let corner_y = center.y + chunk_y * CHUNK_SIZE;
                let corner_z = z + chunk_z * CHUNK_SIZE;
                let min = Pos {
                    x: corner_x,
                    y: (corner_y - 2).max(context.bottom_y),
                    z: corner_z,
                };
                let max = Pos {
                    x: corner_x + CHUNK_SIZE - 1,
                    y: (corner_y + CHUNK_SIZE).min(context.top_y - 1),
                    z: corner_z + CHUNK_SIZE - 1,
                };
                if min.y <= max.y
                    && !region.add_piece(min, max, &encode(corner_y, center, height, width))
                {
                    return None;
                }
            }
        }
    }
    Some(Pos {
        x: x + 8,
        y: start_y,
        z: z + 8,
    })
}

fn div_ceil(value: i32, divisor: i32) -> i32 {
    -(-value).div_euclid(divisor)
}

fn biome_distance(region: &mut Start<'_>, center: Pos, [dx, dy, dz]: [i32; 3], max: i32) -> i32 {
    let mut distance = 0;
    while distance < max
        && region.biome(Pos {
            x: (center.x + distance * dx) >> 2,
            y: (center.y + distance * dy) >> 2,
            z: (center.z + distance * dz) >> 2,
        }) == Some(MAGNETIC_CAVES)
    {
        distance += CHUNK_SIZE;
    }
    distance.min(max)
}

fn encode(y: i32, center: Pos, height: i32, width: i32) -> [u8; 25] {
    let mut bytes = [0; 25];
    bytes[0] = 1;
    let (words, _) = bytes[1..].as_chunks_mut::<4>();
    for (word, value) in words
        .iter_mut()
        .zip([y, center.x, center.y, center.z, height, width])
    {
        *word = value.to_le_bytes();
    }
    bytes
}

fn carve(region: &mut Piece<'_>, context: PieceContext<'_>) {
    let [1, bytes @ ..] = context.payload else {
        return;
    };
    let (words, remainder) = bytes.as_chunks::<4>();
    let Ok(words) = <[[u8; 4]; 6]>::try_from(words) else {
        return;
    };
    if !remainder.is_empty() {
        return;
    }
    let [corner_y, cx, cy, cz, height, radius] = words.map(i32::from_le_bytes);
    if height == 0 || radius == 0 {
        return;
    }
    let Some(content) = crate::CONTENT.get() else {
        return;
    };
    static STATES: OnceLock<[Option<u32>; 3]> = OnceLock::new();
    let [Some(air), Some(bedrock), Some(galena)] = *STATES.get_or_init(|| {
        [
            "minecraft:cave_air",
            "minecraft:bedrock",
            "alexscaves:galena",
        ]
        .map(|id| content.state(id))
    }) else {
        return;
    };
    let [min, max] = context.bounds;
    let [chunk_min, chunk_max] = context.chunk_bounds;
    for x in min.x.max(chunk_min.x)..=max.x.min(chunk_max.x) {
        for z in min.z.max(chunk_min.z)..=max.z.min(chunk_max.z) {
            let bottom = corner_y.max(min.y).max(chunk_min.y);
            let top = (corner_y + CHUNK_SIZE - 1).min(max.y).min(chunk_max.y);
            for y in (bottom..=top).rev() {
                let pos = Pos { x, y, z };
                if !in_cave([x, y, z], [cx, cy, cz], height, radius) {
                    continue;
                }
                let Some(current) = region.read(pos).filter(|&state| state != bedrock) else {
                    continue;
                };
                region.replace(pos, current, air);
                for [dx, dy, dz] in DIRECTIONS {
                    let neighbor = Pos {
                        x: x + dx,
                        y: y + dy,
                        z: z + dz,
                    };
                    if region.has_fluid(neighbor)
                        && let Some(fluid) = region.read(neighbor)
                    {
                        region.replace(neighbor, fluid, galena);
                    }
                }
            }
        }
    }
}

fn in_cave([x, y, z]: [i32; 3], [cx, cy, cz]: [i32; 3], height: i32, radius: i32) -> bool {
    let warp = (surface_noise([x, y, z], 30.0) + 1.0) * 0.5;
    let detail = surface_noise([x - 1200, y + 100, z + 120], 10.0) * 0.15;
    let width = f64::from(smooth_min(warp + detail, 1.0, 0.1));
    let vertical = f64::from(smooth_min(
        1.0 - (cy - y).abs() as f32 / (height as f32 * 0.5),
        1.0,
        0.3,
    ));
    let distance = f64::from(x - cx).powi(2) + f64::from(z - cz).powi(2);
    let radius = f64::from(radius);
    if distance >= vertical * (radius * width) * radius {
        return false;
    }
    let orb = surface_noise([x + 400, y + 40, z - 600], 20.0);
    orb > -0.5 || orb < -0.75
}

fn smooth_min(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}
