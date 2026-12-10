use std::{collections::hash_map::RandomState, hash::BuildHasher};

use moddedmc_api::{
    content::World,
    effects::{Effects, ParticleOption},
    entities::Entities,
};

const VIEW_RANGE: f64 = 64.0;
const PARTICLE_COUNT: usize = 11;

// Corpse 1.1.22+26.3: the client spawns a line of large smoke with
// independent horizontal jitter, one quarter block above the body.
fn positions(
    [x, y, z]: [f64; 3],
    yaw: f32,
    mut jitter: impl FnMut() -> f64,
) -> [[f64; 3]; PARTICLE_COUNT] {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    std::array::from_fn(|i| {
        let d = i as f64 / 5.0 - 1.0;
        [x - sin * d + jitter(), y + 0.25, z + cos * d + jitter()]
    })
}

fn in_range(body: [f64; 3], viewer: [f64; 3]) -> bool {
    super::distance_squared(body, viewer) <= VIEW_RANGE * VIEW_RANGE
}

pub(crate) fn emit(
    effects: Effects,
    entities: Entities,
    world: World<'_>,
    position: [f64; 3],
    yaw: f32,
) {
    let random = RandomState::new();
    for viewer in entities.players(world) {
        let nearby = entities
            .with_entity(world, viewer, |entity| {
                entity
                    .view()
                    .is_some_and(|view| in_range(position, view.position))
            })
            .unwrap_or(false);
        if !nearby {
            continue;
        }
        let mut sample = 0_u32;
        let points = positions(position, yaw, || {
            sample += 1;
            let bits = random.hash_one((viewer, sample)) >> 11;
            bits as f64 / (1_u64 << 53) as f64 - 0.5
        });
        for point in points {
            effects.particles_with_options(
                world,
                "minecraft:large_smoke",
                point,
                [0.0; 3],
                0.0,
                0,
                ParticleOption::None,
                Some(viewer),
            );
        }
    }
}
