//! RaevyxSummonStormAbility and RaevyxStormSavedData, 0.9.88.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

static CACHE: Mutex<Option<HashMap<usize, Provenance>>> = Mutex::new(None);
static NO_SUMMONED_STORM_WORLD: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(usize::MAX);

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{WeatherState, World, loaded_worlds},
    lightning::{self, DimensionFlags, Lightning},
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};

static SAVES: OnceLock<SavedData> = OnceLock::new();
static LIGHTNING: OnceLock<Lightning> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Provenance {
    summoned_storm: bool,
    natural_thunder_ticks: i32,
}

impl Provenance {
    fn before_summoning(&mut self, weather: WeatherState) {
        if !self.summoned_storm {
            self.natural_thunder_ticks = if weather.thundering {
                weather.thunder_time.max(0)
            } else {
                0
            };
        }
        self.summoned_storm = true;
    }

    fn tick(&mut self, weather: WeatherState) {
        if !self.summoned_storm {
            return;
        }
        if !weather.thundering {
            *self = Self::default();
        } else if weather.cycle_enabled && self.natural_thunder_ticks > 0 {
            self.natural_thunder_ticks -= 1;
        }
    }

    fn allows(self, weather: WeatherState) -> bool {
        weather.raining
            && weather.thundering
            && (!self.summoned_storm || self.natural_thunder_ticks > 0)
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = SAVES.set(saved_data::require()?);
    let _ = LIGHTNING.set(lightning::require()?);
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let saves = SAVES.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KEY.set(saves.register(reg, "raevyx_storm")?);
    Ok(())
}

fn load(world: World<'_>) -> Provenance {
    let id = world.id();
    if let Some(&cached) = CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|map| map.get(&id))
    {
        return cached;
    }
    let state = SAVES
        .get()
        .zip(KEY.get())
        .and_then(|(saves, key)| saves.read(&world, *key))
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .insert(id, state);
    state
}

fn save(world: World<'_>, state: Provenance) {
    if state.summoned_storm {
        NO_SUMMONED_STORM_WORLD.store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
    } else {
        NO_SUMMONED_STORM_WORLD.store(world.id(), std::sync::atomic::Ordering::Relaxed);
    }
    CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .insert(world.id(), state);
    if let (Some(saves), Some(key), Ok(bytes)) =
        (SAVES.get(), KEY.get(), serde_json::to_vec(&state))
    {
        saves.write(&world, *key, &bytes);
    }
}

fn storm(weather: WeatherState, duration: i32) -> WeatherState {
    WeatherState {
        clear_time: 0,
        rain_time: if weather.raining {
            weather.rain_time.max(duration)
        } else {
            duration
        },
        thunder_time: if weather.thundering {
            weather.thunder_time.max(duration)
        } else {
            duration
        },
        raining: true,
        thundering: true,
        ..weather
    }
}

pub fn summon(world: World<'_>, duration: i32) {
    let Some(weather) = world.weather_state() else {
        return;
    };
    let mut provenance = load(world);
    // The Java saved data is overworld-global. Only the overworld has natural storms.
    if world.dimension_id() == Some("minecraft:overworld") {
        provenance.before_summoning(weather);
    }
    if world.set_weather_state(storm(weather, duration)) == Some(true)
        && world.dimension_id() == Some("minecraft:overworld")
    {
        save(world, provenance);
    }
}

pub fn tick(world: World<'_>) {
    if NO_SUMMONED_STORM_WORLD.load(std::sync::atomic::Ordering::Relaxed) == world.id() {
        return;
    }
    if world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let Some(weather) = world.weather_state() else {
        return;
    };
    let before = load(world);
    if !before.summoned_storm {
        NO_SUMMONED_STORM_WORLD.store(world.id(), std::sync::atomic::Ordering::Relaxed);
        return;
    }
    let mut state = before;
    state.tick(weather);
    if state != before {
        save(world, state);
    }
}

// Java reads the canonical Overworld's storm provenance for every dimension.
// Never trust another dimension's cached copy of that shared record.
fn allows_with_overworld_provenance(
    is_overworld: bool,
    weather: WeatherState,
    local: impl FnOnce() -> Provenance,
    overworld: impl FnOnce() -> Option<Provenance>,
) -> bool {
    let provenance = if is_overworld {
        Some(local())
    } else {
        overworld()
    };
    provenance.is_some_and(|state| state.allows(weather))
}

pub fn allows_wild_spawns(world: World<'_>) -> bool {
    let (Some(lightning), Some(dimension)) = (LIGHTNING.get(), world.dimension_id()) else {
        return false;
    };
    if !supports_weather(dimension, lightning.dimension_flags(world)) {
        return false;
    }
    world.weather_state().is_some_and(|weather| {
        allows_with_overworld_provenance(
            dimension == "minecraft:overworld",
            weather,
            || load(world),
            || {
                loaded_worlds::require()
                    .ok()?
                    .with_world("minecraft:overworld", load)
            },
        )
    })
}

// The raw weather flags alone do not establish a thunderstorm in this dimension.
fn supports_weather(dimension: &str, flags: DimensionFlags) -> bool {
    flags.skylight && !flags.ceiling && dimension != "minecraft:the_end"
}

#[cfg(test)]
mod tests {
    use super::{Provenance, WeatherState, allows_with_overworld_provenance};
    use std::cell::Cell;

    fn thunder() -> WeatherState {
        WeatherState {
            clear_time: 0,
            rain_time: 40,
            thunder_time: 40,
            raining: true,
            thundering: true,
            cycle_enabled: true,
        }
    }

    #[test]
    fn other_dimensions_use_overworld_even_with_stale_local_provenance() {
        let local_checks = Cell::new(0);
        let stale_local = || {
            local_checks.set(local_checks.get() + 1);
            Provenance::default()
        };
        let summoned = Provenance {
            summoned_storm: true,
            natural_thunder_ticks: 0,
        };
        assert!(!allows_with_overworld_provenance(
            false,
            thunder(),
            stale_local,
            || Some(summoned),
        ));
        let natural = Provenance {
            natural_thunder_ticks: 1,
            ..summoned
        };
        assert!(allows_with_overworld_provenance(
            false,
            thunder(),
            stale_local,
            || Some(natural),
        ));
        assert!(!allows_with_overworld_provenance(
            false,
            thunder(),
            stale_local,
            || None,
        ));
        assert_eq!(local_checks.get(), 0);
    }

    #[test]
    fn overworld_uses_its_local_record_and_local_weather_still_applies() {
        let lookups = Cell::new(0);
        let lookup = || {
            lookups.set(lookups.get() + 1);
            Some(Provenance::default())
        };
        let summoned = Provenance {
            summoned_storm: true,
            natural_thunder_ticks: 0,
        };
        assert!(!allows_with_overworld_provenance(
            true,
            thunder(),
            || summoned,
            lookup,
        ));
        assert!(allows_with_overworld_provenance(
            true,
            thunder(),
            Provenance::default,
            lookup,
        ));
        assert_eq!(lookups.get(), 0);
        for weather in [
            WeatherState {
                raining: false,
                ..thunder()
            },
            WeatherState {
                thundering: false,
                ..thunder()
            },
        ] {
            assert!(!allows_with_overworld_provenance(
                false,
                weather,
                Provenance::default,
                || Some(Provenance::default()),
            ));
        }
    }
}
