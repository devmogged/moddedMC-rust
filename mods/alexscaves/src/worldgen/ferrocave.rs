use std::sync::OnceLock;

use moddedmc_api::{
    Pos,
    abi::ProceduralStructureStart,
    worldgen_procedural_structures::{Piece, PieceContext, Start},
};

use super::{
    MAGNETIC_CAVES,
    caves::{self, CHUNK_SIZE, DIRECTIONS, smooth_min},
    noise::surface_noise,
};

pub(super) const ID: &str = "alexscaves:ferrocave";

pub(super) fn start(region: &mut Start<'_>, context: ProceduralStructureStart) -> Option<Pos> {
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
    caves::add_pieces(
        region,
        context,
        center,
        [max_height, max_width],
        MAGNETIC_CAVES,
        None,
    )
    .then_some(Pos {
        x: x + 8,
        y: start_y,
        z: z + 8,
    })
}

pub(super) fn carve(region: &mut Piece<'_>, context: PieceContext<'_>) {
    let Some([corner_y, cx, cy, cz, height, radius]) = caves::decode(context.payload) else {
        return;
    };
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
