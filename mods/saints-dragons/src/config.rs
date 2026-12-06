//! Server-side settings from SaintsDragonsConfig, read at startup and on operator reload.
use std::sync::{OnceLock, PoisonError, RwLock};
use toml::Value;

use crate::dragon_config::{self, Profiles};

#[derive(Default)]
struct Settings {
    spawning: Option<Value>,
    server: Option<Value>,
    tools_armor: Option<Value>,
}

static SETTINGS: OnceLock<RwLock<Settings>> = OnceLock::new();

fn with_settings<T>(f: impl FnOnce(Option<&Settings>) -> T) -> T {
    match SETTINGS.get() {
        Some(settings) => f(Some(
            &settings.read().unwrap_or_else(PoisonError::into_inner),
        )),
        None => f(None),
    }
}

fn read_checked(name: &str) -> Result<Option<Value>, ()> {
    let path = moddedmc_api::data_dir().join("server").join(name);
    match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str(&text) {
            Ok(value) => Ok(Some(value)),
            Err(err) => {
                moddedmc_api::warn(&format!(
                    "Saint's Dragons: invalid {}: {err}",
                    path.display()
                ));
                Err(())
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => {
            moddedmc_api::warn(&format!(
                "Saint's Dragons: cannot read {}: {err}",
                path.display()
            ));
            Err(())
        }
    }
}

fn read(name: &str) -> Option<Value> {
    read_checked(name).ok().flatten()
}

pub fn load() {
    SETTINGS.get_or_init(|| {
        dragon_config::replace_overrides(
            dragon_config::read_overrides(|species| {
                Ok(dragon_config::read_override(species).ok().flatten())
            })
            .unwrap_or_default(),
        );
        RwLock::new(Settings {
            spawning: read("spawning.toml"),
            server: read("servercommon.toml"),
            tools_armor: read_tools_armor(read),
        })
    });
}

fn candidate(
    mut read: impl FnMut(&str) -> Result<Option<Value>, ()>,
    read_overrides: impl FnOnce() -> Result<Profiles, ()>,
) -> Result<(Settings, Profiles), ()> {
    let spawning = read("spawning.toml")?;
    let server = read("servercommon.toml")?;
    let tools_armor = match read("tools_and_armor.toml")? {
        Some(value) => Some(value),
        None => read("tools_armor.toml")?,
    };
    let overrides = read_overrides()?;
    Ok((
        Settings {
            spawning,
            server,
            tools_armor,
        },
        overrides,
    ))
}

pub fn reload() -> bool {
    let Some(settings) = SETTINGS.get() else {
        return false;
    };
    let Ok((next, overrides)) = candidate(read_checked, || {
        dragon_config::read_overrides(dragon_config::read_override)
    }) else {
        return false;
    };
    // Keep settings readers blocked until the accepted profile overrides are installed.
    let mut settings = settings.write().unwrap_or_else(PoisonError::into_inner);
    *settings = next;
    dragon_config::replace_overrides(overrides);
    true
}

pub(crate) fn with_armor_settings<T>(section: &str, f: impl FnOnce(Option<&Value>) -> T) -> T {
    with_settings(|s| f(s.and_then(|s| s.tools_armor.as_ref()?.get(section))))
}

fn read_tools_armor(mut read: impl FnMut(&str) -> Option<Value>) -> Option<Value> {
    // Upstream ToolsArmorConfig.CONFIG_FILE. Retain the original port's
    // spelling for servers which already use it.
    read("tools_and_armor.toml").or_else(|| read("tools_armor.toml"))
}

fn boolean(root: Option<&Value>, key: &str, default: bool) -> bool {
    root.and_then(|root| root.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(default)
}

fn number(root: Option<&Value>, key: &str, default: i32, min: i32, max: i32) -> i32 {
    root.and_then(|root| root.get(key))
        .and_then(Value::as_integer)
        .and_then(|v| i32::try_from(v).ok())
        .filter(|v| (min..=max).contains(v))
        .unwrap_or(default)
}

fn with_spawning<T>(f: impl FnOnce(Option<&Value>) -> T) -> T {
    with_settings(|s| f(s.and_then(|s| s.spawning.as_ref()?.get("spawning"))))
}

pub fn custom_spawning(kind: &str) -> bool {
    let name = kind.strip_prefix("saintsdragons:").unwrap_or(kind);
    with_spawning(|root| boolean(root, &format!("{name}CustomSpawningEnabled"), true))
}

pub fn spawning_enabled(kind: &str) -> bool {
    with_spawning(|root| boolean(root, &format!("{kind}SpawningEnabled"), true))
}

pub(crate) fn custom_spawner_active(kind: &str) -> bool {
    let name = kind.strip_prefix("saintsdragons:").unwrap_or(kind);
    with_spawning(|root| {
        boolean(root, &format!("{name}SpawningEnabled"), true)
            && boolean(root, &format!("{name}CustomSpawningEnabled"), true)
    })
}

pub fn gameplay(key: &str) -> bool {
    with_gameplay(|root| boolean(root, key, true))
}

fn with_gameplay<T>(f: impl FnOnce(Option<&Value>) -> T) -> T {
    with_settings(|s| f(s.and_then(|s| s.server.as_ref()?.get("gameplay"))))
}

// DragonEntity.java:1242-1260 clears both instantaneous and held shakes
// when the server switch is disabled.
pub(crate) fn screen_shake(
    effects: &moddedmc_api::effects::Effects,
    world: moddedmc_api::content::World<'_>,
    entity: i32,
    radius: f32,
    intensity: f32,
    hold: u32,
    decay: f32,
) {
    let (intensity, hold) = with_gameplay(|root| screen_shake_from(root, intensity, hold));
    effects.screen_shake(world, entity, radius, intensity, hold, decay);
}

fn screen_shake_from(root: Option<&Value>, intensity: f32, hold: u32) -> (f32, u32) {
    if boolean(root, "screenShakeEnabled", true) {
        (intensity, hold)
    } else {
        (0.0, 0)
    }
}

/// Released Dragonlord ground fissure settings, sampled when the actor is created.
pub fn fissure_settings() -> Option<(f32, f64, u32)> {
    with_armor_settings("dragonlord", fissure_settings_from)
}

pub fn dragonlord_flight_enabled() -> bool {
    with_armor_settings("dragonlord", dragonlord_flight_enabled_from)
}

fn dragonlord_flight_enabled_from(root: Option<&Value>) -> bool {
    boolean(root, "dragonlordFlightEnabled", true)
}

pub fn dragonlord_jump_velocity() -> f64 {
    with_armor_settings("dragonlord", dragonlord_jump_velocity_from)
}

fn dragonlord_jump_velocity_from(root: Option<&Value>) -> f64 {
    root.and_then(|root| root.get("dragonlordDoubleJumpVerticalVelocity"))
        .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
        .filter(|v| (0.0..=10.0).contains(v))
        .unwrap_or(0.85)
}

#[derive(Debug, PartialEq)]
pub struct DragonlordLanding {
    pub minimum_drop: f64,
    pub radius: f64,
    pub knock_up: f64,
    pub damage: f32,
}

pub fn dragonlord_landing() -> DragonlordLanding {
    with_armor_settings("dragonlord", dragonlord_landing_from)
}

fn dragonlord_landing_from(root: Option<&Value>) -> DragonlordLanding {
    let decimal = |key: &str, default: f64, max: f64| {
        root.and_then(|root| root.get(key))
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
            .filter(|v| (0.0..=max).contains(v))
            .unwrap_or(default)
    };
    DragonlordLanding {
        minimum_drop: decimal("dragonlordLandingMinimumDrop", 4.0, 1000.0),
        radius: decimal("dragonlordLandingShockwaveRadius", 7.5, 100.0),
        knock_up: decimal("dragonlordLandingKnockUpStrength", 0.75, 100.0),
        damage: decimal("dragonlordLandingImpactDamage", 20.0, 100000.0) as f32,
    }
}

#[derive(Debug, PartialEq)]
pub struct DragonlordSword {
    pub cooldown: u32,
    base_damage: f64,
    damage_per_pillar: f64,
    base_knockback: f64,
    knockback_per_pillar: f64,
}

impl DragonlordSword {
    pub fn pillar(&self, stage: usize) -> (f32, f64) {
        let stage = stage as f64;
        (
            (self.base_damage + stage * self.damage_per_pillar) as f32,
            self.base_knockback + stage * self.knockback_per_pillar,
        )
    }
}

pub fn dragonlord_sword() -> Option<DragonlordSword> {
    with_armor_settings("dragonlord", dragonlord_sword_from)
}

fn dragonlord_sword_from(root: Option<&Value>) -> Option<DragonlordSword> {
    if !boolean(root, "dragonlordSwordAbilityEnabled", true) {
        return None;
    }
    let decimal = |key: &str, default: f64, max: f64| {
        root.and_then(|root| root.get(key))
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
            .filter(|v| (0.0..=max).contains(v))
            .unwrap_or(default)
    };
    Some(DragonlordSword {
        cooldown: number(root, "dragonlordSwordAbilityCooldownTicks", 50, 0, 72000) as u32,
        base_damage: decimal("dragonlordSwordAbilityBaseDamage", 18.0, 100000.0),
        damage_per_pillar: decimal("dragonlordSwordAbilityDamagePerPillar", 4.0, 100000.0),
        base_knockback: decimal("dragonlordSwordAbilityBaseKnockback", 0.9, 100.0),
        knockback_per_pillar: decimal("dragonlordSwordAbilityKnockbackPerPillar", 0.2, 100.0),
    })
}

fn fissure_settings_from(root: Option<&Value>) -> Option<(f32, f64, u32)> {
    if !boolean(root, "dragonlordLavaFissureEnabled", true) {
        return None;
    }
    let decimal = |key: &str, default: f64, min: f64, max: f64| {
        root.and_then(|root| root.get(key))
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
            .filter(|v| (min..=max).contains(v))
            .unwrap_or(default)
    };
    Some((
        decimal("dragonlordLavaFissureDamage", 10.0, 0.0, 100000.0) as f32,
        decimal("dragonlordLavaFissureRadius", 9.0, 0.5, 100.0),
        number(root, "dragonlordLavaFissureDurationTicks", 140, 1, 72000) as u32,
    ))
}

pub fn restock_interval() -> i64 {
    with_settings(|s| {
        i64::from(number(
            s.and_then(|s| s.server.as_ref()?.get("ivy")),
            "ivyRestockInterval",
            24000,
            20,
            72000,
        ))
    })
}

pub fn spawn_settings(kind: &str, weight: i32, min: i32, max: i32) -> Option<(i32, i32, i32)> {
    with_spawning(|root| spawn_settings_from(root, kind, weight, min, max))
}

fn spawn_settings_from(
    root: Option<&Value>,
    kind: &str,
    weight: i32,
    min: i32,
    max: i32,
) -> Option<(i32, i32, i32)> {
    let name = kind.strip_prefix("saintsdragons:").unwrap_or(kind);
    if !boolean(root, &format!("{name}SpawningEnabled"), true) {
        return None;
    }
    // FabricClothConfigHelper.java:392-400 clamps the configured integer to
    // its declared bounds before the spawn registry or custom spawner uses it.
    let bounded = |key: &str, default: i32, min: i32, max: i32| {
        root.and_then(|root| root.get(key))
            .and_then(Value::as_integer)
            .map(|v| v.clamp(i64::from(min), i64::from(max)) as i32)
            .unwrap_or(default)
    };
    let weight = bounded(&format!("{name}SpawnWeight"), weight, 0, 5000);
    let max = bounded(&format!("{name}MaxGroupSize"), max, 1, 10);
    let min = bounded(&format!("{name}MinGroupSize"), min, 1, 10).min(max);
    (weight > 0).then_some((weight, min, max))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reload_candidate_rejects_invalid_toml_or_dragon_profiles() {
        let valid: Value = toml::from_str("[gameplay]\nwikiReminderEnabled = false").unwrap();
        let read_toml = |name: &str| Ok((name == "servercommon.toml").then(|| valid.clone()));
        assert!(
            candidate(
                |name| match name {
                    "tools_and_armor.toml" => Err(()),
                    _ => read_toml(name),
                },
                || Ok(Profiles::new()),
            )
            .is_err()
        );

        let profile = serde_json::json!({"max_health": 321});
        let read_profiles = |invalid: bool| {
            dragon_config::read_overrides(|species| match species {
                "ignivorus" => Ok(Some(profile.clone())),
                "volitans" if invalid => Err(()),
                _ => Ok(None),
            })
        };
        assert!(candidate(read_toml, || read_profiles(true)).is_err());

        let (next, overrides) = candidate(read_toml, || read_profiles(false)).unwrap();
        assert_eq!(overrides.get("ignivorus"), Some(&profile));
        assert!(!boolean(
            next.server.as_ref().and_then(|v| v.get("gameplay")),
            "wikiReminderEnabled",
            true
        ));
    }

    #[test]
    fn server_screen_shake_switch_clears_instant_and_held_shakes() {
        // SaintsDragonsConfig.java:65,231; DragonEntity.java:1242-1260.
        let disabled: Value = toml::from_str("screenShakeEnabled = false").unwrap();
        let enabled: Value = toml::from_str("screenShakeEnabled = true").unwrap();
        for hold in [0, 40] {
            assert_eq!(screen_shake_from(None, 1.5, hold), (1.5, hold));
            assert_eq!(screen_shake_from(Some(&enabled), 1.5, hold), (1.5, hold));
            assert_eq!(screen_shake_from(Some(&disabled), 1.5, hold), (0.0, 0));
        }
        assert_eq!(screen_shake_from(Some(&enabled), 0.0, 0), (0.0, 0));
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn tools_armor_reads_released_filename_before_legacy_alias() {
        let canonical: Value =
            toml::from_str("[dragonlord]\ndragonlordFlightEnabled = false").unwrap();
        let legacy: Value = toml::from_str("[dragonlord]\ndragonlordFlightEnabled = true").unwrap();
        let both = read_tools_armor(|name| match name {
            "tools_and_armor.toml" => Some(canonical.clone()),
            "tools_armor.toml" => Some(legacy.clone()),
            _ => None,
        })
        .unwrap();
        assert!(!dragonlord_flight_enabled_from(both.get("dragonlord")));
        let fallback =
            read_tools_armor(|name| (name == "tools_armor.toml").then(|| legacy.clone())).unwrap();
        assert!(dragonlord_flight_enabled_from(fallback.get("dragonlord")));
        assert!(read_tools_armor(|_| None).is_none());
    }

    #[test]
    fn dragonlord_sword_has_independent_pillar_damage_and_cooldown() {
        let defaults = dragonlord_sword_from(None).unwrap();
        assert_eq!(defaults.cooldown, 50);
        assert_eq!(defaults.pillar(0), (18.0, 0.9));
        assert_eq!(defaults.pillar(2), (26.0, 1.3));
        let root: Value = toml::from_str(
            "dragonlordSwordAbilityCooldownTicks = 0\ndragonlordSwordAbilityBaseDamage = 7.5\ndragonlordSwordAbilityDamagePerPillar = 2\ndragonlordSwordAbilityBaseKnockback = 1\ndragonlordSwordAbilityKnockbackPerPillar = 0.5",
        ).unwrap();
        let custom = dragonlord_sword_from(Some(&root)).unwrap();
        assert_eq!(custom.cooldown, 0);
        assert_eq!(custom.pillar(2), (11.5, 2.0));
        let disabled: Value = toml::from_str("dragonlordSwordAbilityEnabled = false").unwrap();
        assert!(dragonlord_sword_from(Some(&disabled)).is_none());
    }

    #[test]
    fn dragonlord_landing_uses_released_configuration() {
        assert_eq!(
            dragonlord_landing_from(None),
            DragonlordLanding {
                minimum_drop: 4.0,
                radius: 7.5,
                knock_up: 0.75,
                damage: 20.0
            }
        );
        let root: Value = toml::from_str("dragonlordLandingMinimumDrop = 0\ndragonlordLandingShockwaveRadius = 12.5\ndragonlordLandingKnockUpStrength = 2\ndragonlordLandingImpactDamage = 100001").unwrap();
        assert_eq!(
            dragonlord_landing_from(Some(&root)),
            DragonlordLanding {
                minimum_drop: 0.0,
                radius: 12.5,
                knock_up: 2.0,
                damage: 20.0
            }
        );
    }

    #[test]
    fn dragonlord_flight_enabled_by_default_and_can_be_disabled() {
        assert!(dragonlord_flight_enabled_from(None));
        let disabled: Value = toml::from_str("dragonlordFlightEnabled = false").unwrap();
        assert!(!dragonlord_flight_enabled_from(Some(&disabled)));
    }

    #[test]
    fn dragonlord_jump_velocity_uses_released_range() {
        assert_eq!(dragonlord_jump_velocity_from(None), 0.85);
        for (input, expected) in [
            ("0", 0.0),
            ("2.5", 2.5),
            ("10", 10.0),
            ("-1", 0.85),
            ("11", 0.85),
        ] {
            let root: Value =
                toml::from_str(&format!("dragonlordDoubleJumpVerticalVelocity = {input}")).unwrap();
            assert_eq!(dragonlord_jump_velocity_from(Some(&root)), expected);
        }
    }

    #[test]
    fn fissure_settings_validate_and_disable() {
        assert_eq!(fissure_settings_from(None), Some((10.0, 9.0, 140)));
        let root: Value = toml::from_str("dragonlordLavaFissureDamage = 12\ndragonlordLavaFissureRadius = 4.5\ndragonlordLavaFissureDurationTicks = 0").unwrap();
        assert_eq!(fissure_settings_from(Some(&root)), Some((12.0, 4.5, 140)));
        let disabled: Value = toml::from_str("dragonlordLavaFissureEnabled = false").unwrap();
        assert_eq!(fissure_settings_from(Some(&disabled)), None);
    }

    #[test]
    fn spawning_settings_validate_and_disable() {
        let root: Value = toml::from_str("[spawning]\ncindervaneSpawnWeight = 50\ncindervaneMinGroupSize = 6\ncindervaneMaxGroupSize = 2\nmoopSpawningEnabled = false\natroxiiaSpawnWeight = 5001").unwrap();
        let root = root.get("spawning").unwrap();
        assert_eq!(
            spawn_settings_from(Some(root), "saintsdragons:cindervane", 8, 1, 2),
            Some((50, 2, 2))
        );
        assert_eq!(
            spawn_settings_from(Some(root), "saintsdragons:moop", 4, 1, 1),
            None
        );
        assert_eq!(
            spawn_settings_from(Some(root), "saintsdragons:atroxiia", 6, 1, 1),
            Some((5000, 1, 1))
        );
    }

    #[test]
    fn spawn_config_clamps_bounds_before_normalizing_groups() {
        // SaintsDragonsConfig.java:159-213; FabricClothConfigHelper.java:392-400;
        // RaevyxStormSpawner.java:133-142.
        let root: Value = toml::from_str(
            "raevyxSpawnWeight = -1\nstegonautMinGroupSize = 0\nstegonautMaxGroupSize = 11\nvolitansMinGroupSize = 20\nvolitansMaxGroupSize = 0\nmoopSpawnWeight = 0",
        )
        .unwrap();
        assert_eq!(spawn_settings_from(Some(&root), "raevyx", 6, 1, 2), None);
        assert_eq!(
            spawn_settings_from(Some(&root), "stegonaut", 7, 1, 4),
            Some((7, 1, 10))
        );
        assert_eq!(
            spawn_settings_from(Some(&root), "volitans", 6, 1, 1),
            Some((6, 1, 1))
        );
        assert_eq!(spawn_settings_from(Some(&root), "moop", 4, 1, 1), None);
        assert_eq!(
            spawn_settings_from(None, "raevyx", 6, 1, 2),
            Some((6, 1, 2))
        );
    }
}
