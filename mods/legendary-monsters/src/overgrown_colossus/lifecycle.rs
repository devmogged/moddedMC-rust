//! IAnimatedMiniBoss inactivity, natural regeneration and return behavior.
//! These counters are not serialized in 2.2.4; the home block itself is.
use moddedmc_api::{content::World, entities::Entity};

use crate::{MOBS, arena, mini_boss};

use super::{Action, STATES, sleeping};

const HOME: &str = "legendary_monsters:colossus_home";

pub(super) struct Lifecycle {
    home: Option<[f64; 3]>,
    inactivity: u16,
    return_delay: u8,
    heal_delay: u8,
}

impl Default for Lifecycle {
    fn default() -> Self {
        Self {
            home: None,
            inactivity: 260,
            return_delay: 100,
            heal_delay: 60,
        }
    }
}

impl Lifecycle {
    fn tick(&mut self, age: i32, engaged: bool, idle: bool, away: bool) -> (bool, bool) {
        // First countdown before the distance check, second only when
        // targetless, after it. A nearby tick does not reset a partial return.
        if engaged {
            self.inactivity = 260;
        }
        self.inactivity = self.inactivity.saturating_sub(1);
        if self.inactivity == 0 && away {
            self.return_delay = self.return_delay.saturating_sub(1);
        }
        if engaged {
            self.heal_delay = 60;
        } else {
            if idle {
                self.heal_delay = self.heal_delay.saturating_sub(1);
            }
            self.inactivity = self.inactivity.saturating_sub(1);
        }
        let natural = !engaged && self.heal_delay == 0 && age % 15 == 0;
        let go_home = away && self.inactivity == 0 && self.return_delay == 0;
        if go_home {
            self.return_delay = 100;
        }
        (natural, go_home)
    }
}

pub(super) fn update(world: World<'_>, mob: Entity<'_>, engaged: bool) {
    let (Some(view), Some(age), Some(mobs)) = (mob.view(), mob.age(), MOBS.get()) else {
        return;
    };
    let Some(cached) = STATES.with(mob, |s| s.life.home) else {
        return;
    };
    let home = cached.unwrap_or_else(|| mini_boss::first_home(mob, view.position, HOME));
    let mut center = home;
    center[1] += 0.5;
    let away = arena::distance_squared(view.position, center) >= 225.0;
    let asleep = sleeping(mob);
    let Some((regenerate, go_home)) = STATES.with(mob, |s| {
        s.life.home = Some(home);
        s.life
            .tick(age, engaged, !asleep && s.action == Action::Idle, away)
    }) else {
        return;
    };
    if go_home {
        mini_boss::travel_home(world, mob, home, view.yaw, view.pitch);
    }
    if regenerate {
        mobs.heal(mob, 20.0);
    }
    // Colossus.tick adds a point even while fighting; this is distinct
    // from the idle heal inherited from IAnimatedMiniBoss.
    if age > 0 && age % 25 == 0 {
        mobs.heal(mob, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::Lifecycle;

    #[test]
    fn natural_healing_requires_sixty_idle_ticks_and_stops_on_reengagement() {
        let mut life = Lifecycle::default();
        for age in 1..=30 {
            assert!(!life.tick(age, false, false, false).0);
        }
        for age in 31..90 {
            assert!(!life.tick(age, false, true, false).0);
        }
        assert!(life.tick(90, false, true, false).0);
        assert!(!life.tick(105, true, true, false).0);
        assert!(!life.tick(120, false, true, false).0);
        assert_eq!(life.heal_delay, 59);
    }

    #[test]
    fn distance_only_consumes_return_ticks_after_inactivity() {
        let mut life = Lifecycle::default();
        for age in 1..=130 {
            assert!(!life.tick(age, false, true, true).1);
        }
        assert_eq!((life.inactivity, life.return_delay), (0, 100));
        for age in 131..=229 {
            assert!(!life.tick(age, false, true, true).1);
        }
        assert!(!life.tick(230, false, true, false).1);
        assert!(life.tick(231, false, true, true).1);
        assert_eq!(life.return_delay, 100);
        assert!(!life.tick(232, true, true, true).1);
        assert_eq!(life.inactivity, 259);
    }
}
