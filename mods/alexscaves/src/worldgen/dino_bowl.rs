use std::sync::OnceLock;

use moddedmc_api::{
    Pos,
    abi::ProceduralStructureStart,
    tags,
    worldgen_procedural_structures::{Piece, PieceContext, Start},
};

use super::{
    PRIMORDIAL_CAVES,
    caves::{self, CAVE_PAYLOAD_SIZE, CHUNK_SIZE, DIRECTIONS, smooth_min},
    noise::surface_noise,
};

pub(super) const ID: &str = "alexscaves:dino_bowl";
const BOWL_Y_CENTER: i32 = -1;
const BOWL_HEIGHT_RADIUS: i32 = 80;
const BOWL_WIDTH_RADIUS: i32 = 100;
const BIOME_BELOW_SEA_LEVEL: i32 = 32;
const REPLACE_BIOME_STEP: i32 = 8;

pub(super) fn start(region: &mut Start<'_>, context: ProceduralStructureStart) -> Option<Pos> {
    let center = Pos {
        x: context.chunk_x * CHUNK_SIZE,
        y: BOWL_Y_CENTER,
        z: context.chunk_z * CHUNK_SIZE,
    };
    caves::add_pieces(
        region,
        context,
        center,
        [BOWL_HEIGHT_RADIUS, BOWL_WIDTH_RADIUS],
        PRIMORDIAL_CAVES,
        Some(context.sea_level - BIOME_BELOW_SEA_LEVEL - REPLACE_BIOME_STEP),
    )
    .then_some(Pos {
        x: center.x + CHUNK_SIZE / 2,
        z: center.z + CHUNK_SIZE / 2,
        ..center
    })
}

pub(super) fn carve(region: &mut Piece<'_>, context: PieceContext<'_>) {
    let Some((cave, biome)) = context.payload.split_at_checked(CAVE_PAYLOAD_SIZE) else {
        return;
    };
    let (Some([corner_y, cx, cy, cz, height, radius]), Ok(biome)) =
        (caves::decode(cave), <[u8; 4]>::try_from(biome))
    else {
        return;
    };
    if height == 0 || radius == 0 {
        return;
    }
    let (Some(content), Ok(tags)) = (crate::CONTENT.get(), tags::require()) else {
        return;
    };
    static STATES: OnceLock<[Option<u32>; 7]> = OnceLock::new();
    let [
        Some(air),
        Some(cave_air),
        Some(void_air),
        Some(bedrock),
        Some(sandstone),
        Some(grass),
        Some(dirt),
    ] = *STATES.get_or_init(|| {
        [
            "minecraft:air",
            "minecraft:cave_air",
            "minecraft:void_air",
            "minecraft:bedrock",
            "minecraft:sandstone",
            "minecraft:grass_block",
            "minecraft:dirt",
        ]
        .map(|id| content.state(id))
    })
    else {
        return;
    };
    let [min, max] = context.bounds;
    let [chunk_min, chunk_max] = context.chunk_bounds;
    let bottom = corner_y.max(min.y).max(chunk_min.y);
    let top = (corner_y + CHUNK_SIZE - 1).min(max.y).min(chunk_max.y);
    let mut carved = false;
    for x in min.x.max(chunk_min.x)..=max.x.min(chunk_max.x) {
        for z in min.z.max(chunk_min.z)..=max.z.min(chunk_max.z) {
            let mut floor = None;
            for y in (bottom..=top).rev() {
                let pos = Pos { x, y, z };
                if !in_circle(
                    pos,
                    Pos {
                        x: cx,
                        y: cy,
                        z: cz,
                    },
                    height,
                    radius,
                ) {
                    continue;
                }
                let Some(current) = region.read(pos).filter(|&state| state != bedrock) else {
                    continue;
                };
                carved = true;
                region.replace(pos, current, cave_air);
                for [dx, dy, dz] in DIRECTIONS {
                    let neighbor = Pos {
                        x: x + dx,
                        y: y + dy,
                        z: z + dz,
                    };
                    if region.has_fluid(neighbor)
                        && let Some(fluid) = region.read(neighbor)
                    {
                        region.replace(neighbor, fluid, sandstone);
                    }
                }
                floor = Some(Pos { y: y - 1, ..pos });
            }
            if let Some(mut pos) = floor
                && let Some(state) = region.read(pos)
                && ![air, cave_air, void_air].contains(&state)
                && !content.describe_state(state).is_some_and(|id| {
                    tags.contains(
                        "block",
                        "alexscaves:volcano_blocks",
                        id.split('[').next().unwrap_or(&id),
                    )
                })
            {
                region.replace(pos, state, grass);
                let mut depth = 0;
                // The release draws the layer limit on every pass.
                while depth < 1 + region.next_int(2).unwrap_or_default() {
                    pos.y -= 1;
                    if let Some(state) = region.read(pos) {
                        region.replace(pos, state, dirt);
                    }
                    depth += 1;
                }
            }
        }
    }
    if carved {
        region.fill_biome_sections(
            chunk_min.y,
            i32::from_le_bytes(biome).min(chunk_max.y),
            PRIMORDIAL_CAVES,
        );
    }
}

fn in_circle(pos: Pos, center: Pos, height: i32, radius: i32) -> bool {
    let wall = (surface_noise([pos.x, (pos.y as f32 * 0.1) as i32, pos.z], 40.0) + 1.0) * 0.5;
    let vertical = smooth_min(
        1.0 - (center.y - pos.y).abs() as f32 / (height as f32 * 0.5),
        1.0,
        0.3,
    );
    let distance = f64::from(pos.x - center.x).powi(2) + f64::from(pos.z - center.z).powi(2);
    distance < f64::from(vertical) * f64::from(radius as f32 * wall) * f64::from(radius)
}
