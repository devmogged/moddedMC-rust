//! Server-side settings from SaintsDragonsConfig, read at server startup.
use std::sync::OnceLock;
use toml::Value;

#[derive(Default)]
struct Settings {
    spawning: Option<Value>,
    server: Option<Value>,
    tools_armor: Option<Value>,
    melee: MeleeMultipliers,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MeleeMultipliers {
    pub worldroot: f64,
    pub blood_tempest: f64,
    pub dragonlord: f64,
}

impl Default for MeleeMultipliers {
    fn default() -> Self {
        Self {
            worldroot: 1.5,
            blood_tempest: 3.0,
            dragonlord: 5.0,
        }
    }
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();

fn read(name: &str) -> Option<Value> {
    let path = moddedmc_api::data_dir().join("server").join(name);
    match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str(&text) {
            Ok(value) => Some(value),
            Err(err) => {
                moddedmc_api::warn(&format!(
                    "Saint's Dragons: invalid {}: {err}",
                    path.display()
                ));
                None
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            moddedmc_api::warn(&format!(
                "Saint's Dragons: cannot read {}: {err}",
                path.display()
            ));
            None
        }
    }
}

pub fn load() {
    SETTINGS.get_or_init(|| {
        let tools_armor = read("tools_armor.toml").or_else(|| read("tools_and_armor.toml"));
        Settings {
            spawning: read("spawning.toml"),
            server: read("servercommon.toml"),
            melee: melee_multipliers_from(tools_armor.as_ref()),
            tools_armor,
        }
    });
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

fn decimal(root: Option<&Value>, key: &str, default: f64, min: f64, max: f64) -> f64 {
    root.and_then(|root| root.get(key))
        .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
        .filter(|v| (min..=max).contains(v))
        .unwrap_or(default)
}

/// Released ToolsArmorConfig direct-hit multipliers, sampled at startup.
pub(crate) fn melee_multipliers() -> MeleeMultipliers {
    SETTINGS.get().map(|s| s.melee).unwrap_or_default()
}

fn melee_multipliers_from(root: Option<&Value>) -> MeleeMultipliers {
    let defaults = MeleeMultipliers::default();
    let read_multiplier = |section: &str, key: &str, default: f64| {
        decimal(root.and_then(|r| r.get(section)), key, default, 0.0, 1000.0)
    };
    MeleeMultipliers {
        worldroot: read_multiplier(
            "worldroot_tools",
            "worldrootDragonDamageMultiplier",
            defaults.worldroot,
        ),
        blood_tempest: read_multiplier(
            "blood_tempest",
            "bloodTempestRaevyxDamageMultiplier",
            defaults.blood_tempest,
        ),
        dragonlord: read_multiplier(
            "dragonlord",
            "dragonlordIgnivorusDamageMultiplier",
            defaults.dragonlord,
        ),
    }
}

fn spawning() -> Option<&'static Value> {
    SETTINGS.get()?.spawning.as_ref()?.get("spawning")
}

pub fn custom_spawning(kind: &str) -> bool {
    let name = kind.strip_prefix("saintsdragons:").unwrap_or(kind);
    boolean(spawning(), &format!("{name}CustomSpawningEnabled"), true)
}

pub fn spawning_enabled(kind: &str) -> bool {
    boolean(spawning(), &format!("{kind}SpawningEnabled"), true)
}

pub fn gameplay(key: &str) -> bool {
    boolean(
        SETTINGS
            .get()
            .and_then(|s| s.server.as_ref()?.get("gameplay")),
        key,
        true,
    )
}

/// Released Dragonlord ground fissure settings, sampled when the actor is created.
pub fn fissure_settings() -> Option<(f32, f64, u32)> {
    fissure_settings_from(
        SETTINGS
            .get()
            .and_then(|s| s.tools_armor.as_ref()?.get("dragonlord")),
    )
}

fn fissure_settings_from(root: Option<&Value>) -> Option<(f32, f64, u32)> {
    if !boolean(root, "dragonlordLavaFissureEnabled", true) {
        return None;
    }
    Some((
        decimal(root, "dragonlordLavaFissureDamage", 10.0, 0.0, 100000.0) as f32,
        decimal(root, "dragonlordLavaFissureRadius", 9.0, 0.5, 100.0),
        number(root, "dragonlordLavaFissureDurationTicks", 140, 1, 72000) as u32,
    ))
}

pub fn restock_interval() -> i64 {
    i64::from(number(
        SETTINGS.get().and_then(|s| s.server.as_ref()?.get("ivy")),
        "ivyRestockInterval",
        24000,
        20,
        72000,
    ))
}

pub fn spawn_settings(kind: &str, weight: i32, min: i32, max: i32) -> Option<(i32, i32, i32)> {
    spawn_settings_from(spawning(), kind, weight, min, max)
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
    let weight = number(root, &format!("{name}SpawnWeight"), weight, 0, 5000);
    let max = number(root, &format!("{name}MaxGroupSize"), max, 1, 10);
    let min = number(root, &format!("{name}MinGroupSize"), min, 1, 10).min(max);
    (weight > 0).then_some((weight, min, max))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn melee_multipliers_accept_release_range_and_default_invalid_values() {
        assert_eq!(melee_multipliers_from(None), MeleeMultipliers::default());
        let root: Value = toml::from_str("[worldroot_tools]\nworldrootDragonDamageMultiplier = 2.25\n[blood_tempest]\nbloodTempestRaevyxDamageMultiplier = 0\n[dragonlord]\ndragonlordIgnivorusDamageMultiplier = 1000").unwrap();
        assert_eq!(
            melee_multipliers_from(Some(&root)),
            MeleeMultipliers {
                worldroot: 2.25,
                blood_tempest: 0.0,
                dragonlord: 1000.0,
            }
        );
        let invalid: Value = toml::from_str("[worldroot_tools]\nworldrootDragonDamageMultiplier = -1\n[blood_tempest]\nbloodTempestRaevyxDamageMultiplier = 1001\n[dragonlord]\ndragonlordIgnivorusDamageMultiplier = 'invalid'").unwrap();
        assert_eq!(
            melee_multipliers_from(Some(&invalid)),
            MeleeMultipliers::default()
        );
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
            Some((6, 1, 1))
        );
    }
}
