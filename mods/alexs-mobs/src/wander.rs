//! AnimalAIWanderRanged uses the full interval and only retries failed land searches in water.
use moddedmc_api::{
    Pos, abi,
    content::World,
    entities::Entity,
    mob_ai::{self, StatefulGoal},
    mobs,
};

#[derive(Default)]
pub(crate) struct Ranged {
    destination: [f64; 3],
    speed: f64,
}

fn can_move(kind: &str, mob: Entity<'_>) -> bool {
    match kind {
        super::jerboa::JERBOA => super::jerboa::travel(mob).is_none(),
        super::pack3::KANGAROO => super::pack3::lifecycle_travel(mob).is_none(),
        super::rain_frog::KIND => super::rain_frog::travel(mob).is_none(),
        super::sugar_glider::KIND => super::sugar_glider::can_wander(mob),
        _ => true,
    }
}

impl StatefulGoal for Ranged {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(m), Ok(ai)) = (mobs::require(), mob_ai::require()) else {
            return false;
        };
        let Some(kind) = m.kind(mob) else {
            return false;
        };
        let Some((interval, speed, horizontal, vertical)) = Self::release_parameters(kind) else {
            return false;
        };
        // Only the start predicate exempts a kangaroo carrying its joey.
        if (kind != super::pack3::KANGAROO && !m.passengers(mob).is_empty())
            || ai.idle_ticks(mob).is_none_or(|ticks| ticks >= 100)
            || !can_move(kind, mob)
            || mob.combat_random_int(interval) != Some(0)
        {
            return false;
        }
        let wet = mob.flags() & abi::ENTITY_IN_WATER != 0
            || mob.view().is_some_and(|view| {
                super::pack5::block_at(world, Pos::from_coords(view.position)).as_deref()
                    == Some("minecraft:bubble_column")
            });
        let land = || ai.sample_land_pos(mob, horizontal, vertical, None);
        let default = || ai.random_ground_position(mob, 10, 7, false);
        let target = if wet {
            land().or_else(default)
        } else if mob.combat_random_float().is_some_and(|p| p < 0.001) {
            default()
        } else {
            land()
        };
        let Some(at) = target else {
            return false;
        };
        self.destination = at;
        self.speed = speed;
        true
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        mob_ai::require().is_ok_and(|ai| ai.navigating(mob))
            && mobs::require().is_ok_and(|m| {
                m.passengers(mob).is_empty() && m.kind(mob).is_some_and(|kind| can_move(kind, mob))
            })
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.walk_to(mob, self.destination, self.speed);
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}
