//! AnteaterAIRaidNest, Alex's Mobs 1.22.9. The selector owns the path and
//! interaction timers. The eat cooldown is a durable property of the animal.
use super::{State, baby};
use crate::{anthill::raid, random};
use moddedmc_api::{
    Pos,
    content::World,
    entities::Entity,
    mob_ai::{self, StatefulGoal},
    mobs,
};

const REACH: f64 = 1.2;

#[derive(Default)]
pub(super) struct Raid {
    nest: Pos,
    search_delay: u16,
    attempts: i32,
    stay_limit: i32,
    idle: u16,
    eating_limit: u16,
    tongue: bool,
}

impl Raid {
    fn path(&self, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            let [x, _, z] = self.nest.center();
            ai.walk_to(mob, [x, f64::from(self.nest.y + 1), z], 1.);
        }
    }

    // MoveToBlockGoal measures the distance to the centre of the block above
    // the nest. The subclass then independently checks horizontal block coords.
    // Keep the two adjustments: they share the timeout and repath counter.
    fn approach(&mut self, at: [f64; 3]) -> (bool, bool) {
        let target = self.nest.offset(0, 1, 0);
        let mut repath = false;
        let horizontal = Self::in_reach(target, at);
        for reached in [
            crate::pack2_items::distance(target.center(), at) < REACH,
            horizontal,
        ] {
            if reached {
                self.attempts -= 1;
            } else {
                self.attempts += 1;
                repath |= self.attempts % 40 == 0;
            }
        }
        (horizontal, repath)
    }

    fn in_reach(target: Pos, at: [f64; 3]) -> bool {
        let dx = f64::from(target.x) - at[0].floor();
        let dz = f64::from(target.z) - at[2].floor();
        dx * dx + dz * dz < REACH * REACH
    }

    fn action_due(&self) -> bool {
        self.idle >= 20 && self.idle.is_multiple_of(20)
    }
}

impl StatefulGoal for Raid {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if baby(mob) {
            return false;
        }
        if self.search_delay > 0 {
            self.search_delay -= 1;
            return false;
        }
        self.search_delay = (200 + random(200) as u16).div_ceil(2);
        if State::load(mob).cooldown > 0 {
            return false;
        }
        let Some(nest) = mob
            .view()
            .and_then(|v| raid::nearest(world, Pos::from_coords(v.position)))
        else {
            return false;
        };
        self.nest = nest;
        true
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        (-self.stay_limit..=1200).contains(&self.attempts)
            && self.idle <= self.eating_limit
            && State::load(mob).cooldown == 0
            && raid::valid(world, self.nest)
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.attempts = 0;
        self.idle = 0;
        self.tongue = false;
        self.stay_limit = 1200 + random(1200 + random(1200)) as i32;
        self.eating_limit = 150 + random(200) as u16;
        self.path(mob);
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        let mut state = State::load(mob);
        state.reset_cooldown(random(1000));
        state.save(mob);
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(view), Ok(ai)) = (mob.view(), mob_ai::require()) else {
            return;
        };
        let (reached, repath) = self.approach(view.position);
        if repath {
            self.path(mob);
        }
        if !reached || self.idle > self.eating_limit {
            return;
        }

        let [x, _, z] = self.nest.center();
        ai.look_at(mob, [x, f64::from(self.nest.y - 1), z]);
        let mut state = State::load(mob);
        if self.action_due() {
            self.tongue = random(2) == 0;
            // Griefing only gates interaction, not moving, digging or cooldown.
            if mobs::require()
                .is_ok_and(|m| m.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true))
                && raid::act(world, self.nest, mob, self.tongue)
                && state.ant_ticks == 0
            {
                // A nest meal is not a live ant capture (no increment to eaten).
                state.ant_ticks = 12;
            }
        }
        self.idle += 1;
        if state.slash == 0 && state.tongue == 0 {
            if self.tongue {
                state.tongue = 10;
            } else {
                state.slash = 20;
                state.left = random(2) == 0;
            }
        }
        state.save(mob);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raid_reach_uses_floored_horizontal_coords_but_keeps_vanilla_path_clock() {
        let mut goal = Raid {
            nest: Pos { x: -3, y: 63, z: 5 },
            ..Default::default()
        };
        assert_eq!(goal.approach([-2.1, 64., 5.5]), (true, false));
        assert_eq!(goal.attempts, -2);
        // Standing one block away and several blocks above still counts.
        assert_eq!(goal.approach([-1.5, 68., 5.5]), (true, false));
        assert_eq!(goal.attempts, -2);
        // A diagonal neighbour is outside the 1.2-block radius.
        goal.attempts = 38;
        assert_eq!(goal.approach([-1.5, 64., 6.5]), (false, true));
        assert_eq!(goal.attempts, 40);
    }

    #[test]
    fn raid_waits_twenty_ticks_between_actions_and_resets_the_ant_counter() {
        let mut goal = Raid::default();
        for tick in 0..=60 {
            goal.idle = tick;
            assert_eq!(goal.action_due(), matches!(tick, 20 | 40 | 60));
        }
        let mut state = State {
            eaten: 2,
            ..Default::default()
        };
        state.reset_cooldown(999);
        assert_eq!((state.eaten, state.cooldown), (0, 1599));
        state.reset_cooldown(0);
        assert_eq!(state.cooldown, 600);
    }
}
