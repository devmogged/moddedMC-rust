//! HurtByTarget admission and same-species alerting from the released 2.0.2 goal.

use moddedmc_api::{
    RegistrationError, Registry,
    abi::{ENTITY_ALIVE, native_target_predicate},
    content::World,
    entities::{self, Entity},
    mob_ai::{self, Goal, StatefulGoal, goal_control},
};

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mob_ai::require_stateful_goals()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add::<Revenge>(
            reg,
            &Goal {
                kind: super::ID,
                key: 0x756e_6465_7276_656e,
                priority: 1,
                controls: goal_control::TARGET,
            },
        )
}

fn forbidden(source: Entity<'_>) -> bool {
    matches!(
        crate::mob_catalog::logical_entity_id(source),
        super::ID | crate::watcher::ID | crate::forsaken::ID
    )
}

#[derive(Default)]
struct Revenge {
    last: Option<i32>,
    pending: Option<i32>,
    target: Option<i32>,
}

impl StatefulGoal for Revenge {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(ai), Ok(goals), Ok(es)) = (
            mob_ai::require(),
            mob_ai::require_goal_control(),
            entities::require(),
        ) else {
            return false;
        };
        let Some((target, timestamp)) = ai.last_hurt_by(mob) else {
            return false;
        };
        if self.last == Some(timestamp)
            || super::targeting_blocked(world, mob)
            || goals.target_predicates(mob, target) & native_target_predicate::CAN_ATTACK == 0
            || es.with_entity(world, target, |source| {
                source.flags() & ENTITY_ALIVE != 0 && !forbidden(source)
            }) != Some(true)
        {
            return false;
        }
        self.pending = Some(timestamp);
        self.target = Some(target);
        true
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(target), Some(here), Some(range), Ok(goals), Ok(es)) = (
            self.target,
            mob.view(),
            mob.attribute_value("minecraft:follow_range"),
            mob_ai::require_goal_control(),
            entities::require(),
        ) else {
            return false;
        };
        !super::targeting_blocked(world, mob)
            && goals.target(mob) == Some(target)
            && goals.target_predicates(mob, target) & native_target_predicate::CAN_ATTACK != 0
            && es.with_entity(world, target, |source| {
                source.flags() & ENTITY_ALIVE != 0
                    && !forbidden(source)
                    && source.view().is_some_and(|view| {
                        super::d2(here.position, view.position) <= range * range
                    })
            }) == Some(true)
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(target), Some(body), Some(range), Ok(goals), Ok(es)) = (
            self.target,
            mob.body(),
            mob.attribute_value("minecraft:follow_range"),
            mob_ai::require_goal_control(),
            entities::require(),
        ) else {
            return;
        };
        if !goals.set_target(world, mob, Some(target)) {
            return;
        }
        self.last = self.pending.take();
        // Vanilla HurtByTargetGoal alerts idle instances of the exact
        // logical class within its own follow range and ten vertical blocks.
        // A same-carrier zombie is not a member of this released species.
        let spread = [range, 10., range];
        let min = std::array::from_fn(|i| body.min[i] - spread[i]);
        let max = std::array::from_fn(|i| body.max[i] + spread[i]);
        for id in es.entities_matching(
            world,
            min,
            max,
            mob.id(),
            moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
        ) {
            es.with_entity(world, id, |peer| {
                if crate::mob_catalog::logical_entity_id(peer) == super::ID
                    && peer.flags() & ENTITY_ALIVE != 0
                    && goals.target(peer).is_none()
                    && !super::targeting_blocked(world, peer)
                    && goals.target_predicates(peer, target) & native_target_predicate::CAN_ATTACK
                        != 0
                {
                    goals.set_target(world, peer, Some(target));
                }
            });
        }
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.pending = None;
        if let (Some(target), Ok(goals)) = (self.target.take(), mob_ai::require_goal_control())
            && goals.target(mob) == Some(target)
        {
            goals.set_target(world, mob, None);
        }
    }
}
