//! Persistent BombEntity flight from Legendary Monsters 2.2.4.

use std::{
    hash::{BuildHasher, Hasher, RandomState},
    sync::OnceLock,
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{World, WorldExtension},
    effects::ParticleOption,
    entities::{ENTITY_LIVING, ENTITY_PLAYER, EntitiesExtension, Entity},
    mobs::{EffectProjectileContact, MobsExtension},
    native_entity::{self, ActorKind, Actors, Event, Phase, Spawn},
};

use crate::{CONTENT, EFFECTS, ENTITIES, MOBS};

const GRAVITY: f64 = 0.03_f32 as f64;
const DIRECT_DAMAGE: f32 = 8.0;
const DISPERSION: f64 = 0.0172275;
const PAYLOAD: [u8; 5] = *b"LMBM\x01";
static ACTORS: OnceLock<Actors> = OnceLock::new();
static KIND: OnceLock<ActorKind> = OnceLock::new();

#[derive(Clone, Copy)]
struct Bomb {
    owner: [u8; 16],
    velocity: [f64; 3],
    left_owner: bool,
}

impl Bomb {
    fn encode(self) -> [u8; 46] {
        let mut data = [0; 46];
        data[..5].copy_from_slice(&PAYLOAD);
        data[5..21].copy_from_slice(&self.owner);
        for (chunk, velocity) in data[21..45]
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(self.velocity)
        {
            chunk.copy_from_slice(&velocity.to_le_bytes());
        }
        data[45] = u8::from(self.left_owner);
        data
    }

    fn decode(data: &[u8]) -> Option<Self> {
        if data.len() != 46 || data[..5] != PAYLOAD || data[45] > 1 {
            return None;
        }
        let velocity = std::array::from_fn(|axis| {
            let start = 21 + axis * 8;
            f64::from_le_bytes(data[start..start + 8].try_into().unwrap_or_default())
        });
        if !velocity.into_iter().all(f64::is_finite) {
            return None;
        }
        Some(Self {
            owner: data[5..21].try_into().ok()?,
            velocity,
            left_owner: data[45] != 0,
        })
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = ACTORS.set(native_entity::require()?);
    let mobs = moddedmc_api::mobs::require()?;
    mobs.require_extension(MobsExtension::ControlledProjectiles)?;
    mobs.require_extension(MobsExtension::EffectProjectileContact)?;
    let effects = moddedmc_api::effects::require()?;
    effects.require_projectile_owner()?;
    effects.require_custom_explosion()?;
    effects.require_particle_options()?;
    let entities = moddedmc_api::entities::require()?;
    entities.require_extension(EntitiesExtension::WaterContact)?;
    entities.require_extension(EntitiesExtension::Attackable)?;
    let content = moddedmc_api::content::require()?;
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::MobWorldQueries)?;
    content.require_extension(WorldExtension::DimensionMinimumY)?;
    Ok(())
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let actors = ACTORS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KIND.set(actors.register(registry, tick)?);
    Ok(())
}

fn uuid() -> [u8; 16] {
    let mut bytes = [0; 16];
    for chunk in bytes.as_chunks_mut::<8>().0 {
        chunk.copy_from_slice(&RandomState::new().build_hasher().finish().to_le_bytes());
    }
    bytes[6] = (bytes[6] & 15) | 64;
    bytes[8] = (bytes[8] & 63) | 128;
    bytes
}

pub fn shoot(
    world: World<'_>,
    owner: Entity<'_>,
    position: [f64; 3],
    direction: [f64; 3],
    speed: f64,
    uncertainty: f64,
) -> bool {
    let (Some(actors), Some(kind), Some(owner_uuid)) = (
        ACTORS.get(),
        KIND.get(),
        MOBS.get().and_then(|mobs| mobs.uuid(owner)),
    ) else {
        return false;
    };
    let Some([width, height]) = crate::entity_catalog::dimensions("legendary_monsters:bomb") else {
        return false;
    };
    let norm = direction.into_iter().map(|n| n * n).sum::<f64>().sqrt();
    if !norm.is_finite() || norm < 1e-5 {
        return false;
    }
    let velocity = direction.map(|n| {
        let triangle =
            world.random_double().unwrap_or_default() - world.random_double().unwrap_or_default();
        (n / norm + triangle * DISPERSION * uncertainty) * speed
    });
    let data = Bomb {
        owner: owner_uuid,
        velocity,
        left_owner: false,
    };
    actors.spawn(
        &world,
        *kind,
        &Spawn {
            uuid: uuid(),
            position,
            width,
            height,
            physics: false,
            data: &data.encode(),
        },
    )
}

