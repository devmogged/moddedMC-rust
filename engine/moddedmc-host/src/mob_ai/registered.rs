//! Native goals installed on both fresh and restored logical mobs.
use std::sync::Arc;

use moddedmc_api::abi::{self, Reg, Str, code, native_goal_kind as id};
use pumpkin_core::entity::{
    EntityBase,
    ai::{
        goal::{
            active_target::{ActiveTargetGoal, TargetCondition},
            beg::BegGoal,
            follow_owner::FollowOwnerGoal,
            leap_at_target::LeapAtTargetGoal,
            look_around::RandomLookAroundGoal,
            look_at_entity::LookAtEntityGoal,
            melee_attack::MeleeAttackGoal,
            owner_hurt_by_target::OwnerHurtByTargetGoal,
            owner_hurt_target::OwnerHurtTargetGoal,
            revenge::RevengeGoal,
            sit_when_ordered_to::SitWhenOrderedToGoal,
            swim::SwimGoal,
        },
        target_match::TargetMatch,
    },
    mob::Mob,
};
use pumpkin_data::entity::EntityType;

pub static TABLE: abi::MobGoalsV1 = abi::MobGoalsV1 {
    size: size_of::<abi::MobGoalsV1>(),
    add,
};

#[derive(Clone, Copy)]
pub(super) enum Native {
    Swim,
    Sit,
    Follow(f64, f32, f32),
    Leap(f32),
    Melee(f64, bool),
    Beg(f32),
    Look(&'static EntityType, f32),
    LookAround,
    Defend,
    Assist,
    Revenge(bool),
    Untamed(TargetMatch, bool),
}

unsafe extern "C" fn add(reg: Reg, kind: Str, def: *const abi::NativeGoalDefinition) -> i32 {
    // SAFETY: the mod lends the definition and strings for registration only.
    let Some(def) = (unsafe { def.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    if def.target.len > 256 || (def.target.len != 0 && def.target.ptr.is_null()) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: this checked slice is borrowed from the live definition.
    let Ok(name) = std::str::from_utf8(unsafe { def.target.bytes() }) else {
        return code::INVALID_DEFINITION;
    };
    let Some(goal) = Native::resolve(def, name) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the registry and species are borrowed for this synchronous call.
    let Some(ai) = (unsafe { super::staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    ai.native.push((def.priority, goal));
    code::OK
}

impl Native {
    fn resolve(def: &abi::NativeGoalDefinition, name: &str) -> Option<Self> {
        let target = || EntityType::from_name(name.strip_prefix("minecraft:")?);
        let speed = def.speed.is_finite() && def.speed > 0.;
        let range = def.distance.is_finite() && def.distance > 0.;
        Some(match def.goal {
            id::SWIM => Self::Swim,
            id::SIT_WHEN_ORDERED_TO => Self::Sit,
            id::FOLLOW_OWNER
                if speed && range && (0.0..def.distance).contains(&def.stop_distance) =>
            {
                Self::Follow(def.speed, def.distance, def.stop_distance)
            }
            id::LEAP_AT_TARGET if range => Self::Leap(def.distance),
            id::MELEE_ATTACK if speed => Self::Melee(def.speed, def.option),
            id::BEG if range => Self::Beg(def.distance),
            id::LOOK_AT_ENTITY if range => Self::Look(target()?, def.distance),
            id::LOOK_AROUND => Self::LookAround,
            id::OWNER_HURT_BY_TARGET => Self::Defend,
            id::OWNER_HURT_TARGET => Self::Assist,
            id::REVENGE => Self::Revenge(def.option),
            id::UNTAMED_TARGET => Self::Untamed(
                if name.is_empty() {
                    TargetMatch::Mob
                } else {
                    TargetMatch::Type(target()?)
                },
                def.option,
            ),
            _ => return None,
        })
    }

    pub(super) fn install(
        self,
        entity: &Arc<dyn EntityBase>,
        mob: &dyn Mob,
        priority: u8,
        filter: Option<abi::TargetVetoCallback>,
    ) {
        let me = mob.get_mob_entity();
        let goals = &me.goals_selector;
        let targets = &me.target_selector;
        match self {
            Self::Swim => goals.add_goal(priority, Box::new(SwimGoal::default())),
            Self::Sit => goals.add_goal(priority, Box::new(SitWhenOrderedToGoal::new())),
            Self::Follow(speed, start, stop) => {
                goals.add_goal(priority, FollowOwnerGoal::new(speed, start, stop));
            }
            Self::Leap(motion) => goals.add_goal(priority, Box::new(LeapAtTargetGoal::new(motion))),
            Self::Melee(speed, memory) => {
                goals.add_goal(priority, Box::new(MeleeAttackGoal::new(speed, memory)));
            }
            Self::Beg(range) => goals.add_goal(priority, BegGoal::new(range)),
            Self::Look(target, range) => goals.add_goal(
                priority,
                Box::new(LookAtEntityGoal::matching_entity(
                    Arc::downgrade(entity),
                    TargetMatch::Type(target),
                    range,
                    0.02,
                    false,
                )),
            ),
            Self::LookAround => goals.add_goal(priority, Box::new(RandomLookAroundGoal::default())),
            Self::Defend => targets.add_goal(priority, OwnerHurtByTargetGoal::new()),
            Self::Assist => targets.add_goal(priority, OwnerHurtTargetGoal::new()),
            Self::Revenge(alert) => {
                let revenge = RevengeGoal::new(true);
                targets.add_goal(
                    priority,
                    Box::new(if alert {
                        revenge.alerting_others()
                    } else {
                        revenge
                    }),
                );
            }
            Self::Untamed(target, visible) => {
                let mut goal = ActiveTargetGoal::with_default(me, target, visible)
                    .when(TargetCondition::Untamed);
                if let Some(filter) = filter {
                    goal = goal.filtering(move |mob, candidate, reason| {
                        super::filter_target([filter], mob, candidate, reason)
                    });
                }
                targets.add_goal(priority, goal);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_invalid_follow_ranges_and_unknown_targets() {
        let mut def = abi::NativeGoalDefinition {
            goal: id::FOLLOW_OWNER,
            priority: 6,
            option: false,
            speed: 1.,
            distance: 10.,
            stop_distance: 2.,
            target: Str::EMPTY,
        };
        assert!(matches!(
            Native::resolve(&def, ""),
            Some(Native::Follow(1., 10., 2.))
        ));
        for stop in [f32::NAN, -1., 10., 11.] {
            def.stop_distance = stop;
            assert!(Native::resolve(&def, "").is_none());
        }
        def.goal = id::UNTAMED_TARGET;
        assert!(Native::resolve(&def, "other:player").is_none());
        assert!(Native::resolve(&def, "minecraft:missing_entity").is_none());
        assert!(
            matches!(Native::resolve(&def, "minecraft:player"), Some(Native::Untamed(TargetMatch::Type(t), false)) if t == &EntityType::PLAYER)
        );
    }
}
