//! RecruitFloatGoal (1.15.2): jump independently of navigation and orders.
//! The host exposes native water/lava contacts, not NeoForge FluidType tags.

use moddedmc_api::{content::World, entities::Entity, mob_ai::goal_phase};

use crate::MOB_AI;

fn check_due(last: &mut i64, now: i64) -> bool {
    if now.saturating_sub(*last) < 20 {
        return false;
    }
    // The source advances this clock even on dry land.
    *last = now;
    true
}

fn can_float(water: bool, lava: bool, water_height: f64) -> bool {
    // All registered recruits are adult-sized (vanilla getFluidJumpThreshold).
    lava || (water && water_height > 0.4)
}

pub(super) fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    match phase {
        goal_phase::CAN_START => {
            let Some(now) = world.game_time() else {
                return false;
            };
            if !check_due(
                &mut super::runtime()
                    .entry(mob.id())
                    .or_default()
                    .last_float_check,
                now,
            ) {
                return false;
            }
            let Some((water, _, lava)) = mob.water_contact() else {
                return false;
            };
            let depth = if water {
                mob.fluid_depths().unwrap_or_default()[0]
            } else {
                0.0
            };
            can_float(water, lava, depth)
        }
        // An active goal keeps working even when the water goes shallow.
        goal_phase::CONTINUE => mob.water_contact().is_some_and(|(water, _, _)| water),
        goal_phase::START => ai.set_sprinting(mob, true),
        goal_phase::STOP => ai.set_sprinting(mob, false),
        goal_phase::TICK => {
            if mob.combat_random_float().is_some_and(|roll| roll < 0.8) {
                ai.request_jump(mob);
            }
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_checks_every_twenty_game_ticks_even_after_a_dry_probe() {
        let mut last = 0;
        assert!(!check_due(&mut last, 19));
        assert!(check_due(&mut last, 20));
        assert!(!can_float(false, false, 0.0));
        assert!(!check_due(&mut last, 39));
        assert!(check_due(&mut last, 40));
        assert!(check_due(&mut last, 10_000));
        assert!(!check_due(&mut last, 10_000));
    }

    #[test]
    fn float_needs_deep_water_but_even_shallow_lava_starts_it() {
        assert!(!can_float(false, false, 1.0));
        assert!(!can_float(true, false, 0.4));
        assert!(can_float(true, false, 0.401));
        assert!(can_float(false, true, 0.0));
    }
}
