//! Ordinary healthy tamed Vallumraptor owner defence from Alex's Caves 2.0.2.
//! This selects the two released native owner-target goals and the close
//! bite/slash windows. Pack retaliation, leap, hiding, elder and dance
//! transitions are separate.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{ENTITY_ALIVE, ENTITY_NON_LIVING, ENTITY_PLAYER},
    content::World,
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{
        self, Goal, MobAiExtension, NativeGoal, StatefulGoal, goal_control, native_target_predicate,
    },
    mobs::{self, MobsExtension},
};

const ID: &str = "alexscaves:vallumraptor";
const SCRATCH: &str = "alexscaves:vallumraptor_scratch";
const MOVEMENT: &str = "minecraft:movement_speed";
const CLIP_TICKS: i32 = 15;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let es = entities::require()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::Carriers,
        EntitiesExtension::CollisionBox,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::CombatRandom,
    ] {
        es.require_extension(extension)?;
    }
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    ai.require_extension(MobAiExtension::Combat)?;
    mob_ai::require_goal_control()?;
    mob_ai::require_goals()?;
    mob_ai::require_stateful_goals()?;
    let api = mobs::require()?;
    api.require_extension(MobsExtension::Taming)?;
    api.require_extension(MobsExtension::PetsSeats)?;
    api.require_extension(MobsExtension::ControlledProjectiles)?;
    mobs::require_health()?.require_attributes()?;
    effects::require()?.require_entity_sound()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let goals = mob_ai::require_goals().map_err(missing)?;
    goals.add(reg, ID, 2, NativeGoal::OwnerHurtByTarget)?;
    goals.add(reg, ID, 3, NativeGoal::OwnerHurtTarget)?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<Melee>(
            reg,
            &Goal {
                kind: ID,
                key: 0x7661_6c6c_6465_666e,
                priority: 8,
                controls: goal_control::MOVE | goal_control::REDUCED_TICK,
            },
        )
}

// Hiding is a distinct released state below 45% health. Do not select these
// ordinary clips as a replacement for that unported behaviour.
fn ordinary(mob: Entity<'_>) -> bool {
    mob.flags() & ENTITY_ALIVE != 0
        && mob.vehicle().is_none()
        && mobs::require().is_ok_and(|api| {
            api.pet_owner(mob).is_some()
                && api.health(mob).is_some_and(|(health, max)| {
                    health.is_finite() && max.is_finite() && max > 0. && health >= max * 0.45
                })
        })
}

fn target_valid(target: Entity<'_>) -> bool {
    target.flags() & (ENTITY_ALIVE | ENTITY_NON_LIVING) == ENTITY_ALIVE
        && (target.flags() & ENTITY_PLAYER == 0
            || mobs::require().is_ok_and(|api| matches!(api.game_mode(target), Some(0 | 2))))
}

