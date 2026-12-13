//! Native projection of SnowmanCoolerBlockEntity's released client particles
//! and server sound effects. Ambient packets are bounded to nearby viewers.
use super::{CoolerEntry, EFFECTS, Heat, center};
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{Content, World, WorldExtension},
    effects::{ParticleOption, SOUND_BLOCKS},
    entities::{self, Entities, EntitiesExtension},
    services::create_contraption::Movement,
};
use std::{
    collections::{HashMap, hash_map::RandomState},
    hash::BuildHasher,
    sync::OnceLock,
};

static ENTITIES: OnceLock<Entities> = OnceLock::new();

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::CollisionShape)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Players)?;
    entities.require_extension(EntitiesExtension::Movement)?;
    let _ = ENTITIES.set(entities);
    Ok(())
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
    fn float(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u32 << 24) as f32
    }
    fn double(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn offset(&mut self, radius: f32) -> f64 {
        f64::from((self.float() - 0.5) * 2. * radius)
    }
    fn direction(&mut self) -> [f64; 3] {
        let v = [self.offset(0.5), self.offset(0.5) * 0.25, self.offset(0.5)];
        let length = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        if length < 1e-5 {
            [0.; 3]
        } else {
            v.map(|x| x / length)
        }
    }
}

#[derive(Clone, Copy)]
struct Particle {
    kind: &'static str,
    position: [f64; 3],
    motion: [f64; 3],
}

fn cold_particle(heat: Heat) -> &'static str {
    if heat == Heat::Freezing {
        "minecraft:item_snowball"
    } else {
        "minecraft:snowflake"
    }
}

fn burst(pos: Pos, heat: Heat, rng: &mut Random) -> Vec<Particle> {
    let c = center(pos);
    (0..if heat == Heat::Freezing { 50 } else { 20 })
        .map(|_| {
            let direction = rng.direction();
            let distance = 0.5 + rng.double() * 0.125;
            let mut position = std::array::from_fn(|i| c[i] + direction[i] * distance);
            position[1] += 0.125;
            Particle {
                kind: cold_particle(heat),
                position,
                motion: direction.map(|v| v / 32.),
            }
        })
        .collect()
}

fn ambient(pos: Pos, heat: Heat, empty: bool, rng: &mut Random) -> [Option<Particle>; 2] {
    let c = center(pos);
    let dust_pos = [
        c[0] + rng.offset(0.125),
        {
            rng.offset(0.125);
            c[1]
        },
        c[2] + rng.offset(0.125),
    ];
    if !rng.next().is_multiple_of(4) {
        return [None; 2];
    }
    let motion = if empty { 0.0625 } else { rng.double() * 0.0125 };
    let dust = (empty || rng.next().is_multiple_of(8)).then_some(Particle {
        kind: "minecraft:dust",
        position: dust_pos,
        motion: [0., motion * 8., 0.],
    });
    let direction = rng.direction();
    let distance = if empty { 0.25 } else { 0.5 } + rng.double() * 0.125;
    let mut position = std::array::from_fn(|i| c[i] + direction[i] * distance);
    position[1] += 0.5;
    [
        dust,
        (heat != Heat::Idle).then_some(Particle {
            kind: cold_particle(heat),
            position,
            motion: [0., motion, 0.],
        }),
    ]
}

fn send(world: World<'_>, id: i32, particle: Particle) {
    if let Some(effects) = EFFECTS.get() {
        let option = if particle.kind == "minecraft:dust" {
            ParticleOption::Dust {
                rgb: [240, 252, 252],
                scale: 2.5,
            }
        } else {
            ParticleOption::None
        };
        effects.particles_with_options(
            world,
            particle.kind,
            particle.position,
            particle.motion,
            1.,
            0,
            option,
            Some(id),
        );
    }
}

pub(super) fn moving(world: World<'_>, motion: Movement<'_>) {
    // SnowmanCoolerMovementBehaviour only smokes below 1/64 block per tick.
    if motion.displacement.iter().map(|v| v * v).sum::<f64>() >= 1.0 / 4096.0 {
        return;
    }
    let mut rng = Random(RandomState::new().hash_one(motion.center.map(f64::to_bits)));
    if rng.next().is_multiple_of(3)
        && let Some(effects) = EFFECTS.get()
    {
        let [x, y, z] = motion.center;
        effects.particles(
            world,
            "minecraft:large_smoke",
            [x + rng.offset(0.125), y, z + rng.offset(0.125)],
            [0.; 3],
            0.,
            1,
        );
    }
}

pub(super) fn refuel(
    world: World<'_>,
    pos: Pos,
    viewer: Option<i32>,
    creative: bool,
    previous: Heat,
    next: Heat,
) {
    let mut rng = Random(RandomState::new().hash_one(pos));
    if let Some(effects) = EFFECTS.get() {
        let _ = effects.play_sound(
            world,
            center(pos),
            "minecraft:entity.blaze.shoot",
            SOUND_BLOCKS,
            0.125 + rng.float() * 0.125,
            0.75 - rng.float() * 0.25,
        );
        if !creative && previous != next {
            let _ = effects.play_sound(
                world,
                center(pos),
                "minecraft:block.snow.fall",
                SOUND_BLOCKS,
                0.125 + rng.float() * 0.125,
                1.15 - rng.float() * 0.25,
            );
        }
    }
    if let Some(id) = viewer {
        for particle in burst(pos, next, &mut rng) {
            send(world, id, particle);
        }
    }
}

pub(super) fn tick(world: World<'_>, tick: u64, coolers: &HashMap<Pos, CoolerEntry>) {
    if coolers.is_empty() {
        return;
    }
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    let viewers: Vec<_> = entities
        .players(world)
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |entity| entity.view())
                .flatten()
                .map(|view| (id, view.position))
        })
        .collect();
    for (&pos, entry) in coolers {
        let c = center(pos);
        let mut empty = None;
        let seed = tick
            ^ (pos.x as u64).wrapping_mul(0x9e3779b97f4a7c15)
            ^ (pos.y as u64).rotate_left(21)
            ^ (pos.z as u64).rotate_left(42);
        for &(id, location) in &viewers {
            if c.iter()
                .zip(location)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                > 32. * 32.
            {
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
            for particle in ambient(pos, entry.state_heat, empty, &mut rng)
                .into_iter()
                .flatten()
            {
                send(world, id, particle);
            }
        }
    }
}
