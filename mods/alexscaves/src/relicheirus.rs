//! Relicheirus feeding pose, native defence, and regeneration from release 2.0.2.
mod forest_push;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{self, native_target_predicate},
    content::World,
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, NativeGoal, StatefulGoal, goal_control},
    mobs::{self, MobsExtension},
};

pub(crate) const PREDATOR: &str = "alexscaves:relicheirus";
pub(crate) const PREY: &str = "alexscaves:trilocaris";

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::MobGeometry)?;
    entities.require_extension(EntitiesExtension::CombatEffects)?;
    entities.require_extension(EntitiesExtension::CombatRandom)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_extension(MobAiExtension::NavigationQueries)?;
    ai.require_native_panic_state()?;
    mob_ai::require_goals()?;
    mob_ai::require_goal_control()?;
    mob_ai::require_stateful_goals()?;
    mobs::require_lifecycle()?;
    forest_push::require()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = |_| RegistrationError::InvalidDefinition;
    let kind = PREDATOR;
    // The release-generated registration still owns carrier replacement, breeding, and idle goals.
    mob_ai::require_stateful_goals()
        .map_err(invalid)?
        .add::<Hunt>(
            registry,
            &Goal {
                kind,
                key: 0x09ce_f7b3_1689_7c37,
                priority: 1,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    mob_ai::require_goals().map_err(invalid)?.add(
        registry,
        kind,
        1,
        NativeGoal::Revenge {
            alert_others: false,
        },
    )?;
    // Timed vanilla target lookup excludes logical species, even if its
    // carrier is the same fish. Keep the release's visible, no-path scan.
    mob_ai::require_stateful_goals()
        .map_err(invalid)?
        .add::<AcquirePrey>(
            registry,
            &Goal {
                kind,
                key: 0x76e8_91e4_df76_52e2,
                priority: 2,
                controls: goal_control::TARGET | goal_control::REDUCED_TICK,
            },
        )?;
    forest_push::register(registry)?;
    mobs::require_lifecycle().map_err(invalid)?.configure(
        registry,
        kind,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )
}

#[derive(Default)]
struct AcquirePrey {
    target: Option<i32>,
    unseen: u8,
}

fn distance_sq(one: [f64; 3], other: [f64; 3]) -> f64 {
    (0..3).map(|axis| (one[axis] - other[axis]).powi(2)).sum()
}

fn follow_range(mob: Entity<'_>) -> f64 {
    mob.attribute_value("minecraft:follow_range")
        .unwrap_or(35.0)
}

fn eligible_prey(mob: Entity<'_>, candidate: Entity<'_>) -> bool {
    candidate.flags() & ENTITY_ALIVE != 0
        && crate::mob_catalog::logical_entity_id(candidate) == PREY
        && mob_ai::require_goal_control().is_ok_and(|goals| {
            goals.target_predicates(mob, candidate.id()) & native_target_predicate::CAN_ATTACK != 0
        })
}

impl StatefulGoal for AcquirePrey {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(ai), Ok(entities), Some(pose), Some(body)) = (
            mob_ai::require(),
            entities::require(),
            mob.view(),
            mob.body(),
        ) else {
            return false;
        };
        self.target = None;
        if mob.combat_random_int(100) != Some(0) {
            return false;
        }
        let range = follow_range(mob);
        let extents = [range, 4.0, range];
        let min = std::array::from_fn(|axis| body.min[axis] - extents[axis]);
        let max = std::array::from_fn(|axis| body.max[axis] + extents[axis]);
        let mut closest = range * range;
        for id in entities.entities_matching(
            world,
            min,
            max,
            mob.id(),
            moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
        ) {
            entities.with_entity(world, id, |candidate| {
                let Some(view) = candidate.view() else { return };
                let distance = distance_sq(pose.position, view.position);
                if distance <= closest
                    && eligible_prey(mob, candidate)
                    && ai.can_see(mob, candidate)
                {
                    self.target = Some(id);
                    closest = distance;
                }
            });
        }
        self.target.is_some()
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.unseen = 0;
        if let Ok(ai) = mob_ai::require() {
            ai.set_target(world, mob, self.target);
        }
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(target), Some(pose), Ok(ai), Ok(entities)) = (
            self.target,
            mob.view(),
            mob_ai::require(),
            entities::require(),
        ) else {
            return false;
        };
        ai.target(mob) == Some(target)
            && entities.with_entity(world, target, |candidate| {
                if !eligible_prey(mob, candidate)
                    || !candidate.view().is_some_and(|view| {
                        distance_sq(pose.position, view.position) <= follow_range(mob).powi(2)
                    })
                {
                    return false;
                }
                if ai.can_see(mob, candidate) {
                    self.unseen = 0;
                } else {
                    self.unseen = self.unseen.saturating_add(1);
                }
                self.unseen <= 60
            }) == Some(true)
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require()
            && self.target.is_some()
            && ai.target(mob) == self.target
        {
            ai.set_target(world, mob, None);
        }
        *self = Self::default();
    }
}

