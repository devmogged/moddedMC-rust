//! The Drifter summons two small magical orbs, not the large boss variant.
//! Use the same saved native actor and contact rules as the other throwables.
use moddedmc_api::{
    content::{Difficulty, World},
    effects::SOUND_HOSTILE,
    entities::{ENTITY_LIVING, Entity},
    mobs::EffectProjectileContact,
    native_entity::{Event, Phase, Spawn},
};

use crate::{
    EFFECTS, ENTITIES, MOBS, actors, ancient_guardian::combat, entity_catalog, throwable::Flight,
};

pub(crate) const PAYLOAD: &[u8; 5] = b"LMFD\x01";
const KIND: &str = "legendary_monsters:small_dimensional_bomb";

pub(super) fn cast(
    world: World<'_>,
    mob: Entity<'_>,
    right: bool,
    target: Option<(i32, [f64; 3])>,
) {
    let Some(view) = mob.view() else { return };
    let (sin, cos) = f64::from(view.body_yaw).to_radians().sin_cos();
    let [vx, vy, vz] = view.motion;
    combat::motion(mob, [vx + 0.75 * sin, vy, vz - 0.75 * cos]);
    let (Some((id, at)), Some(entities), Some([width, height])) =
        (target, ENTITIES.get(), entity_catalog::dimensions(KIND))
    else {
        return;
    };
    let Some(mid) = entities
        .with_entity(world, id, |target| {
            let body = target.body()?;
            Some((body.max[1] + body.min[1]) * 0.5)
        })
        .flatten()
    else {
        return;
    };
    let [x, y, z] = view.position;
    let side = if right { 1.75 } else { -1.75 };
    let position = [
        x - 0.75 * sin + side * cos,
        y + 0.5,
        z + 0.75 * cos + side * sin,
    ];
    let dx = at[0] - position[0];
    let dz = at[2] - position[2];
    let direction = [dx, mid - position[1] + dx.hypot(dz) * 0.2, dz];
    let difficulty = match world.difficulty() {
        Some(Difficulty::Peaceful) => 0.,
        Some(Difficulty::Easy) => 1.,
        Some(Difficulty::Hard) => 3.,
        _ => 2.,
    };
    for spread in [15., 30.] {
        let Some(orb) = Flight::shoot(world, mob, direction, 1., spread - 4. * difficulty) else {
            return;
        };
        actors::spawn(
            world,
            &Spawn {
                uuid: actors::uuid(),
                position,
                width,
                height,
                physics: false,
                data: &orb.encode(PAYLOAD),
            },
        );
    }
}

fn damage(max_health: f32) -> f32 {
    8.0 + (f64::from(max_health) * 0.03) as f32
}

pub(crate) fn tick(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase == Phase::Tick && step(&event, data) != Some(true) {
        event.actor.entity.discard();
    }
    false
}

fn step(event: &Event<'_>, data: &[u8]) -> Option<bool> {
    let mut orb = Flight::decode(data, PAYLOAD)?;
    let step = orb.step(event, f64::from(0.03_f32), |target| {
        target.is_attackable() == Some(true)
    })?;
    let world = event.world;
    let effects = EFFECTS.get()?;
    if matches!(step.contact, EffectProjectileContact::Miss(_)) {
        if event.actor.entity.age().is_some_and(|age| age % 5 == 0) {
            effects.custom_particles(
                world,
                "legendary_monsters:big_green_flame",
                step.origin,
                [0.; 3],
                0.,
                1,
                32.,
            );
        }
        return Some(event.actor.set_data(&orb.encode(PAYLOAD)));
    }
    if let EffectProjectileContact::Entity { target, .. } = step.contact
        && step.owner != target
    {
        let mobs = MOBS.get()?;
        let entities = ENTITIES.get()?;
        entities.with_entity(world, target, |victim| {
            if !victim
                .view()
                .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
                || mobs.pet_owner(victim) == Some(orb.owner)
            {
                return;
            }
            let Some((_, max)) = mobs.health(victim) else {
                return;
            };
            entities.with_entity(world, step.owner, |owner| {
                if owner
                    .view()
                    .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
                {
                    // The release attributes the void effect to the caster,
                    // not to the short-lived display entity.
                    mobs.hurt_from(victim, owner, owner, "legendary_monsters:void", damage(max));
                }
            });
        });
    }
    let [x, y, z] = step.origin;
    effects.custom_particles(
        world,
        "legendary_monsters:green_fire_strike",
        [x, y + 2., z],
        [0.; 3],
        0.,
        1,
        32.,
    );
    effects.play_sound(
        world,
        step.origin,
        "legendary_monsters:dimensional_bomb_explosion2",
        SOUND_HOSTILE,
        0.1,
        1.,
    );
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spells_scale_from_max_health_and_keep_their_own_payload() {
        assert_eq!(damage(20.), 8.6);
        assert_eq!(damage(100.), 11.);
        let orb = Flight {
            owner: [7; 16],
            velocity: [0.25, -0.1, 0.8],
            left_owner: true,
        };
        let data = orb.encode(PAYLOAD);
        let reloaded = Flight::decode(&data, PAYLOAD).unwrap();
        assert_eq!(reloaded.owner, orb.owner);
        assert_eq!(reloaded.velocity, orb.velocity);
        assert!(reloaded.left_owner);
        assert!(Flight::decode(&data, crate::annihilation_bottle::PAYLOAD).is_none());
        assert!(Flight::decode(&data[..data.len() - 1], PAYLOAD).is_none());
    }
}
