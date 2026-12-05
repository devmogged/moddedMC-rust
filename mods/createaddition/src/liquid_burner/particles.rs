//! Release burner particle positions and motion. The source emits locally on
//! each client; the native projection sends bounded nearby-viewer packets.
use super::{EFFECTS, Heat, Spec};
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{Content, World, WorldExtension},
    effects::ParticleOption,
    entities::{self, Entities, EntitiesExtension},
};
use std::{collections::hash_map::RandomState, hash::BuildHasher, sync::OnceLock};

static ENTITIES: OnceLock<Entities> = OnceLock::new();
const RADIUS: f64 = 32.;

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::CollisionShape)?;
    if let Some(effects) = EFFECTS.get() {
        effects.require_particle_options()?;
    }
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Players)?;
    entities.require_extension(EntitiesExtension::Movement)?;
    let _ = ENTITIES.set(entities);
    Ok(())
}

#[derive(Clone, Copy, Debug)]
struct Particle {
    kind: &'static str,
    position: [f64; 3],
    motion: [f64; 3],
}

struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / ((1u64 << 53) as f64)
    }
    fn offset(&mut self, radius: f64) -> f64 {
        (self.unit() * 2. - 1.) * radius
    }
    fn direction(&mut self) -> [f64; 3] {
        let v = [self.offset(0.5), self.offset(0.5) * 0.25, self.offset(0.5)];
        let length = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        if length < 1e-12 {
            [1., 0., 0.]
        } else {
            v.map(|x| x / length)
        }
    }
}

fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5)
}
fn flame(soul: bool) -> &'static str {
    if soul {
        "minecraft:soul_fire_flame"
    } else {
        "minecraft:flame"
    }
}

fn ambient(pos: Pos, heat: Heat, empty: bool, rng: &mut Random) -> [Option<Particle>; 2] {
    if heat == Heat::None {
        return [None; 2];
    }
    let c = center(pos);
    let smoke_pos = [c[0] + rng.offset(0.125), c[1], c[2] + rng.offset(0.125)];
    let smoke = (rng.next().is_multiple_of(3)).then_some(Particle {
        kind: "minecraft:large_smoke",
        position: smoke_pos,
        motion: [0.; 3],
    });
    if !rng.next().is_multiple_of(2) || heat == Heat::Smouldering {
        return [smoke, None];
    }
    let motion = if empty { 0.0625 } else { rng.unit() * 0.0125 };
    let direction = rng.direction();
    let distance = if empty { 0.25 } else { 0.5 } + rng.unit() * 0.125;
    let mut position = std::array::from_fn(|i| c[i] + direction[i] * distance);
    position[1] += 0.5;
    [
        smoke,
        Some(Particle {
            kind: flame(heat == Heat::Seething),
            position,
            motion: [0., motion, 0.],
        }),
    ]
}

fn burst_particles(pos: Pos, soul: bool, rng: &mut Random) -> [Particle; 20] {
    let c = center(pos);
    std::array::from_fn(|_| {
        let direction = rng.direction();
        let distance = 0.5 + rng.unit() * 0.125;
        let mut position = std::array::from_fn(|i| c[i] + direction[i] * distance);
        position[1] += 0.125;
        Particle {
            kind: flame(soul),
            position,
            motion: direction.map(|v| v / 32.),
        }
    })
}

fn viewers(world: World<'_>) -> Vec<(i32, [f64; 3])> {
    let Some(entities) = ENTITIES.get() else {
        return Vec::new();
    };
    entities
        .players(world)
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |entity| {
                    entity.view().map(|view| (id, view.position))
                })
                .flatten()
        })
        .collect()
}

fn nearby(pos: Pos, location: [f64; 3]) -> bool {
    center(pos)
        .into_iter()
        .zip(location)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        <= RADIUS * RADIUS
}

fn send(world: World<'_>, viewer: i32, particle: Particle) {
    if let Some(effects) = EFFECTS.get() {
        // Vanilla count zero applies the packet's offset as a directional
        // velocity multiplied by speed, rather than Gaussian position spread.
        effects.particles_with_options(
            world,
            particle.kind,
            particle.position,
            particle.motion,
            1.,
            0,
            ParticleOption::None,
            Some(viewer),
        );
    }
}