pub(crate) use forest_push::{
    FALLING_TREE, TreeFactory, actor_event, meal, publish_ready, register_kind,
};

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    forest_push::tick(world, mob);
    if mob.age().is_some_and(|age| age > 0 && age % 100 == 0)
        && let Ok(mobs) = mobs::require()
        && mobs
            .health(mob)
            .is_some_and(|(health, maximum)| health > 0.0 && health < maximum)
    {
        mobs.heal(mob, 2.0);
    }
}

#[derive(Clone, Copy)]
enum Action {
    Slash,
    Peck,
}

impl Action {
    fn length(self) -> u8 {
        match self {
            Self::Slash => 20,
            Self::Peck => 50,
        }
    }
    fn damage_frame(self, age: u8) -> bool {
        match self {
            Self::Slash => (8..=10).contains(&age),
            Self::Peck => (45..=50).contains(&age),
        }
    }
}

#[derive(Default)]
pub(crate) struct Hunt {
    target: Option<i32>,
    move_in: u8,
    action: Option<(Action, u8)>,
}

struct Victim {
    view: abi::EntityView,
    eye: [f64; 3],
    width: f64,
    prey: bool,
}

fn victim(entity: Entity<'_>) -> Option<Victim> {
    let kind = crate::mob_catalog::logical_entity_id(entity);
    if entity.flags() & ENTITY_ALIVE == 0 || kind == PREDATOR {
        return None;
    }
    let body = entity.body()?;
    let view = entity.view()?;
    let eye = [
        view.position[0],
        view.position[1] + entity.eye_height()?,
        view.position[2],
    ];
    Some(Victim {
        view,
        eye,
        width: body.max[0] - body.min[0],
        prey: kind == PREY,
    })
}

fn mouth(pose: abi::EntityView, eyes: f64, age: u8) -> [f64; 3] {
    let y = (eyes + 1.0) * f64::from(age.saturating_sub(15).min(15)) / 15.0;
    let z = 1.5;
    let (pitch_sin, pitch_cos) = f64::from(pose.pitch).to_radians().sin_cos();
    let (yaw_sin, yaw_cos) = f64::from(pose.head_yaw).to_radians().sin_cos();
    let lifted = y * pitch_cos - z * pitch_sin;
    let forward = z * pitch_cos + y * pitch_sin;
    [
        pose.position[0] - forward * yaw_sin,
        pose.position[1] + lifted,
        pose.position[2] + forward * yaw_cos,
    ]
}

