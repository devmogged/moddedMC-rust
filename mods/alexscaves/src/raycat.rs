//! Raycat 2.0.2 radiation absorption: acquire, wait, then transfer one dose.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{Content, World},
    effects::{self, Effects, SOUND_NEUTRAL},
    entities::{
        self, ENTITY_ALIVE, ENTITY_IS_PLAYER, ENTITY_NON_LIVING, Entities, EntitiesExtension,
        Entity,
    },
    mob_ai::{self, Goal, StatefulGoal},
    mobs::{self, Mobs, MobsExtension},
};

use crate::mob_catalog::logical_entity_id;
use crate::radiation::IRRADIATED;

const ID: &str = "alexscaves:raycat";
const ABSORB: &str = "alexscaves:raycat_absorb";
const OWNER_REACH_SQUARED: f64 = 20. * 20.;

pub(crate) fn require(_content: Content) -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::GlobalLookup)?;
    entities.require_extension(EntitiesExtension::CombatRandom)?;
    mobs::require()?.require_extension(MobsExtension::PetsSeats)?;
    effects::require()?.require_custom_effects()?;
    mob_ai::require_stateful_goals()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mob_ai::require_stateful_goals()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add::<Absorb>(
            reg,
            &Goal {
                kind: ID,
                key: 0x7261_7963_6174_0061,
                priority: 0,
                controls: 0,
            },
        )
}

#[derive(Default)]
struct Absorb {
    delay: Option<u16>,
    target: Option<[u8; 16]>,
    charge: f32,
}

impl Absorb {
    fn reselect(&mut self, engaged: Option<bool>, target: Option<[u8; 16]>, delay: Option<u16>) {
        // Preserve the existing refusal for a present, ineligible actor.
        // The released missing-target branch does not reset absorption amount.
        if engaged == Some(false) {
            self.charge = 0.;
        }
        self.target = target;
        self.delay = delay;
    }
}

fn next_delay(cat: Entity<'_>) -> Option<u16> {
    Some(300 + u16::try_from(cat.combat_random_int(300)?).ok()?)
}

// Both random intervals use the Java post-decrement boundary. Keep the
// selected target through the second interval without rescanning every tick.
fn still_waiting(delay: &mut u16) -> bool {
    if *delay == 0 {
        return false;
    }
    *delay -= 1;
    true
}

fn advance_charge(charge: &mut f32) -> bool {
    *charge = (*charge - 0.05).max(0.);
    *charge == 0.
}

fn distance_squared(from: [f64; 3], to: [f64; 3]) -> f64 {
    from.into_iter().zip(to).map(|(a, b)| (a - b).powi(2)).sum()
}

