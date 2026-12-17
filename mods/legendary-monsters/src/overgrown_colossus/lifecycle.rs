//! IAnimatedMiniBoss inactivity, natural regeneration and return behavior.
//! These counters are not serialized in 2.2.4; the home block itself is.
use moddedmc_api::{content::World, entities::Entity};

use crate::{MOBS, mini_boss};

use super::{Action, STATES, sleeping};

const HOME: &str = "legendary_monsters:colossus_home";

pub(super) struct Lifecycle {
    home: Option<[f64; 3]>,
    returning: mini_boss::HomeReturn,
    healing: mini_boss::IdleHealing,
}

impl Default for Lifecycle {
    fn default() -> Self {
        Self {
            home: None,
            returning: mini_boss::HomeReturn::default(),
            healing: mini_boss::IdleHealing::default(),
        }
    }
}

impl Lifecycle {
    fn tick(&mut self, age: i32, engaged: bool, idle: bool, away: bool) -> (bool, bool) {
        let natural = self.healing.tick(age, engaged, idle);
        let go_home = self.returning.tick(engaged, away);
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
    let away = mini_boss::outside_home_range(view.position, home);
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
        mobs.heal(mob, mini_boss::IDLE_HEAL_AMOUNT);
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
        assert_eq!(life.healing.remaining(), 59);
    }
}