impl StatefulGoal for Hunt {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(api), Ok(ai)) = (entities::require(), mob_ai::require()) else {
            return false;
        };
        self.target = ai.target(mob).filter(|&id| {
            let can_attack = api.with_entity(world, id, |other| {
                if crate::mob_catalog::logical_entity_id(other) == PREDATOR {
                    // The release revenge selector explicitly excludes its own species.
                    ai.set_target(world, mob, None);
                    ai.remember_attacker(mob, None);
                    false
                } else {
                    victim(other).is_some()
                }
            });
            can_attack.unwrap_or(false)
        });
        self.target.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.target.is_some_and(|id| {
            mob_ai::require().ok().and_then(|ai| ai.target(mob)) == Some(id)
                && entities::require()
                    .ok()
                    .and_then(|api| api.with_entity(world, id, victim))
                    .flatten()
                    .is_some()
        })
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
        *self = Self::default();
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Some(view), Some(body), Ok(api), Ok(ai)) = (
            self.target,
            mob.view(),
            mob.body(),
            entities::require(),
            mob_ai::require(),
        ) else {
            return;
        };
        let Some(target) = api.with_entity(world, id, victim).flatten() else {
            return;
        };
        let displacement: [f64; 3] =
            std::array::from_fn(|i| target.view.position[i] - view.position[i]);
        let distance = displacement.into_iter().map(|v| v * v).sum::<f64>().sqrt();
        let reach = target.width + body.max[0] - body.min[0];
        ai.look_at(mob, target.eye);
        if !matches!(self.action, Some((Action::Peck, _))) {
            self.move_in = self.move_in.saturating_sub(1);
            if self.move_in == 0 {
                ai.walk_to(mob, target.view.position, 1.0);
                self.move_in = 4;
            }
        } else {
            ai.stop(mob);
        }
        if self.action.is_none() && distance < reach + 1.0 {
            self.action = Some((
                if target.prey {
                    Action::Peck
                } else {
                    Action::Slash
                },
                0,
            ));
            return;
        }
        let Some((action, previous)) = self.action else {
            return;
        };
        let age = previous + 1;
        self.action = (age < action.length()).then_some((action, age));
        match action {
            Action::Peck if target.prey && distance < 10.0 && age >= 20 => {
                let Some(eyes) = mob.eye_height() else {
                    return;
                };
                let contact = mouth(mob.view().unwrap_or(view), eyes, age);
                api.with_entity(world, id, |prey| {
                    prey.set_position(contact);
                    prey.reset_fall_distance();
                });
                if action.damage_frame(age) {
                    ai.attack(world, mob, id, 20.0);
                }
            }
            Action::Slash if !target.prey && action.damage_frame(age) && distance < reach + 2.0 => {
                let sight =
                    api.with_entity(world, id, |other| ai.can_see(mob, other)) == Some(true);
                if let (true, Some(amount), Ok(mobs)) = (
                    sight,
                    mob.attribute_value("minecraft:attack_damage"),
                    mobs::require(),
                ) {
                    ai.attack(world, mob, id, amount as f32);
                    api.with_entity(world, id, |other| {
                        mobs.projectile_knockback(
                            other,
                            0.5,
                            [displacement[0], displacement[2]],
                            None,
                        );
                    });
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_slash_and_peck_frames() {
        assert_eq!(
            (0..=20)
                .filter(|&n| Action::Slash.damage_frame(n))
                .collect::<Vec<_>>(),
            [8, 9, 10]
        );
        assert_eq!(
            (0..=51)
                .filter(|&n| Action::Peck.damage_frame(n))
                .collect::<Vec<_>>(),
            [45, 46, 47, 48, 49, 50]
        );
    }

    #[test]
    fn mouth_pose_lifts_from_lower_half_to_full_height() {
        let pose = abi::EntityView {
            position: [0.0, 100.0, 1.0],
            ..Default::default()
        };
        assert_eq!(mouth(pose, 5.0, 20), [0.0, 102.0, 2.5]);
        assert_eq!(mouth(pose, 5.0, 30), [0.0, 106.0, 2.5]);
        assert_eq!(mouth(pose, 5.0, 45), [0.0, 106.0, 2.5]);
    }
}