fn retained(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    if !ordinary(mob) {
        return None;
    }
    let goals = mob_ai::require_goal_control().ok()?;
    let id = goals.target(mob)?;
    if goals.target_predicates(mob, id) & native_target_predicate::CAN_ATTACK == 0 {
        return None;
    }
    (entities::require()
        .ok()?
        .with_entity(world, id, target_valid)
        == Some(true))
    .then_some(id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clip {
    Bite,
    SlashOne,
    SlashTwo,
}

impl Clip {
    fn striking(self, frame: i32) -> bool {
        match self {
            Self::Bite => (6..=8).contains(&frame),
            Self::SlashOne | Self::SlashTwo => (8..=10).contains(&frame),
        }
    }
}

fn choose_clip(mut bit: impl FnMut() -> Option<i32>) -> Option<Clip> {
    // The second Boolean is sampled only when the first is false.
    match bit()? {
        1 => Some(Clip::Bite),
        0 => match bit()? {
            1 => Some(Clip::SlashTwo),
            0 => Some(Clip::SlashOne),
            _ => None,
        },
        _ => None,
    }
}

fn sample_close_clip(active: &mut Option<(Clip, i32)>, age: i32, bit: impl FnMut() -> Option<i32>) {
    // Java evaluates the random animation argument every close goal tick,
    // even when tryAnimation refuses to replace an already active clip.
    let candidate = choose_clip(bit);
    if active.is_none() {
        *active = candidate.map(|clip| (clip, age));
    }
}

fn close(a: [f64; 3], b: [f64; 3], width: f32, other_width: f32) -> bool {
    // 1.20.1 Entity.distanceTo casts each coordinate difference to float
    // before its float squares/sum/square root. The two widths and one are also
    // added as floats by VallumraptorMeleeGoal.
    let dx = (a[0] - b[0]) as f32;
    let dy = (a[1] - b[1]) as f32;
    let dz = (a[2] - b[2]) as f32;
    let distance = f64::from(dx * dx + dy * dy + dz * dz).sqrt() as f32;
    let reach = width + other_width + 1.;
    distance.is_finite() && width > 0. && other_width > 0. && reach.is_finite() && distance < reach
}

#[derive(Default)]
struct Melee {
    active: Option<(Clip, i32)>,
    last_attempt: Option<i32>,
    running: bool,
}

impl StatefulGoal for Melee {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        retained(world, mob).is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Some(age), Some(here), Some(body), Ok(es), Ok(ai), Ok(native)) = (
            retained(world, mob),
            mob.age(),
            mob.view(),
            mob.body(),
            entities::require(),
            mob_ai::require(),
            mobs::require(),
        ) else {
            return;
        };
        if !self.running {
            self.running =
                mobs::require_health().is_ok_and(|h| h.set_attribute(mob, MOVEMENT, 0.35));
        }
        if self
            .active
            .is_some_and(|(_, started)| !(0..CLIP_TICKS).contains(&age.saturating_sub(started)))
        {
            self.active = None;
        }
        es.with_entity(world, id, |target| {
            if ai.target(mob) != Some(id) || !target_valid(target) {
                return;
            }
            let (Some(there), Some(other_body)) = (target.view(), target.body()) else {
                return;
            };
            // The released ordinary attack always asks its navigation to move
            // to the target; the separate leap branch is not selected here.
            ai.walk_to(mob, there.position, 1.);
            if !close(
                here.position,
                there.position,
                (body.max[0] - body.min[0]) as f32,
                (other_body.max[0] - other_body.min[0]) as f32,
            ) {
                return;
            }
            sample_close_clip(&mut self.active, age, || mob.combat_random_int(2));
            if self
                .active
                .is_some_and(|(clip, start)| clip.striking(age.saturating_sub(start)))
                && self.last_attempt != Some(age)
                && ai.can_see(mob, target)
                && let Some(amount) = mob.attribute_value("minecraft:attack_damage")
            {
                self.last_attempt = Some(age);
                if let Ok(fx) = effects::require() {
                    fx.play_entity_sound(world, mob.id(), SCRATCH, SOUND_HOSTILE, 1., 1.);
                }
                // Same direct and causing actor; no invented owner credit,
                // extra strike cooldown, or forced target damage.
                native.hurt_from(target, mob, mob, "minecraft:mob_attack", amount as f32);
            }
        });
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if self.running {
            if let Ok(health) = mobs::require_health() {
                health.set_attribute(mob, MOVEMENT, 0.2);
            }
            self.running = false;
        }
        // The released stop does not cancel the current animation. Any retained
        // clip expires from the actor's actual age, not from world time.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_windows_use_the_released_frames() {
        for (clip, expected) in [
            (Clip::Bite, [6, 7, 8]),
            (Clip::SlashOne, [8, 9, 10]),
            (Clip::SlashTwo, [8, 9, 10]),
        ] {
            assert_eq!(
                (0..CLIP_TICKS)
                    .filter(|frame| clip.striking(*frame))
                    .collect::<Vec<_>>(),
                expected,
            );
        }
    }

    #[test]
    fn rng_uses_one_or_two_draws_for_each_candidate() {
        for (values, expected, count) in [
            ([1, 1], Clip::Bite, 1),
            ([0, 1], Clip::SlashTwo, 2),
            ([0, 0], Clip::SlashOne, 2),
        ] {
            let mut i = 0;
            assert_eq!(
                choose_clip(|| {
                    let result = values.get(i).copied();
                    i += 1;
                    result
                }),
                Some(expected),
            );
            assert_eq!(i, count);
        }
        assert_eq!(choose_clip(|| None), None);
    }

    #[test]
    fn active_clip_still_consumes_the_candidate_draws_without_replacement() {
        let mut active = Some((Clip::Bite, 7));
        let choices = [0, 1];
        let mut draws = 0;
        sample_close_clip(&mut active, 9, || {
            let result = choices.get(draws).copied();
            draws += 1;
            result
        });
        assert_eq!(draws, 2);
        assert_eq!(active, Some((Clip::Bite, 7)));
        active = None;
        sample_close_clip(&mut active, 22, || Some(1));
        assert_eq!(active, Some((Clip::Bite, 22)));
    }

    #[test]
    fn ordinary_contact_is_strict_body_width_plus_one() {
        let p = [0.; 3];
        assert!(close(p, [1.99, 0., 0.], 0.5, 0.5));
        assert!(!close(p, [2., 0., 0.], 0.5, 0.5));
        assert!(!close(p, [0., 2., 0.], 0.5, 0.5));
        assert!(!close(p, [f64::NAN, 0., 0.], 0.5, 0.5));
    }
}
