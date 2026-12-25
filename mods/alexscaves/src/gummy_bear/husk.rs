//! The released Gummy Bear's ordinary, non-digesting Husk pursuit and melee.
//! Fish holding, retaliation, protection, digestion overlap and presentation
//! remain independently owned; do not turn a carrier Husk into prey.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAi, MobAiExtension, NearestTarget, StatefulGoal, goal_control},
};

use super::{ID, state};
const HUSK: &str = "minecraft:husk";
const FRAMES: i64 = 25;

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    let entities = entities::require()?;
    entities.require_registry_id()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::CollisionBox,
        EntitiesExtension::CombatRandom,
        EntitiesExtension::CombatEffects,
    ] {
        entities.require_extension(extension)?;
    }
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    ai.require_extension(MobAiExtension::NavigationQueries)?;
    mob_ai::require_stateful_goals()?;
    mob_ai::require_timed_goals().map(|_| ())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    mob_ai::require_timed_goals().map_err(missing)?.add_target(
        registry,
        ID,
        4,
        NearestTarget {
            target: HUSK,
            check_interval: 10,
            check_visibility: true,
            check_can_navigate: false,
        },
    )?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<Melee>(
            registry,
            &Goal {
                kind: ID,
                key: 0x5910_8a0d_eec3_a9fe,
                priority: 2,
                controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
            },
        )
}

#[derive(Clone, Copy)]
enum Stroke {
    Maul,
    Swipe,
}

impl Stroke {
    const fn hits(self, frame: i64) -> bool {
        matches!(frame, 6 | 7)
            || match self {
                Self::Maul => matches!(frame, 18 | 19),
                Self::Swipe => matches!(frame, 16 | 17),
            }
    }
}

#[derive(Clone, Copy)]
struct Animation {
    stroke: Stroke,
    started: i64,
}

impl Animation {
    fn frame(self, now: i64) -> Option<i64> {
        let frame = now.checked_sub(self.started)?;
        (0..FRAMES).contains(&frame).then_some(frame)
    }
}

#[derive(Default)]
struct Melee {
    animation: Option<Animation>,
    last_tick: Option<i64>,
}

fn ordinary(mob: Entity<'_>) -> bool {
    // A still-funded digestive/scratch batch belongs to the existing behavior.
    // Its original target or interruption interaction has not been ported here.
    mob.flags() & ENTITY_ALIVE != 0
        && state(mob).is_some_and(|state| state.sleep == 0 && !state.pending())
}

fn prey(world: World<'_>, mob: Entity<'_>, ai: MobAi) -> Option<i32> {
    let id = ai.target(mob)?;
    let valid = entities::require().ok()?.with_entity(world, id, |target| {
        target.flags() & ENTITY_ALIVE != 0 && crate::mob_catalog::logical_entity_id(target) == HUSK
    })?;
    valid.then_some(id)
}

impl StatefulGoal for Melee {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        mob_ai::require().is_ok_and(|ai| prey(world, mob, ai).is_some() && ordinary(mob))
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.set_sprinting(mob, false);
        }
        // The original animation clock doesn't restart simply because its goal
        // stopped; its unsaved transient animation expires on actual world ticks.
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(now), Ok(ai), Ok(entities), Some(own), Some(own_body)) = (
            world.game_time(),
            mob_ai::require(),
            entities::require(),
            mob.view(),
            mob.body(),
        ) else {
            return;
        };
        if !ordinary(mob) || self.last_tick == Some(now) {
            return;
        }
        self.last_tick = Some(now);
        if self
            .animation
            .is_some_and(|animation| animation.frame(now).is_none())
        {
            self.animation = None;
        }
        let Some(id) = prey(world, mob, ai) else {
            return;
        };
        entities.with_entity(world, id, |target| {
            let (Some(view), Some(body), Some(eye)) =
                (target.view(), target.body(), target.eye_height())
            else {
                return;
            };
            let mut look = view.position;
            look[1] += eye;
            ai.look_at(mob, look);
            let width = own_body.max[0] - own_body.min[0] + body.max[0] - body.min[0] + 1.;
            let distance_sq: f64 = own
                .position
                .into_iter()
                .zip(view.position)
                .map(|(a, b)| (a - b).powi(2))
                .sum();
            let near = distance_sq < width * width;
            if near && ai.can_see(mob, target) {
                if self.animation.is_none() {
                    let Some(draw) = mob.combat_random_int(2) else {
                        return;
                    };
                    self.animation = Some(Animation {
                        stroke: if draw == 0 {
                            Stroke::Maul
                        } else {
                            Stroke::Swipe
                        },
                        started: now,
                    });
                }
                if self.animation.is_some_and(|animation| {
                    animation
                        .frame(now)
                        .is_some_and(|frame| animation.stroke.hits(frame))
                }) && let Some(damage) = mob.attribute_value("minecraft:attack_damage")
                {
                    // Actual ordinary mob attack, never a fixed health edit or
                    // manufactured attacker. Native cooldown/mitigation wins.
                    ai.attack(world, mob, id, damage as f32);
                }
            } else {
                ai.walk_to(mob, view.position, 1.3);
                ai.set_sprinting(mob, true);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_windows_are_two_adjacent_frames_without_restarting_the_clock() {
        let frames = |stroke: Stroke| {
            (0..FRAMES)
                .filter(|frame| stroke.hits(*frame))
                .collect::<Vec<_>>()
        };
        assert_eq!(frames(Stroke::Maul), [6, 7, 18, 19]);
        assert_eq!(frames(Stroke::Swipe), [6, 7, 16, 17]);
        let animation = Animation {
            stroke: Stroke::Maul,
            started: 100,
        };
        assert_eq!(animation.frame(100), Some(0));
        assert_eq!(animation.frame(124), Some(24));
        assert_eq!(animation.frame(125), None);
        assert_eq!(animation.frame(99), None);
    }
}
