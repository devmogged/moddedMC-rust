//! Released Gloomoth flap timing, shared across idle, repellent and light flights.

use std::{
    collections::HashSet,
    sync::{Mutex, OnceLock},
};

use moddedmc_api::{
    content::World,
    effects::{self, SOUND_AMBIENT},
    entities::{ENTITY_ALIVE, Entity},
    mob_ai::StatefulGoal,
    mobs,
};

type Actor = [u8; 16];

fn flying() -> &'static Mutex<HashSet<Actor>> {
    static FLYING: OnceLock<Mutex<HashSet<Actor>>> = OnceLock::new();
    FLYING.get_or_init(Mutex::default)
}

pub(super) fn is_flying(moth: Entity<'_>) -> bool {
    mobs::require().ok().and_then(|native| native.uuid(moth)).is_some_and(|id| {
        flying()
            .lock()
            .unwrap_or_else(|lock| lock.into_inner())
            .contains(&id)
    })
}

pub(super) fn set_flying(moth: Entity<'_>, active: bool) {
    let Ok(native) = mobs::require() else { return };
    native.set_no_gravity(moth, active);
    if let Some(id) = native.uuid(moth) {
        let mut states = flying().lock().unwrap_or_else(|lock| lock.into_inner());
        if active {
            states.insert(id);
        } else {
            states.remove(&id);
        }
    }
}

#[derive(Default)]
pub(super) struct Wingbeats {
    actor: Option<Actor>,
    amount_halves: i8,
    remaining: i32,
}

impl Wingbeats {
    fn moves(
        &mut self,
        flapping: bool,
        climbing: bool,
        delay: impl FnOnce() -> Option<i32>,
    ) -> bool {
        if climbing && self.amount_halves < 10 {
            self.amount_halves += 2;
        } else if !climbing && self.amount_halves > 0 {
            self.amount_halves -= 1;
        }
        if !flapping || self.amount_halves == 0 {
            return false;
        }
        let play = self.remaining <= 0;
        self.remaining -= 1;
        if play && let Some(extra) = delay() {
            self.remaining = 8 + extra;
            return true;
        }
        false
    }
}

impl StatefulGoal for Wingbeats {
    fn can_start(&mut self, _: World<'_>, moth: Entity<'_>) -> bool {
        self.actor = mobs::require().ok().and_then(|native| native.uuid(moth));
        self.actor.is_some() && moth.flags() & ENTITY_ALIVE != 0
    }

    fn should_continue(&mut self, _: World<'_>, moth: Entity<'_>) -> bool {
        moth.flags() & ENTITY_ALIVE != 0
    }

    fn tick(&mut self, world: World<'_>, moth: Entity<'_>) {
        let (Some(id), Some(view)) = (self.actor, moth.view()) else {
            return;
        };
        let airborne = flying()
            .lock()
            .unwrap_or_else(|lock| lock.into_inner())
            .contains(&id);
        if self.moves(airborne, view.motion[1] > 0., || moth.combat_random_int(10))
            && let Ok(sound) = effects::require()
        {
            sound.play_entity_sound(
                world,
                moth.id(),
                "alexscaves:gloomoth_flap",
                SOUND_AMBIENT,
                0.7,
                1.,
            );
        }
    }
}

impl Drop for Wingbeats {
    fn drop(&mut self) {
        if let Some(id) = self.actor {
            flying()
                .lock()
                .unwrap_or_else(|lock| lock.into_inner())
                .remove(&id);
        }
    }
}

#[test]
fn wingbeat_countdown_only_spends_ticks_while_wings_move_in_flight() {
    let mut timer = Wingbeats::default();
    assert!(timer.moves(true, true, || Some(0)));
    for _ in 0..50 {
        assert!(!timer.moves(false, false, || panic!("grounded")));
    }
    assert_eq!(timer.remaining, 8);
    for _ in 0..8 {
        assert!(!timer.moves(true, true, || panic!("not due")));
    }
    assert!(timer.moves(true, true, || Some(9)));
    assert_eq!(timer.remaining, 17);
}
