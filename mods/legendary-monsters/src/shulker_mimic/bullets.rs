use moddedmc_api::{
    InterfaceUnavailable,
    content::{Difficulty, World},
    entities::{ENTITY_LIVING, Entity},
    mobs::EffectProjectileContact,
    native_entity::{self, Event, Phase, Spawn},
};

use crate::{EFFECTS, ENTITIES, MOBS, actors, arena};

const DAMAGE_TYPE: &str = "legendary_monsters:gravity";
const GRAVITY: f64 = 0.03;
const DISPERSION: f64 = 0.017_227_5;
const BULLET_LIFETIME: u16 = 300;
const FIREWORK_LIFETIME: u16 = 16;
const POWER: f64 = 0.1;
const SCALE: f32 = 1.25;
pub const PAYLOAD: &[u8; 5] = b"LMSB\x01";

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Flight {
    Powered,
    Falling,
    Firework,
}

#[derive(Clone, Copy)]
struct Bullet {
    flight: Flight,
    owner: [u8; 16],
    rider: [u8; 16],
    velocity: [f64; 3],
    acceleration: [f64; 3],
    size: f32,
    age: u16,
    left_owner: bool,
}

impl Bullet {
    fn encode(self) -> [u8; 93] {
        let mut payload = [0; 93];
        payload[..5].copy_from_slice(PAYLOAD);
        let data = &mut payload[5..];
        data[..16].copy_from_slice(&self.owner);
        data[16..32].copy_from_slice(&self.rider);
        for (bytes, coordinate) in data[32..80]
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(self.velocity.into_iter().chain(self.acceleration))
        {
            *bytes = coordinate.to_le_bytes();
        }
        data[80..84].copy_from_slice(&self.size.to_le_bytes());
        data[84..86].copy_from_slice(&self.age.to_le_bytes());
        data[86] = self.flight as u8;
        data[87] = u8::from(self.left_owner);
        payload
    }

    fn decode(data: &[u8]) -> Option<Self> {
        let data = data.get(5..)?;
        if data.len() != 88 || data[87] > 1 {
            return None;
        }
        let vector = |offset: usize| {
            std::array::from_fn(|axis| {
                let at = offset + axis * 8;
                f64::from_le_bytes(data[at..at + 8].try_into().unwrap_or_default())
            })
        };
        let velocity = vector(32);
        let acceleration = vector(56);
        let size = f32::from_le_bytes(data[80..84].try_into().ok()?);
        let age = u16::from_le_bytes(data[84..86].try_into().ok()?);
        if !velocity.into_iter().chain(acceleration).all(f64::is_finite)
            || !(0.0..=4.0).contains(&size)
            || age > BULLET_LIFETIME
        {
            return None;
        }
        Some(Self {
            flight: match data[86] {
                0 => Flight::Powered,
                1 => Flight::Falling,
                2 => Flight::Firework,
                _ => return None,
            },
            owner: data[..16].try_into().ok()?,
            rider: data[16..32].try_into().ok()?,
            velocity,
            acceleration,
            size,
            age,
            left_owner: data[87] != 0,
        })
    }
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    native_entity::require()?.require_seats()
}

fn unit(vector: [f64; 3]) -> [f64; 3] {
    let length = vector[0].hypot(vector[1]).hypot(vector[2]);
    if length > 0.0 {
        vector.map(|value| value / length)
    } else {
        [0.0; 3]
    }
}

pub(super) fn powered(
    world: World<'_>,
    source: Entity<'_>,
    at: [f64; 3],
    destination: [f64; 3],
    size: f32,
    rider: Option<i32>,
) {
    let Some(mobs) = MOBS.get() else { return };
    let Some(owner) = mobs.uuid(source) else {
        return;
    };
    let rider = rider
        .and_then(|id| {
            ENTITIES
                .get()?
                .with_entity(world, id, |actor| mobs.uuid(actor))
        })
        .flatten();
    let acceleration = unit(std::array::from_fn(|axis| destination[axis] - at[axis]));
    spawn(
        world,
        at,
        Bullet {
            flight: if rider.is_some() {
                Flight::Firework
            } else {
                Flight::Powered
            },
            owner,
            rider: rider.unwrap_or_default(),
            velocity: [0.0; 3],
            acceleration: acceleration.map(|value| value * POWER),
            size,
            age: 0,
            left_owner: false,
        },
    );
}

pub(super) fn falling(
    world: World<'_>,
    source: Entity<'_>,
    at: [f64; 3],
    target: i32,
    size: f32,
    inaccuracy: f64,
) {
    let (Some(entities), Some(owner)) = (
        ENTITIES.get(),
        MOBS.get().and_then(|mobs| mobs.uuid(source)),
    ) else {
        return;
    };
    let Some(Some(destination)) = entities.with_entity(world, target, |actor| {
        let (view, body) = (actor.view()?, actor.body()?);
        Some([
            view.position[0],
            (body.min[1] + body.max[1]) * 0.5,
            view.position[2],
        ])
    }) else {
        return;
    };
    let [x, y, z] = std::array::from_fn(|axis| destination[axis] - at[axis]);
    let difficulty = world.difficulty().unwrap_or(Difficulty::Normal) as u8;
    let spread = (inaccuracy - f64::from(difficulty) * 4.0) * DISPERSION;
    let velocity = unit([x, y + x.hypot(z) * 0.2, z]).map(|axis| {
        let triangle = world.random_double().unwrap_or(0.5) - world.random_double().unwrap_or(0.5);
        axis + triangle * spread
    });
    spawn(
        world,
        at,
        Bullet {
            flight: Flight::Falling,
            owner,
            rider: [0; 16],
            velocity,
            acceleration: [0.0; 3],
            size,
            age: 0,
            left_owner: false,
        },
    );
}

