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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eleven_particles_follow_death_yaw_and_body_height() {
        let body = [10.0, 20.0, 30.0];
        let south = positions(body, 0.0, || 0.0);
        assert_eq!(south.len(), 11);
        assert_eq!(south[0], [10.0, 20.25, 29.0]);
        assert_eq!(south[5], [10.0, 20.25, 30.0]);
        assert_eq!(south[10], [10.0, 20.25, 31.0]);

        let west = positions(body, 90.0, || 0.0);
        assert!((west[0][0] - 11.0).abs() < 1e-12);
        assert!((west[10][0] - 9.0).abs() < 1e-12);
        assert!((west[0][2] - 30.0).abs() < 1e-12);
    }

    #[test]
    fn jitter_is_horizontal_and_independent() {
        let mut samples = [-0.5, 0.49].into_iter().cycle();
        let points = positions([0.0; 3], 0.0, || samples.next().unwrap());
        assert_eq!(points[5], [-0.5, 0.25, 0.49]);
    }

    #[test]
    fn viewer_range_is_inclusive_and_three_dimensional() {
        assert!(in_range([0.0; 3], [64.0, 0.0, 0.0]));
        assert!(!in_range([0.0; 3], [64.01, 0.0, 0.0]));
        assert!(!in_range([0.0; 3], [0.0, 65.0, 0.0]));
    }
}
