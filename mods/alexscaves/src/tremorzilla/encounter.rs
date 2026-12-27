//! The released retaliation goal owns movement and aim before an autonomous
//! shot. Mounted control, follow commands and breeding retain their selectors.
use moddedmc_api::{
    content::World,
    entities::Entity,
    mob_ai::{self, StatefulGoal},
    mobs,
};

use super::{beam, combat};

#[derive(Default)]
pub(crate) struct Attack {
    last_path_target: Option<[f64; 3]>,
}

fn eligible(world: World<'_>, mob: Entity<'_>) -> bool {
    mobs::require().is_ok_and(|api| api.passengers(mob).is_empty())
        && beam::target(world, mob).is_some()
}

impl StatefulGoal for Attack {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        eligible(world, mob) && !crate::dinosaur_dance::dancing(world, mob)
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        // This gate governs new autonomous admission only. Preserve the
        // current active attack, beam and animation transition semantics.
        eligible(world, mob)
    }

    fn start(&mut self, _: World<'_>, _: Entity<'_>) {
        self.last_path_target = None;
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Ok(api), Ok(ai), Some(target), Some(body), Some(view)) = (
            mobs::require(),
            mob_ai::require(),
            beam::target(world, mob),
            mob.body(),
            mob.view(),
        ) else {
            return;
        };
        let Some((key, now, _)) = super::location(world, mob, api) else {
            return;
        };
        if beam::is_firing(key) {
            ai.stop(mob);
            return;
        }
        beam::request_autonomous(mob, key);
        if !beam::pending(mob) && !combat::fixes_wild_look(key, now) {
            ai.look_at(mob, target.eye);
        }
        let width = body.max[0] - body.min[0];
        let distance = crate::dinosaur_breeding::distance;
        let moved = self
            .last_path_target
            .is_none_or(|prior| distance(prior, target.feet) > width - 1.);
        let quarry_distance = distance(view.position, target.feet);
        let reach = width + target.width;
        let stopped_far = !ai.navigating(mob) && quarry_distance > reach + 1.;
        if (moved || stopped_far) && ai.walk_to(mob, target.feet, 1.) {
            self.last_path_target = Some(target.feet);
        }
        combat::wild_begin(world, mob, key, now, quarry_distance < reach + 3.);
    }
}