fn with_local_actor<T>(
    api: Entities,
    world: World<'_>,
    id: [u8; 16],
    visit: impl FnOnce(Entity<'_>) -> T,
) -> Option<T> {
    // Global UUID lookup covers the two native indexes, but it may also find
    // an actor after a dimension transfer. Do not use that remote actor.
    api.with_entity_uuid(world, id, |local, entity| {
        std::ptr::eq(local.as_raw(), world.as_raw()).then(|| visit(entity))
    })
    .flatten()
}

fn candidate(
    world: World<'_>,
    cat: Entity<'_>,
    api: Entities,
    mobs: Mobs,
    effects: Effects,
) -> Option<[u8; 16]> {
    let here = cat.view()?.position;
    let owner = mobs.pet_owner(cat);
    if let Some(owner) = owner
        && with_local_actor(api, world, owner, |who| {
            who.flags() & ENTITY_ALIVE != 0
                && who
                    .view()
                    .is_some_and(|view| distance_squared(here, view.position) < OWNER_REACH_SQUARED)
                && effects.effect_instance(who, IRRADIATED).is_some()
        }) == Some(true)
    {
        return Some(owner);
    }
    let body = cat.body()?;
    let exclude = ENTITY_NON_LIVING | if owner.is_none() { ENTITY_IS_PLAYER } else { 0 };
    api.entities_matching(
        world,
        body.min.map(|p| p - 9.),
        body.max.map(|p| p + 9.),
        cat.id(),
        exclude,
    )
    .into_iter()
    .filter_map(|id| {
        api.with_entity(world, id, |mob| {
            if mob.flags() & ENTITY_ALIVE == 0
                || logical_entity_id(mob) == ID
                || effects.effect_instance(mob, IRRADIATED).is_none()
            {
                return None;
            }
            Some((
                distance_squared(here, mob.view()?.position),
                id,
                mobs.uuid(mob)?,
            ))
        })
        .flatten()
    })
    .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
    .map(|(_, _, key)| key)
}

fn absorb_one(mobs: Mobs, effects: Effects, cat: Entity<'_>, target: Entity<'_>) {
    let own_amplifier = effects
        .effect_instance(cat, IRRADIATED)
        .map_or(0, |effect| effect.amplifier.saturating_add(1));
    mobs.heal(cat, 10.);
    cat.add_effect(IRRADIATED, 200, own_amplifier, false, true);
    if let (Some(view), Ok(ai)) = (target.view(), mob_ai::require()) {
        ai.look_at(cat, view.position);
    }
    if let Some(current) = effects.effect_instance(target, IRRADIATED)
        && target.remove_effect(IRRADIATED) == Some(true)
        && current.amplifier > 0
    {
        target.add_effect(
            IRRADIATED,
            current.duration,
            current.amplifier - 1,
            false,
            true,
        );
    }
}

impl StatefulGoal for Absorb {
    fn can_start(&mut self, _: World<'_>, cat: Entity<'_>) -> bool {
        cat.flags() & ENTITY_ALIVE != 0
    }

    fn tick(&mut self, world: World<'_>, cat: Entity<'_>) {
        let (Ok(api), Ok(mobs), Ok(effects)) =
            (entities::require(), mobs::require(), effects::require())
        else {
            return;
        };
        if cat.age().is_some_and(|age| age % 10 == 0)
            && effects.effect_instance(cat, IRRADIATED).is_some()
        {
            mobs.heal(cat, 1.);
        }
        if self.delay.is_none() {
            self.delay = next_delay(cat);
        }
        let Some(delay) = self.delay.as_mut() else {
            return;
        };
        if still_waiting(delay) {
            return;
        }
        let engaged = self.target.and_then(|target| {
            with_local_actor(api, world, target, |target| {
                if target.flags() & ENTITY_ALIVE == 0 {
                    return false;
                }
                if self.charge == 0. {
                    self.charge = 1.;
                    effects.play_entity_sound(world, cat.id(), ABSORB, SOUND_NEUTRAL, 1., 1.);
                } else if advance_charge(&mut self.charge) {
                    absorb_one(mobs, effects, cat, target);
                    self.target = None;
                    self.delay = next_delay(cat);
                }
                true
            })
        });
        if engaged != Some(true) {
            // The released null-target branch retains the partial charge while
            // choosing again and waiting its next own random interval.
            let target = candidate(world, cat, api, mobs, effects);
            self.reselect(engaged, target, next_delay(cat));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_original_delay_elapses_before_selection_or_charge() {
        for mut delay in [300, 599] {
            let steps = delay;
            for _ in 0..steps {
                assert!(still_waiting(&mut delay));
            }
            assert!(!still_waiting(&mut delay));
        }
    }

    #[test]
    fn the_full_charge_consumes_twenty_loaded_ticks_after_start() {
        let mut charge = 1.0;
        for _ in 0..19 {
            assert!(!advance_charge(&mut charge));
        }
        assert!(advance_charge(&mut charge));
        assert_eq!(charge, 0.0);
    }

    #[test]
    fn a_missing_target_preserves_the_partial_charge_through_reselection() {
        let mut absorption = Absorb {
            delay: Some(0),
            target: Some([1; 16]),
            charge: 1.,
        };
        for _ in 0..6 {
            assert!(!advance_charge(&mut absorption.charge));
        }
        let remaining = absorption.charge;
        absorption.reselect(None, None, Some(599));
        assert_eq!(absorption.charge, remaining);
        absorption.reselect(None, Some([2; 16]), Some(300));
        assert_eq!(absorption.target, Some([2; 16]));
        assert_eq!(absorption.delay, Some(300));
        assert_eq!(absorption.charge, remaining);
        for _ in 0..13 {
            assert!(!advance_charge(&mut absorption.charge));
        }
        assert!(advance_charge(&mut absorption.charge));
        absorption.charge = remaining;
        absorption.reselect(Some(false), None, Some(300));
        assert_eq!(absorption.charge, 0.);
    }
}
