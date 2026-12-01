//! Reloadable mod settings. Spawn pool weights and biome rules are owned by the host.
use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Settings {
    super_secret_settings: bool,
    spawn_rolls: BTreeMap<String, u32>,
}

static SETTINGS: Mutex<Option<(u64, Settings)>> = Mutex::new(None);

fn with_settings<T>(f: impl FnOnce(&Settings) -> T) -> T {
    let generation = moddedmc_api::resources::require().map_or(0, |r| r.generation());
    let mut cached = SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
    if cached.as_ref().is_none_or(|(g, _)| *g != generation) {
        let path = moddedmc_api::data_dir().join("settings.json");
        let settings = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                moddedmc_api::warn(&format!("Invalid {}: {error}", path.display()));
                Settings::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(error) => {
                moddedmc_api::warn(&format!("Cannot read {}: {error}", path.display()));
                Settings::default()
            }
        };
        *cached = Some((generation, settings));
    }
    cached
        .as_ref()
        .map_or_else(|| unreachable!(), |(_, settings)| f(settings))
}

pub fn spawn_allowed(kind: &str) -> bool {
    let rolls = with_settings(|s| {
        s.spawn_rolls.get(kind).copied().unwrap_or(match kind {
            // Released AMConfig defaults; the other species in this slice use zero.
            "alexsmobs:roadrunner" => 1,
            _ => 0,
        })
    });
    rolls <= 1 || super::random(u64::from(rolls)) == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seasons {
    pub april_fools: bool,
    pub halloween: bool,
}

fn flags(month: u32, day: u32, force: bool) -> Seasons {
    Seasons {
        april_fools: force || (month == 4 && day == 1),
        halloween: force || (month == 10 && (29..=31).contains(&day)),
    }
}

fn month_day(mut days: u64) -> (u32, u32) {
    // The Gregorian calendar repeats every 400 years (146097 days).
    days %= 146097;
    let leap = |year: u32| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let mut year = 1970u32;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    for (month, length) in [
        31,
        28 + u64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ]
    .into_iter()
    .enumerate()
    {
        if days < length {
            return (month as u32 + 1, days as u32 + 1);
        }
        days -= length;
    }
    unreachable!("valid Gregorian day")
}

/// Source seasonal ranges, evaluated in UTC rather than the server's local time zone.
pub fn seasons() -> Seasons {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86400);
    let (month, day) = month_day(days);
    flags(month, day, with_settings(|s| s.super_secret_settings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_seasons_and_force_flag() {
        assert_eq!(month_day(0), (1, 1));
        assert_eq!(month_day(90), (4, 1));
        assert_eq!(month_day(146097 + 90), (4, 1));
        assert!(flags(4, 1, false).april_fools);
        assert!(!flags(4, 2, false).april_fools);
        assert!(!flags(10, 28, false).halloween);
        assert!(flags(10, 29, false).halloween);
        assert!(flags(10, 31, false).halloween);
        assert!(!flags(11, 1, false).halloween);
        assert_eq!(
            flags(1, 1, true),
            Seasons {
                april_fools: true,
                halloween: true
            }
        );
    }

    #[test]
    fn settings_accept_source_flag_and_per_species_rolls() {
        let settings: Settings = serde_json::from_str(
            r#"{"superSecretSettings":true,"spawnRolls":{"alexsmobs:roadrunner":6}}"#,
        )
        .unwrap();
        assert!(settings.super_secret_settings);
        assert_eq!(settings.spawn_rolls["alexsmobs:roadrunner"], 6);
        assert!(
            serde_json::from_str::<Settings>(r#"{"spawnRolls":{"alexsmobs:roadrunner":-1}}"#)
                .is_err()
        );
    }
}
