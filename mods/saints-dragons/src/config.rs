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
        .filter(|v| v.is_finite())
        // ClothDoubleValue.get uses Math.max(0.0, Math.min(10.0, value)),
        // including positive zero for a configured negative zero.
        .map(|v| if v <= 0.0 { 0.0 } else { v.min(10.0) })
        .unwrap_or(0.85)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BloodTempestDodge {
    pub cooldown: u64,
    pub forward_speed: f64,
    pub side_back_speed: f64,
}

pub(crate) fn blood_tempest_dodge() -> Option<BloodTempestDodge> {
    with_armor_settings("blood_tempest", blood_tempest_dodge_from)
}

fn blood_tempest_dodge_from(root: Option<&Value>) -> Option<BloodTempestDodge> {
    if !boolean(root, "bloodTempestDodgeEnabled", true) {
        return None;
    }
    // The released Cloth values clamp configured numbers to their declared bounds.
    let speed = |key: &str| {
        root.and_then(|root| root.get(key))
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 100.0))
            .unwrap_or(4.0)
    };
    Some(BloodTempestDodge {
        cooldown: root
            .and_then(|root| root.get("bloodTempestDodgeCooldownTicks"))
            .and_then(Value::as_integer)
            .map(|v| v.clamp(0, 72000) as u64)
            .unwrap_or(30),
        forward_speed: speed("bloodTempestForwardDodgeSpeed"),
        side_back_speed: speed("bloodTempestSideBackDodgeSpeed"),
    })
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
mod dragonlord_jump_settings_tests {
    use super::*;

    #[test]
    fn finite_jump_velocity_clamps_to_released_bounds_and_positive_zero() {
        for (raw, expected) in [
            ("-1", 0.0_f64),
            ("-0.0", 0.0),
            ("0", 0.0),
            ("0.85", 0.85),
            ("3.25", 3.25),
            ("10", 10.0),
            ("11.0", 10.0),
            ("1e300", 10.0),
        ] {
            let input = format!("dragonlordDoubleJumpVerticalVelocity = {raw}");
            let data = toml::from_str::<Value>(&input).unwrap();
            assert_eq!(
                dragonlord_jump_velocity_from(Some(&data)).to_bits(),
                expected.to_bits()
            );
        }
    }

    #[test]
    fn unavailable_or_nonfinite_jump_velocity_keeps_existing_default() {
        assert_eq!(dragonlord_jump_velocity_from(None), 0.85);
        for raw in [
            "",
            "other = 2",
            "dragonlordDoubleJumpVerticalVelocity = true",
            "dragonlordDoubleJumpVerticalVelocity = '9'",
            "dragonlordDoubleJumpVerticalVelocity = nan",
            "dragonlordDoubleJumpVerticalVelocity = inf",
            "dragonlordDoubleJumpVerticalVelocity = -inf",
        ] {
            let data = toml::from_str::<Value>(raw).unwrap();
            assert_eq!(dragonlord_jump_velocity_from(Some(&data)), 0.85);
        }
    }
}

#[cfg(test)]
mod dodge_settings_tests {
    use super::*;

    #[test]
    fn released_defaults_disabled_and_bounded_values() {
        assert_eq!(
            blood_tempest_dodge_from(None),
            Some(BloodTempestDodge {
                cooldown: 30,
                forward_speed: 4.0,
                side_back_speed: 4.0
            })
        );
        let disabled = toml::from_str::<Value>("bloodTempestDodgeEnabled = false").ok();
        assert_eq!(blood_tempest_dodge_from(disabled.as_ref()), None);
        let configured = toml::from_str::<Value>(
            "bloodTempestDodgeCooldownTicks = 6\nbloodTempestForwardDodgeSpeed = 1.25\nbloodTempestSideBackDodgeSpeed = 2"
        ).ok();
        assert_eq!(
            blood_tempest_dodge_from(configured.as_ref()),
            Some(BloodTempestDodge {
                cooldown: 6,
                forward_speed: 1.25,
                side_back_speed: 2.0
            })
        );
        let bounded = toml::from_str::<Value>(
            "bloodTempestDodgeCooldownTicks = 80000\nbloodTempestForwardDodgeSpeed = -2\nbloodTempestSideBackDodgeSpeed = 200.0"
        ).ok();
        assert_eq!(
            blood_tempest_dodge_from(bounded.as_ref()),
            Some(BloodTempestDodge {
                cooldown: 72000,
                forward_speed: 0.0,
                side_back_speed: 100.0
            })
        );
        let malformed = toml::from_str::<Value>(
            "bloodTempestDodgeCooldownTicks = -4\nbloodTempestForwardDodgeSpeed = nan\nbloodTempestSideBackDodgeSpeed = 'not a number'"
        ).ok();
        assert_eq!(
            blood_tempest_dodge_from(malformed.as_ref()),
            Some(BloodTempestDodge {
                cooldown: 0,
                forward_speed: 4.0,
                side_back_speed: 4.0
            })
        );
    }
}