pub(super) fn burst(world: World<'_>, pos: Pos, soul: bool) {
    let seed = RandomState::new().hash_one(pos);
    for (id, location) in viewers(world) {
        if nearby(pos, location) {
            let mut rng = Random(seed ^ id as u64);
            for particle in burst_particles(pos, soul, &mut rng) {
                send(world, id, particle);
            }
        }
    }
}

pub(super) fn tick(world: World<'_>, tick: u64, visible: &[(Pos, Spec, bool)]) {
    if visible.is_empty() {
        return;
    }
    let viewers = viewers(world);
    if viewers.is_empty() {
        return;
    }
    for &(pos, spec, _) in visible {
        if spec.heat == Heat::None {
            continue;
        }
        let mut empty = None;
        let seed = tick
            ^ (pos.x as u64).wrapping_mul(0x9e3779b97f4a7c15)
            ^ (pos.y as u64).rotate_left(21)
            ^ (pos.z as u64).rotate_left(42);
        for &(id, location) in &viewers {
            if !nearby(pos, location) {
                continue;
            }
            let empty = *empty.get_or_insert_with(|| {
                world
                    .collision_shape(Pos {
                        y: pos.y.saturating_add(1),
                        ..pos
                    })
                    .is_some_and(|boxes| boxes.is_empty())
            });
            let mut rng = Random(seed ^ (id as u64).rotate_left(11));
            for particle in ambient(pos, spec.heat, empty, &mut rng)
                .into_iter()
                .flatten()
            {
                send(world, id, particle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_burst_distance_and_motion() {
        let pos = Pos {
            x: 10,
            y: 20,
            z: -30,
        };
        let c = center(pos);
        for soul in [false, true] {
            let mut rng = Random(42);
            let particles = burst_particles(pos, soul, &mut rng);
            assert_eq!(particles.len(), 20);
            for p in particles {
                assert_eq!(p.kind, flame(soul));
                let d = [
                    p.position[0] - c[0],
                    p.position[1] - c[1] - 0.125,
                    p.position[2] - c[2],
                ]
                .iter()
                .map(|v| v * v)
                .sum::<f64>()
                .sqrt();
                assert!((0.5..=0.625).contains(&d));
                assert!(
                    (p.motion.iter().map(|v| v * v).sum::<f64>().sqrt() - 1. / 32.).abs() < 1e-12
                );
            }
        }
    }
    #[test]
    fn ambient_heat_collision_and_viewer_limits() {
        let pos = Pos { x: 0, y: 0, z: 0 };
        let mut rng = Random(12);
        for heat in [
            Heat::None,
            Heat::Smouldering,
            Heat::Fading,
            Heat::Kindled,
            Heat::Seething,
        ] {
            let mut smoke = 0;
            let mut flames = 0;
            for empty in [false, true] {
                for _ in 0..1000 {
                    let [s, f] = ambient(pos, heat, empty, &mut rng);
                    if let Some(p) = s {
                        smoke += 1;
                        assert_eq!(p.kind, "minecraft:large_smoke");
                        assert_eq!(p.position[1], 0.5);
                        assert_eq!(p.motion, [0.; 3]);
                    }
                    if let Some(p) = f {
                        flames += 1;
                        assert_eq!(p.kind, flame(heat == Heat::Seething));
                        if empty {
                            assert_eq!(p.motion[1], 0.0625);
                        } else {
                            assert!((0.0..=0.0125).contains(&p.motion[1]));
                        }
                    }
                }
            }
            if heat == Heat::None {
                assert_eq!(smoke, 0)
            } else {
                assert!((500..800).contains(&smoke))
            }
            if matches!(heat, Heat::None | Heat::Smouldering) {
                assert_eq!(flames, 0)
            } else {
                assert!((850..1150).contains(&flames))
            }
        }
        assert!(nearby(pos, [32.5, 0.5, 0.5]));
        assert!(!nearby(pos, [32.51, 0.5, 0.5]));
    }
}