fn spawn(world: World<'_>, position: [f64; 3], bullet: Bullet) {
    actors::spawn(
        world,
        &Spawn {
            uuid: actors::uuid(),
            position,
            width: bullet.size * SCALE,
            height: bullet.size * SCALE,
            physics: false,
            data: &bullet.encode(),
        },
    );
}

pub fn tick(event: Event<'_>, data: &[u8]) -> bool {
    if !matches!(event.phase, Phase::Loaded | Phase::Tick) {
        return false;
    }
    let actor = event.actor.entity;
    let Some(bullet) = Bullet::decode(data) else {
        actor.discard();
        return false;
    };
    if event.phase == Phase::Loaded {
        if bullet.flight == Flight::Firework {
            mount_firework(&event, bullet.rider);
        }
    } else if !step(&event, bullet) {
        actor.discard();
    }
    false
}

fn mount_firework(event: &Event<'_>, rider: [u8; 16]) {
    if let (Some(entities), Some(rider)) = (
        ENTITIES.get(),
        MOBS.get()
            .and_then(|mobs| mobs.by_uuid(event.world, &rider)),
    ) {
        event.actor.configure_seats(&[[0.0, 0.0, 0.0]], &[]);
        entities.with_entity(event.world, rider, |rider| {
            rider.start_riding(event.actor.entity.id(), true)
        });
    }
}

fn step(event: &Event<'_>, mut bullet: Bullet) -> bool {
    let (Some(mobs), Some(effects)) = (MOBS.get(), EFFECTS.get()) else {
        return false;
    };
    let actor = event.actor.entity;
    let world = event.world;
    let (Some(view), Some(body), Some(owner)) = (
        actor.view(),
        actor.body(),
        mobs.by_uuid(world, &bullet.owner),
    ) else {
        return false;
    };
    bullet.age += 1;
    if bullet.flight == Flight::Firework {
        if bullet.age > FIREWORK_LIFETIME {
            arena::sweep(world, actor, 5.0, 5.0, 360.0, |target, _, _| {
                if target.id() != owner {
                    target.hurt_by(owner, DAMAGE_TYPE, 8.0);
                }
            });
            return false;
        }
        if bullet.age > 12 {
            effects.play_sound(
                world,
                view.position,
                "minecraft:entity.shulker_bullet.hit",
                5,
                1.0,
                0.75,
            );
            effects.particles(
                world,
                "minecraft:firework",
                view.position,
                [0.6, 0.6, 0.6],
                0.06,
                20,
            );
        }
        actor.set_position(std::array::from_fn(|axis| {
            view.position[axis] + bullet.velocity[axis]
        }));
    } else {
        if bullet.age > BULLET_LIFETIME {
            return false;
        }
        if !bullet.left_owner {
            let min =
                std::array::from_fn(|axis| body.min[axis] + bullet.velocity[axis].min(0.0) - 1.0);
            let max =
                std::array::from_fn(|axis| body.max[axis] + bullet.velocity[axis].max(0.0) + 1.0);
            bullet.left_owner = effects.projectile_left_owner(world, owner, min, max);
        }
        let Some(contact) =
            mobs.step_effect_projectile_contact(actor, bullet.velocity, 0.3, |target| {
                target.is_attackable() == Some(true)
                    && effects.projectile_can_hit(world, owner, target.id(), bullet.left_owner)
            })
        else {
            return false;
        };
        if !matches!(contact, EffectProjectileContact::Miss(_)) {
            if let EffectProjectileContact::Entity { target, .. } = contact {
                hit(event, owner, target, bullet);
            }
            effects.play_sound(
                world,
                view.position,
                "minecraft:entity.shulker_bullet.hit",
                5,
                1.0,
                1.0,
            );
            effects.particles(world, "minecraft:poof", view.position, [0.1; 3], 0.0, 3);
            return false;
        }
    }
    let in_water = actor.water_contact().is_some_and(|(wet, ..)| wet);
    let inertia = if in_water {
        0.8
    } else if bullet.flight == Flight::Falling {
        0.99
    } else {
        1.0
    };
    for (velocity, acceleration) in bullet.velocity.iter_mut().zip(bullet.acceleration) {
        *velocity = (*velocity + acceleration) * inertia;
    }
    if bullet.flight == Flight::Falling {
        bullet.velocity[1] -= GRAVITY;
    }
    effects.particles(world, "minecraft:end_rod", view.position, [0.06; 3], 0.0, 1);
    event.actor.set_data(&bullet.encode())
}

fn hit(event: &Event<'_>, owner: i32, target: i32, bullet: Bullet) {
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return;
    };
    entities.with_entity(event.world, target, |target| {
        entities.with_entity(event.world, owner, |owner| {
            let damage = 3.0 + bullet.size * 3.0;
            mobs.hurt_from(target, event.actor.entity, owner, DAMAGE_TYPE, damage);
        });
        if target
            .view()
            .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
        {
            if bullet.flight == Flight::Falling {
                target.add_effect(super::GRAVITY_PULL, 100, 1, false, true);
                target.add_effect("minecraft:levitation", 60, 1, false, true);
            } else {
                target.add_effect(
                    "minecraft:levitation",
                    (40.0 * bullet.size) as i32,
                    1,
                    false,
                    true,
                );
            }
        }
    });
}
