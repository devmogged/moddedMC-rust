//! ThrownPhantomDaggerEntity as cast by the Fractured Apostle in 2.2.4.
//! The return delay is zero and the arrow starts stationary above the caster.

use moddedmc_api::{
    content::World,
    entities::{ENTITY_LIVING, Entity},
    mobs::EffectProjectileContact,
    native_entity::{Event, Phase, Spawn},
};

use crate::{EFFECTS, ENTITIES, MOBS, actors, fractured, throwable::Flight};

pub const PAYLOAD: &[u8; 5] = b"LMPD\x01";
const LIFETIME: u8 = 50;
const INERTIA: f64 = 0.75;

#[derive(Clone, Copy, Default)]
struct Dagger {
    flight: Flight,
    target: [u8; 16],
    age: u8,
}

impl Dagger {
    const LEN: usize = Flight::LEN + 17;

    fn encode(self) -> [u8; Self::LEN] {
        let mut data = [0; Self::LEN];
        data[..Flight::LEN].copy_from_slice(&self.flight.encode(PAYLOAD));
        data[Flight::LEN..Self::LEN - 1].copy_from_slice(&self.target);
        data[Self::LEN - 1] = self.age;
        data
    }

    fn decode(data: &[u8]) -> Option<Self> {
        let (flight, tail) = data.split_at_checked(Flight::LEN)?;
        let (&age, target) = tail.split_last()?;
        if age >= LIFETIME {
            return None;
        }
        Some(Self {
            flight: Flight::decode(flight, PAYLOAD)?,
            target: target.try_into().ok()?,
            age,
        })
    }

    fn steer(&mut self, mut at: [f64; 3], mut target: [f64; 3]) -> [f64; 3] {
        target[1] += 1.0;
        let delta: [f64; 3] = std::array::from_fn(|i| target[i] - at[i]);
        let distance = delta.into_iter().map(|n| n * n).sum::<f64>().sqrt();
        at[1] += delta[1] * 0.015 * INERTIA;
        let factor = if distance < 1e-4 {
            0.0
        } else {
            0.05 * INERTIA / distance
        };
        self.flight.velocity =
            std::array::from_fn(|i| self.flight.velocity[i] * 0.95 + delta[i] * factor);
        at
    }
}

pub fn release(world: World<'_>, caster: Entity<'_>, target: i32) -> bool {
    let (Some(mobs), Some(entities), Some(view)) = (MOBS.get(), ENTITIES.get(), caster.view())
    else {
        return false;
    };
    let (Some(owner), Some(target), Some([width, height])) = (
        mobs.uuid(caster),
        entities
            .with_entity(world, target, |victim| mobs.uuid(victim))
            .flatten(),
        crate::entity_catalog::dimensions("legendary_monsters:thrown_phantom_dagger"),
    ) else {
        return false;
    };
    let mut position = view.position;
    position[1] += 4.0;
    let dagger = Dagger {
        flight: Flight {
            owner,
            ..Flight::default()
        },
        target,
        age: 0,
    };
    actors::spawn(
        world,
        &Spawn {
            uuid: actors::uuid(),
            position,
            width,
            height,
            physics: false,
            data: &dagger.encode(),
        },
    )
}

pub fn tick(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase == Phase::Tick
        && !Dagger::decode(data).is_some_and(|dagger| step(&event, dagger))
    {
        event.actor.entity.discard();
    }
    false
}

