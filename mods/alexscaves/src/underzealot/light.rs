//! UnderzealotBreakLightGoal in the released 2.0.2 behavior.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    entities::Entity,
    equipment,
    mob_ai::{self, Goal, StatefulGoal, goal_control},
    mobs,
};

use crate::forlorn_light::{self, Scan, Search};

const TAG: &str = "alexscaves:underzealot_light_sources";
const REACH_SQUARED: f64 = 4.;
const APPROACH_LIMIT: i64 = 1_200;
const BREAK_FRAME: i64 = 10;

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mob_ai::require_stateful_goals()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add::<BreakLight>(
            reg,
            &Goal {
                kind: super::ID,
                key: 0x756e_6465_726c_6974,
                priority: 7,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )
}

#[derive(Default)]
struct BreakLight {
    search: Option<Search>,
    next_search: i64,
    active: Option<Light>,
}

struct Light {
    pos: Pos,
    state: u32,
    expires: i64,
    swing: Option<i64>,
}

fn idle(world: World<'_>, mob: Entity<'_>) -> bool {
    !super::ambush::digging(world, mob)
        && super::carried(world, mob).is_none()
        && equipment::require().is_ok_and(|api| api.living_held_item(mob, true).is_none())
        && mobs::require()
            .ok()
            .and_then(|mobs| mobs.uuid(mob))
            .is_some_and(|member| {
                super::packs(|p| p.0.get(&member).is_none_or(|node| node.before.is_none()))
            })
}

impl StatefulGoal for BreakLight {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(now), Some(view)) = (world.game_time(), mob.view()) else {
            return false;
        };
        if now < self.next_search || !idle(world, mob) {
            self.search = None;
            return false;
        }
        let scan = self
            .search
            .get_or_insert_with(|| Search::new(view.position))
            .next(world, TAG, |_| true);
        if matches!(scan, Scan::Pending) {
            return false;
        }
        self.search = None;
        self.next_search = now + 500 + i64::from(mob.world_random_int(1_000).unwrap_or(0));
        let Scan::Light(pos) = scan else { return false };
        // MoveToBlockGoal selects first, then rejects that attempt if its
        // collider ray is blocked. It does not fall through to another lamp.
        if !forlorn_light::eye_position(mob, view.position)
            .is_some_and(|from| forlorn_light::visible(world, from, pos))
        {
            return false;
        }
        self.active = world.block_state(pos).map(|state| Light {
            pos,
            state,
            expires: now + APPROACH_LIMIT,
            swing: None,
        });
        self.active.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.active.as_ref().is_some_and(|light| {
            world.game_time().is_some_and(|now| now < light.expires)
                && idle(world, mob)
                && world.block_state(light.pos) == Some(light.state)
        })
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(active), Some(now), Some(view), Ok(ai)) = (
            self.active.as_mut(),
            world.game_time(),
            mob.view(),
            mob_ai::require(),
        ) else {
            return;
        };
        let point = active.pos.center();
        if super::d2(view.position, point) > REACH_SQUARED
            || !forlorn_light::eye_position(mob, view.position)
                .is_some_and(|from| forlorn_light::visible(world, from, active.pos))
        {
            active.swing = None;
            if !ai.navigating(mob) || now % 40 == 0 {
                ai.walk_to(mob, point, 1.);
            }
            return;
        }
        ai.stop(mob);
        ai.look_at(mob, point);
        match active.swing {
            None => {
                active.swing = Some(now);
                if let Ok(eq) = equipment::require() {
                    eq.swing_living_arm(mob, true);
                }
            }
            Some(started) if now.saturating_sub(started) >= BREAK_FRAME => {
                // Check the same real state at the bite, not just when choosing the path.
                if world.block_state(active.pos) == Some(active.state)
                    && forlorn_light::eligible(active.state, TAG)
                {
                    world.destroy(active.pos, true);
                }
                self.active = None;
            }
            _ => {}
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.active = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}
