use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::ProceduralStructureStart,
    worldgen_procedural_structures::{
        FloorContext, FloorPlan, Piece, PieceContext, Start, Structures,
    },
};

use super::{
    abyssal_ruins, cabins, cake_cave, dino_bowl, donut_arch, ferrocave, gingerbread_town,
    licowitch_tower, ocean_trench, soda_bottle, volcano,
};

const CABIN_TAG: u64 = 2;
const RUINS_TAG: u64 = 3;
const TRENCH_TAG: u64 = 4;
const CAKE_CAVE_TAG: u64 = 5;
const SODA_BOTTLE_TAG: u64 = 6;
const DONUT_ARCH_TAG: u64 = 7;
const LICOWITCH_TOWER_TAG: u64 = 8;
const VOLCANO_TAG: u64 = 9;
const GINGERBREAD_TOWN_TAG: u64 = 10;

const DINO_BOWL_TAG: u64 = 1;
pub(super) const CHUNK_SIZE: i32 = 16;
const CEILING: i32 = 320;
pub(super) const DIRECTIONS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
pub(super) const CAVE_PAYLOAD_SIZE: usize = 25;

pub(crate) fn register(
    structures: Structures,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    structures.register(registry, ferrocave::ID, 0, start, carve)?;
    structures.register(registry, dino_bowl::ID, DINO_BOWL_TAG, start, carve)?;
    structures.register(registry, cabins::ID, CABIN_TAG, start, carve)?;
    structures.register(registry, abyssal_ruins::ID, RUINS_TAG, start, carve)?;
    structures.register(registry, ocean_trench::ID, TRENCH_TAG, start, carve)?;
    structures.register(
        registry,
        volcano::ID,
        VOLCANO_TAG,
        volcano::start,
        volcano::place,
    )?;
    structures
        .require_terrain_solid()
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    structures.register(
        registry,
        gingerbread_town::ID,
        GINGERBREAD_TOWN_TAG,
        start,
        carve,
    )?;
    let prepared = structures
        .require_prepared_floors()
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    // Cake's original raw_generation writes precede Soda's immutable terrain read.
    prepared.register_raw_terrain(registry, cake_cave::ID, CAKE_CAVE_TAG, start, carve)?;
    structures.register(registry, donut_arch::ID, DONUT_ARCH_TAG, start, carve)?;
    structures.register(
        registry,
        licowitch_tower::ID,
        LICOWITCH_TOWER_TAG,
        start,
        carve,
    )?;
    prepared.register(
        registry,
        soda_bottle::ID,
        SODA_BOTTLE_TAG,
        start,
        carve,
        prepare,
    )
}

fn prepare(plan: &mut FloorPlan<'_>, context: FloorContext<'_>) -> Option<i32> {
    match context.tag {
        SODA_BOTTLE_TAG => soda_bottle::prepare(plan, context),
        _ => None,
    }
}

fn start(region: &mut Start<'_>, context: ProceduralStructureStart) -> Option<Pos> {
    match context.tag {
        DINO_BOWL_TAG => dino_bowl::start(region, context),
        CABIN_TAG => cabins::start(region, context),
        RUINS_TAG => abyssal_ruins::start(region, context),
        TRENCH_TAG => ocean_trench::start(region, context),
        CAKE_CAVE_TAG => cake_cave::start(region, context),
        DONUT_ARCH_TAG => donut_arch::start(region, context),
        SODA_BOTTLE_TAG => soda_bottle::start(region, context),
        LICOWITCH_TOWER_TAG => licowitch_tower::start(region, context),
        GINGERBREAD_TOWN_TAG => gingerbread_town::start(region, context),
        _ => ferrocave::start(region, context),
    }
}

fn carve(region: &mut Piece<'_>, context: PieceContext<'_>) {
    match context.tag {
        DINO_BOWL_TAG => dino_bowl::carve(region, context),
        CABIN_TAG => cabins::place(region, context),
        RUINS_TAG => abyssal_ruins::place(region, context),
        TRENCH_TAG => ocean_trench::carve(region, context),
        CAKE_CAVE_TAG => cake_cave::carve(region, context),
        DONUT_ARCH_TAG => donut_arch::place(region, context),
        SODA_BOTTLE_TAG => soda_bottle::place(region, context),
        LICOWITCH_TOWER_TAG => licowitch_tower::place(region, context),
        GINGERBREAD_TOWN_TAG => gingerbread_town::place(region, context),
        _ => ferrocave::carve(region, context),
    }
}