fn step(event: &Event<'_>, mut dagger: Dagger) -> bool {
    let actor = event.actor.entity;
    let world = event.world;
    let (Some(mobs), Some(entities), Some(effects), Some(view), Some(body)) = (
        MOBS.get(),
        ENTITIES.get(),
        EFFECTS.get(),
        actor.view(),
        actor.body(),
    ) else {
        return false;
    };
    let flight = &mut dagger.flight;
    let owner = mobs.by_uuid(world, &flight.owner).unwrap_or(-1);
    if !flight.left_owner {
        let min = std::array::from_fn(|i| body.min[i] + flight.velocity[i].min(0.0) - 1.0);
        let max = std::array::from_fn(|i| body.max[i] + flight.velocity[i].max(0.0) + 1.0);
        flight.left_owner = effects.projectile_left_owner(world, owner, min, max);
    }

    // AbstractArrow moves first, then the release checks the *next* motion
    // vector for contact. Its no-physics flight continues through impacts.
    let mut at = std::array::from_fn(|i| view.position[i] + flight.velocity[i]);
    let drag = if actor.water_contact().is_some_and(|(wet, ..)| wet) {
        0.6_f32
    } else {
        0.99_f32
    };
    flight.velocity = flight.velocity.map(|v| v * f64::from(drag));
    actor.set_position(at);
    let Some(contact) =
        mobs.step_effect_projectile_contact(actor, flight.velocity, 0.3, |target| {
            target.is_attackable() == Some(true)
                && effects.projectile_can_hit(world, owner, target.id(), flight.left_owner)
        })
    else {
        return false;
    };
    if let EffectProjectileContact::Entity { target, .. } = contact
        && owner >= 0
        && target != owner
    {
        entities.with_entity(world, target, |victim| {
            if victim.view().is_none_or(|v| v.kind & ENTITY_LIVING == 0)
                || mobs.kind(victim).is_some_and(fractured::allies)
                || mobs.pet_owner(victim) == Some(flight.owner)
            {
                return;
            }
            if let Some((_, max)) = mobs.health(victim) {
                entities.with_entity(world, owner, |caster| {
                    // The Apostle supplies both sources and never heals or
                    // adds Soul Fracture on this version of the attack.
                    mobs.hurt_from(
                        victim,
                        caster,
                        caster,
                        "legendary_monsters:ghost",
                        4.0 + max * 0.01,
                    );
                });
            }
        });
    }
    if let Some(target) = mobs
        .by_uuid(world, &dagger.target)
        .and_then(|id| entities.with_entity(world, id, |e| e.view().map(|v| v.position)))
        .flatten()
    {
        at = dagger.steer(at, target);
    }
    actor.set_position(at);
    dagger.age += 1;
    dagger.age < LIFETIME && event.actor.set_data(&dagger.encode())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steering_lifts_toward_chest_and_keeps_momentum_on_a_turn() {
        let mut dagger = Dagger::default();
        let next = dagger.steer([0., 4., 0.], [4., 0., 0.]);
        assert!((next[1] - 3.96625).abs() < 1e-10);
        assert!((dagger.flight.velocity[0] - 0.03).abs() < 1e-10);
        assert!((dagger.flight.velocity[1] + 0.0225).abs() < 1e-10);
        dagger.steer([0., 4., 0.], [0., 3., 5.]);
        assert!((dagger.flight.velocity[0] - 0.0285).abs() < 1e-10);
        assert!((dagger.flight.velocity[2] - 0.0375).abs() < 1e-10);
        dagger.steer([0., 1., 0.], [0.; 3]);
        assert!(dagger.flight.velocity.into_iter().all(f64::is_finite));
    }

    #[test]
    fn reload_preserves_both_identities_and_cannot_restart_the_lifetime() {
        let dagger = Dagger {
            flight: Flight {
                owner: [1; 16],
                velocity: [-0.2, 0.15, 0.3],
                left_owner: true,
            },
            target: [2; 16],
            age: LIFETIME - 1,
        };
        let mut data = dagger.encode();
        assert_eq!(Dagger::decode(&data).map(Dagger::encode), Some(data));
        assert!(Dagger::decode(&data[1..]).is_none());
        data[Dagger::LEN - 1] = LIFETIME;
        assert!(Dagger::decode(&data).is_none());
        data[Dagger::LEN - 1] = 0;
        data[21..29].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(Dagger::decode(&data).is_none());
    }
}
