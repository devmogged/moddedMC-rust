//! Released Watcher camera, resistance clock and native victim cooldown.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable,
    abi::{ENTITY_ALIVE, ENTITY_IS_PLAYER},
    content::World,
    effects::{self, SOUND_HOSTILE},
    entities::{self, Entity},
    mobs, remote_view,
};

use crate::{discovery, release_settings};

const LAST_POSSESSED: &str = "alexscaves:watcher_last_possessed";
const SCARE: &str = "alexscaves:watcher_scare";
static SETTINGS: OnceLock<(bool, i32)> = OnceLock::new();

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let enabled = SETTINGS
        .get_or_init(|| {
            (
                discovery::startup_setting(release_settings::WATCHER_POSSESSION),
                discovery::startup_setting(release_settings::WATCHER_POSSESSION_COOLDOWN),
            )
        })
        .0;
    if enabled {
        remote_view::require_borrowed_camera()?;
        entities::require()?.require_opaque_data()?;
        effects::require()?.require_player_sound()?;
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Possession {
    active: Option<Active>,
    last_site: Option<[f64; 3]>,
    last_age: i32,
}

struct Active {
    victim: i32,
    clock: Resist,
}

struct Resist {
    ticks: u16,
    strength: f32,
    breakable: bool,
}

impl Default for Resist {
    fn default() -> Self {
        Self {
            ticks: 0,
            strength: 1.,
            breakable: false,
        }
    }
}

impl Resist {
    fn tick(&mut self, movement: bool) -> bool {
        self.ticks = self.ticks.saturating_add(1);
        if self.breakable && movement {
            self.strength += 0.07;
        }
        if self.ticks > 140 {
            self.strength += 0.1;
        }
        let escaped = self.strength >= 1. && self.ticks > 40;
        self.strength = (self.strength - 0.05).max(0.);
        self.breakable |= self.strength == 0.;
        escaped
    }
}

fn ready_for(player: Entity<'_>, now: i64, cooldown: i32) -> bool {
    if player.flags() & (ENTITY_ALIVE | ENTITY_IS_PLAYER) != (ENTITY_ALIVE | ENTITY_IS_PLAYER)
        || !mobs::require().is_ok_and(|api| matches!(api.game_mode(player), Some(0 | 2)))
    {
        return false;
    }
    let last = player
        .opaque_data(LAST_POSSESSED)
        .and_then(|data| data.try_into().ok())
        .map_or(0, i64::from_be_bytes);
    now.saturating_sub(last) >= i64::from(cooldown)
}

fn site_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

impl Possession {
    pub(super) fn observe(
        &mut self,
        world: World<'_>,
        watcher: Entity<'_>,
        victim: Entity<'_>,
        now: i64,
        distance: f64,
    ) {
        let Some(&(true, cooldown)) = SETTINGS.get() else {
            return;
        };
        let (Some(age), Ok(camera)) = (watcher.age(), remote_view::require_borrowed_camera())
        else {
            return;
        };
        if let Some(active) = &mut self.active {
            self.last_age = age;
            let ended = active.victim != victim.id()
                || distance < 1.
                || camera
                    .movement_keys(victim, watcher)
                    .is_none_or(|pressed| active.clock.tick(pressed));
            if ended {
                self.finish(world, watcher, now);
            }
            return;
        }
        if age.saturating_sub(self.last_age) <= 100
            || distance < 1.
            || !ready_for(victim, now, cooldown)
        {
            return;
        }
        let Some(view) = watcher.view() else {
            return;
        };
        let site = view.position.map(f64::floor);
        if self
            .last_site
            .is_some_and(|last| site_distance(site, last) <= 10.)
            || !camera.begin(victim, watcher)
        {
            return;
        }
        if !victim.set_opaque_data(LAST_POSSESSED, &now.to_be_bytes()) {
            camera.end(victim, watcher);
            return;
        }
        self.last_age = age;
        self.last_site = Some(site);
        self.active = Some(Active {
            victim: victim.id(),
            clock: Resist::default(),
        });
    }

    pub(super) fn finish(&mut self, world: World<'_>, watcher: Entity<'_>, now: i64) {
        let (Some(active), Ok(es)) = (self.active.take(), entities::require()) else {
            return;
        };
        es.with_entity(world, active.victim, |victim| {
            if let Ok(camera) = remote_view::require_borrowed_camera() {
                camera.end(victim, watcher);
            }
            victim.set_opaque_data(LAST_POSSESSED, &now.to_be_bytes());
            if let (Some(view), Ok(fx)) = (victim.view(), effects::require()) {
                fx.play_player_sound(victim, view.position, SCARE, SOUND_HOSTILE, 1., 1.);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_only_after_decay_and_real_held_resistance_or_its_release_timeout() {
        let mut held = Resist::default();
        let escaped = (1..=200).find(|_| held.tick(true)).unwrap();
        assert!((65..=80).contains(&escaped));
        let mut idle = Resist::default();
        let elapsed = (1..=200).find(|_| idle.tick(false)).unwrap();
        assert!((150..=166).contains(&elapsed));
        let mut brief = Resist::default();
        assert!((1..=60).all(|tick| !brief.tick((28..35).contains(&tick))));
    }
}