// Both authored town/tower starts require all sampled Candy Cavity quarts
// around chunk offset (9, 9) at absolute Y=-30; neither queries loaded chunks.
pub(super) fn candy_plateau_site(region: &mut Start<'_>, x: i32, z: i32) -> bool {
    (((x + 9 - 20) >> 2)..=((x + 9 + 20) >> 2)).all(|qx| {
        (((z + 9 - 20) >> 2)..=((z + 9 + 20) >> 2)).all(|qz| {
            region.biome(Pos {
                x: qx,
                y: -30 >> 2,
                z: qz,
            }) == Some(cake_cave::BIOME)
        })
    })
}

pub(super) fn add_pieces(
    region: &mut Start<'_>,
    context: ProceduralStructureStart,
    center: Pos,
    extents: [i32; 2],
    biome: &str,
    biome_top: Option<i32>,
) -> bool {
    add_padded_pieces(region, context, center, extents, biome, biome_top, [2, 1])
}

/// Allow an owning cave slice to finish a bounded rim or river that crosses its
/// vertical segment, while leaving the existing ore and other cave margins unchanged.
pub(super) fn add_padded_pieces(
    region: &mut Start<'_>,
    context: ProceduralStructureStart,
    center: Pos,
    [max_height, max_width]: [i32; 2],
    biome: &str,
    biome_top: Option<i32>,
    [lower_padding, upper_padding]: [i32; 2],
) -> bool {
    let above = biome_distance(region, center, DIRECTIONS[1], max_height, biome) - 5;
    let below = biome_distance(region, center, DIRECTIONS[0], max_height, biome) - 5;
    let ground = Pos {
        y: center.y - below + 2,
        ..center
    };
    let width = DIRECTIONS[2..]
        .iter()
        .map(|&direction| biome_distance(region, ground, direction, max_width, biome))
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
                let corner_x = center.x + chunk_x * CHUNK_SIZE;
                let corner_y = center.y + chunk_y * CHUNK_SIZE;
                let corner_z = center.z + chunk_z * CHUNK_SIZE;
                let min = Pos {
                    x: corner_x,
                    y: (corner_y - lower_padding).max(context.bottom_y),
                    z: corner_z,
                };
                let max = Pos {
                    x: corner_x + CHUNK_SIZE - 1,
                    y: (corner_y + CHUNK_SIZE - 1 + upper_padding).min(context.top_y - 1),
                    z: corner_z + CHUNK_SIZE - 1,
                };
                let mut payload = [0; CAVE_PAYLOAD_SIZE + 4];
                payload[0] = 1;
                let (words, _) = payload[1..CAVE_PAYLOAD_SIZE].as_chunks_mut::<4>();
                for (word, value) in words
                    .iter_mut()
                    .zip([corner_y, center.x, center.y, center.z, height, width])
                {
                    *word = value.to_le_bytes();
                }
                let len = if let Some(top) = biome_top {
                    payload[CAVE_PAYLOAD_SIZE..].copy_from_slice(&top.to_le_bytes());
                    payload.len()
                } else {
                    CAVE_PAYLOAD_SIZE
                };
                if min.y <= max.y && !region.add_piece(min, max, &payload[..len]) {
                    return false;
                }
            }
        }
    }
    true
}

pub(super) fn div_ceil(value: i32, divisor: i32) -> i32 {
    -(-value).div_euclid(divisor)
}

pub(super) fn biome_distance(
    region: &mut Start<'_>,
    center: Pos,
    [dx, dy, dz]: [i32; 3],
    max: i32,
    biome: &str,
) -> i32 {
    let mut distance = 0;
    while distance < max
        && region.biome(Pos {
            x: (center.x + distance * dx) >> 2,
            y: (center.y + distance * dy) >> 2,
            z: (center.z + distance * dz) >> 2,
        }) == Some(biome)
    {
        distance += CHUNK_SIZE;
    }
    distance.min(max)
}

pub(super) fn decode(payload: &[u8]) -> Option<[i32; 6]> {
    let [1, bytes @ ..] = payload else {
        return None;
    };
    let (words, []) = bytes.as_chunks::<4>() else {
        return None;
    };
    Some(
        <[[u8; 4]; 6]>::try_from(words)
            .ok()?
            .map(i32::from_le_bytes),
    )
}

pub(crate) fn smooth_min(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}