fn tick(event: Event<'_>) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let actor = event.actor.entity;
    if !step(&event) {
        actor.discard();
    }
    false
}

fn step(event: &Event<'_>) -> bool {
    let (Some(mut bomb), Some(mobs), Some(entities), Some(effects)) = (
        event.actor.data().as_deref().and_then(Bomb::decode),
        MOBS.get(),
        ENTITIES.get(),
        EFFECTS.get(),
    ) else {
        return false;
    };
    let projectile = event.actor.entity;
    let world = event.world;
    let (Some(view), Some(body), Some(min_y)) =
        (projectile.view(), projectile.body(), world.min_y())
    else {
        return false;
    };
    if view.position[1] < f64::from(min_y - 64) {
        return false;
    }
    let owner = mobs.by_uuid(world, &bomb.owner).unwrap_or(-1);
    if !bomb.left_owner {
        let min = std::array::from_fn(|i| body.min[i] + bomb.velocity[i].min(0.0) - 1.0);
        let max = std::array::from_fn(|i| body.max[i] + bomb.velocity[i].max(0.0) + 1.0);
        bomb.left_owner = effects.projectile_left_owner(world, owner, min, max);
    }
    let in_water = projectile.water_contact().is_some_and(|(water, ..)| water);
    let Some(contact) =
        mobs.step_effect_projectile_contact(projectile, bomb.velocity, 0.3, |target| {
            target.is_attackable() == Some(true)
                && effects.projectile_can_hit(world, owner, target.id(), bomb.left_owner)
        })
    else {
        return false;
    };
    if matches!(contact, EffectProjectileContact::Miss(_)) {
        let inertia = if in_water { 0.8_f32 } else { 0.99_f32 };
        bomb.velocity = bomb.velocity.map(|value| value * f64::from(inertia));
        bomb.velocity[1] -= GRAVITY;
        effects.particles(world, "minecraft:flame", view.position, [0.0; 3], 0.0, 1);
        effects.particles(world, "minecraft:smoke", view.position, [0.0; 3], 0.0, 1);
        if let Some(sand) = CONTENT
            .get()
            .and_then(|content| content.state("minecraft:sand"))
        {
            effects.particles_with_options(
                world,
                "minecraft:block",
                view.position,
                [0.0; 3],
                0.0,
                1,
                ParticleOption::Block(sand),
                None,
            );
        }
        return event.actor.set_data(&bomb.encode());
    }

    if let EffectProjectileContact::Entity { target, .. } = contact {
        entities.with_entity(world, target, |victim| {
            if mobs.kind(victim) == Some(crate::dune_sentinel::ID) {
                return;
            }
            if entities
                .with_entity(world, owner, |attacker| {
                    (attacker
                        .view()
                        .is_some_and(|view| view.kind & ENTITY_LIVING != 0))
                    .then(|| {
                        mobs.hurt_from(
                            victim,
                            projectile,
                            attacker,
                            "minecraft:thrown",
                            DIRECT_DAMAGE,
                        )
                    })
                })
                .flatten()
                .is_none()
            {
                mobs.hurt_from(
                    victim,
                    projectile,
                    projectile,
                    "minecraft:thrown",
                    DIRECT_DAMAGE,
                );
            }
        });
    }
    let player_owned = entities
        .with_entity(world, owner, |entity| {
            entity
                .view()
                .is_some_and(|view| view.kind & ENTITY_PLAYER != 0)
        })
        .unwrap_or(false);
    // The 1.21.1 ThrowableProjectile invokes onHit before integrating position.
    effects.custom_explosion(
        projectile,
        view.position,
        if player_owned { 3.0 } else { 2.0 },
        false,
        &[],
        &[],
    );
    effects.camera_impulse(world, projectile.id(), view.position, 40.0, 0.3, 20);
    false
}
