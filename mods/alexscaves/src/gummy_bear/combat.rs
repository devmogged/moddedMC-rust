//! Release 2.0.2 ordinary unpossessed, non-digesting Gummy Bear combat.
//! Fish capture/eating, young protection and visual clips are separate.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{ENTITY_ALIVE, ENTITY_NON_LIVING},
    content::{Content, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{
        self, Goal, MobAiExtension, NativeGoal, NearestTarget, StatefulGoal, goal_control,
        native_target_predicate,
    },
};

const CLIP_TICKS: i64 = 25;

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Carriers)?;
    entities.require_extension(EntitiesExtension::Data)?;
    entities.require_extension(EntitiesExtension::CollisionBox)?;
    entities.require_extension(EntitiesExtension::CombatRandom)?;
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    // The checked suffix also contains the native sprint flag setter.
    ai.require_extension(MobAiExtension::RandomGroundAway)?;
    mob_ai::require_goal_control()?;
    mob_ai::require_goals()?;
    mob_ai::require_timed_goals()?;
    mob_ai::require_stateful_goals()?;
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    mob_ai::require_goals().map_err(missing)?.add(
        reg,
        super::ID,
        1,
        NativeGoal::Revenge {
            alert_others: false,
        },
    )?;
    // Released ordinary proactive Husk target, after revenge. The native
    // selector matches the actual vanilla class, not a mod's carrier.
    mob_ai::require_timed_goals().map_err(missing)?.add_target(
        reg,
        super::ID,
        4,
        NearestTarget {
            target: "minecraft:husk",
            check_interval: 10,
            check_visibility: true,
            check_can_navigate: false,
        },
    )?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<Melee>(
            reg,
            &Goal {
                kind: super::ID,
                key: 0x6775_6d6d_796d_656c,
                priority: 2,
                controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
            },
        )
}

/// Only the ordinary live target path is selected here; preserve the existing
/// paid sleep and scratch owner and the separate spell/fish behavior.
fn ordinary(bear: Entity<'_>) -> bool {
    super::state(bear).is_some_and(|state| state.sleep == 0 && !state.pending())
        && !crate::licowitch::has_possession_marker(bear)
}

pub fn accepts_retaliation(bear: Entity<'_>, target: Entity<'_>) -> bool {
    ordinary(bear) && crate::mob_catalog::logical_entity_id(target) != "alexscaves:sweetish_fish"
}

fn retained(world: World<'_>, bear: Entity<'_>) -> Option<i32> {
    if !ordinary(bear) {
        return None;
    }
    let ai = mob_ai::require_goal_control().ok()?;
    let id = ai.target(bear)?;
    if ai.target_predicates(bear, id) & native_target_predicate::CAN_ATTACK == 0 {
        return None;
    }
    (entities::require().ok()?.with_entity(world, id, |target| {
        target.flags() & (ENTITY_ALIVE | ENTITY_NON_LIVING) == ENTITY_ALIVE
            && crate::mob_catalog::logical_entity_id(target) != "alexscaves:sweetish_fish"
    }) == Some(true))
    .then_some(id)
}

#[derive(Clone, Copy)]
enum Clip {
    Maul,
    Swipe,
}

impl Clip {
    fn striking(self, frame: i64) -> bool {
        (6..=7).contains(&frame)
            || match self {
                Self::Maul => (18..=19).contains(&frame),
                Self::Swipe => (16..=17).contains(&frame),
            }
    }
}

#[derive(Default)]
struct Melee {
    active: Option<(Clip, i64)>,
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

impl StatefulGoal for Melee {
    fn can_start(&mut self, world: World<'_>, bear: Entity<'_>) -> bool {
        retained(world, bear).is_some()
    }

    fn should_continue(&mut self, world: World<'_>, bear: Entity<'_>) -> bool {
        self.can_start(world, bear)
    }

    fn tick(&mut self, world: World<'_>, bear: Entity<'_>) {
        let (Some(id), Some(now), Some(here), Some(body), Ok(es), Ok(ai)) = (
            retained(world, bear),
            world.game_time(),
            bear.view(),
            bear.body(),
            entities::require(),
            mob_ai::require(),
        ) else {
            return;
        };
        if self
            .active
            .is_some_and(|(_, started)| now - started >= CLIP_TICKS)
        {
            self.active = None;
        }
        es.with_entity(world, id, |target| {
            if ai.target(bear) != Some(id)
                || target.flags() & (ENTITY_ALIVE | ENTITY_NON_LIVING) != ENTITY_ALIVE
                || !accepts_retaliation(bear, target)
            {
                return;
            }
            let (Some(there), Some(target_body), Some(eye)) =
                (target.view(), target.body(), target.eye_height())
            else {
                return;
            };
            let mut aim = there.position;
            aim[1] += eye;
            ai.look_at(bear, aim);
            let reach = body.max[0] - body.min[0] + target_body.max[0] - target_body.min[0] + 1.;
            let close = distance_squared(here.position, there.position) < reach * reach;
            if close && ai.can_see(bear, target) {
                if self.active.is_none() {
                    let clip = match bear.combat_random_int(2) {
                        Some(0) => Clip::Maul,
                        Some(1) => Clip::Swipe,
                        _ => return,
                    };
                    self.active = Some((clip, now));
                }
                if self
                    .active
                    .is_some_and(|(clip, started)| clip.striking(now - started))
                    && let Some(amount) = bear.attribute_value("minecraft:attack_damage")
                {
                    ai.attack(world, bear, id, amount as f32);
                }
            } else {
                ai.walk_to(bear, there.position, 1.3);
                ai.set_sprinting(bear, true);
            }
        });
    }

    fn stop(&mut self, _: World<'_>, bear: Entity<'_>) {
        // The release does not cancel an existing animation in stop(); ongoing
        // clip time expires independently of the goal's next activation.
        if let Ok(ai) = mob_ai::require() {
            ai.set_sprinting(bear, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_two_released_attack_windows_are_distinct() {
        assert_eq!(
            (0..CLIP_TICKS)
                .filter(|&f| Clip::Maul.striking(f))
                .collect::<Vec<_>>(),
            [6, 7, 18, 19]
        );
        assert_eq!(
            (0..CLIP_TICKS)
                .filter(|&f| Clip::Swipe.striking(f))
                .collect::<Vec<_>>(),
            [6, 7, 16, 17]
        );
        assert!(!Clip::Maul.striking(25));
        assert!(!Clip::Swipe.striking(25));
    }
}
