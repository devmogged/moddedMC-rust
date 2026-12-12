//! Persistent BombEntity flight from Legendary Monsters 2.2.4.

use moddedmc_api::{
    InterfaceUnavailable,
    content::{World, WorldExtension},
    effects::ParticleOption,
    entities::{ENTITY_LIVING, ENTITY_PLAYER, EntitiesExtension, Entity},
    mobs::{EffectProjectileContact, MobsExtension},
    native_entity::{Event, Phase, Spawn},
};

use crate::{CONTENT, EFFECTS, ENTITIES, MOBS, actors, throwable::Flight};

const GRAVITY: f64 = 0.03_f32 as f64;
const DIRECT_DAMAGE: f32 = 8.0;
pub const PAYLOAD: &[u8; 5] = b"LMBM\x01";

pub fn require() -> Result<(), InterfaceUnavailable> {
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

pub fn shoot(
    world: World<'_>,
    owner: Entity<'_>,
    position: [f64; 3],
    direction: [f64; 3],
    speed: f64,
    uncertainty: f64,
) -> bool {
    let Some(data) = Flight::shoot(world, owner, direction, speed, uncertainty) else {
        return false;
    };
    let Some([width, height]) = crate::entity_catalog::dimensions("legendary_monsters:bomb") else {
        return false;
    };
    actors::spawn(
        world,
        &Spawn {
            uuid: actors::uuid(),
            position,
            width,
            height,
            physics: false,
            data: &data.encode(PAYLOAD),
        },
    )
}

pub fn tick(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let actor = event.actor.entity;
    if !step(&event, data) {
        actor.discard();
    }
    false
}

fn step(event: &Event<'_>, data: &[u8]) -> bool {
    let (Some(mut bomb), Some(mobs), Some(entities), Some(effects)) = (
        Flight::decode(data, PAYLOAD),
        MOBS.get(),
        ENTITIES.get(),
        EFFECTS.get(),
    ) else {
        return false;
    };
    let projectile = event.actor.entity;
    let world = event.world;
    let Some(step) = bomb.step(event, GRAVITY, |target| {
        target.is_attackable() == Some(true)
    }) else {
        return false;
    };
    let owner = step.owner;
    let contact = step.contact;
    if matches!(contact, EffectProjectileContact::Miss(_)) {
        effects.particles(world, "minecraft:flame", step.origin, [0.0; 3], 0.0, 1);
        effects.particles(world, "minecraft:smoke", step.origin, [0.0; 3], 0.0, 1);
        if let Some(sand) = CONTENT
            .get()
            .and_then(|content| content.state("minecraft:sand"))
        {
            effects.particles_with_options(
                world,
                "minecraft:block",
                step.origin,
                [0.0; 3],
                0.0,
                1,
                ParticleOption::Block(sand),
                None,
            );
        }
        return event.actor.set_data(&bomb.encode(PAYLOAD));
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
        step.origin,
        if player_owned { 3.0 } else { 2.0 },
        false,
        &[],
        &[],
    );
    effects.camera_impulse(world, projectile.id(), step.origin, 40.0, 0.3, 20);
    false
}
