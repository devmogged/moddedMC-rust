//! One bounded boot snapshot for the mod's section-specific server settings.
use std::{fs::File, io::Read, sync::LazyLock};

const MAX_BYTES: u64 = 64 * 1024;

pub(crate) fn contraptions() -> Option<&'static toml::Value> {
    static SECTION: LazyLock<Option<toml::Value>> = LazyLock::new(|| {
        let config = toml::from_str::<toml::Value>(source()).ok()?;
        Some(config.get("kinetics")?.get("contraptions")?.clone())
    });
    SECTION.as_ref()
}

/// Original AllContraptionMovementSettings.registerDefaults providers. An
/// unrelated mod's provider is not guessed from a name, material, or tag.
pub(crate) fn movement_setting<'a>(
    block: &str,
    section: Option<&'a toml::Value>,
) -> Option<&'a str> {
    let (key, default) = match block {
        "minecraft:spawner" => ("movableSpawners", "NO_PICKUP"),
        "minecraft:budding_amethyst" => ("amethystMovement", "NO_PICKUP"),
        "minecraft:obsidian" | "minecraft:crying_obsidian" | "minecraft:respawn_anchor" => {
            ("movableObsidian", "UNMOVABLE")
        }
        "minecraft:reinforced_deepslate" => ("movableReinforcedDeepslate", "UNMOVABLE"),
        _ => return None,
    };
    Some(
        section
            .and_then(|s| s.get(key)?.as_str())
            .filter(|v| matches!(*v, "MOVABLE" | "NO_PICKUP" | "UNMOVABLE"))
            .unwrap_or(default),
    )
}

pub(crate) fn source() -> &'static str {
    static SOURCE: LazyLock<String> = LazyLock::new(|| {
        let path = moddedmc_api::data_dir().join("server.toml");
        let read = || -> Result<String, String> {
            let file = match File::open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(String::new());
                }
                Err(error) => return Err(error.to_string()),
            };
            let mut source = String::new();
            file.take(MAX_BYTES + 1)
                .read_to_string(&mut source)
                .map_err(|error| error.to_string())?;
            if source.len() as u64 > MAX_BYTES {
                return Err("server.toml exceeds the configuration size limit".into());
            }
            Ok(source)
        };
        read().unwrap_or_else(|error| {
            moddedmc_api::warn(&format!("Create: cannot read {}: {error}", path.display()));
            String::new()
        })
    });
    &SOURCE
}

/// A release-registered, per-block stress setting. Config is parsed on first use;
/// after that the network tick reads only the cached f32, not TOML or a key lookup.
pub(crate) struct StressValue {
    group: &'static str,
    path: &'static str,
    default: f32,
    cached: std::sync::OnceLock<f32>,
}

fn table() -> &'static toml::Table {
    static CONFIG: LazyLock<toml::Table> = LazyLock::new(|| source().parse().unwrap_or_default());
    &CONFIG
}

fn fluid_config() -> &'static crate::release_settings::StartupSettings {
    use crate::release_settings::StartupSettings;
    static CONFIG: LazyLock<StartupSettings> = LazyLock::new(|| StartupSettings::read(table()));
    &CONFIG
}

pub(crate) fn mechanical_pump_range() -> u32 {
    fluid_config().mechanical_pump_range
}

pub(crate) struct HoseSearch {
    pub(crate) radius_squared: u64,
    pub(crate) diameter: u32,
    pub(crate) bottomless_threshold: Option<usize>,
    pub(crate) validation_ticks: u32,
}

pub(crate) fn hose_search() -> &'static HoseSearch {
    static SETTINGS: LazyLock<HoseSearch> = LazyLock::new(|| hose_limits(fluid_config()));
    &SETTINGS
}

fn hose_limits(config: &crate::release_settings::StartupSettings) -> HoseSearch {
    let radius = config.hose_pulley_range;
    let threshold = config.hose_pulley_block_threshold;
    HoseSearch {
        radius_squared: u64::from(radius).pow(2),
        diameter: 2 * radius,
        bottomless_threshold: usize::try_from(threshold).ok(),
        validation_ticks: 160.max(threshold.max(0) as u32 / 1024 + 1),
    }
}

/// The two exact upstream [fluids] settings. Limit only shapes whose native
/// signed NBT capacity cannot represent the configured Java values.
pub(crate) fn fluid_tank() -> (u32, u16) {
    static SETTINGS: LazyLock<(u32, u16)> = LazyLock::new(|| tank_limits(*fluid_config()));
    *SETTINGS
}

fn tank_limits(settings: crate::release_settings::StartupSettings) -> (u32, u16) {
    use crate::release_settings::StartupSettings;

    let defaults = StartupSettings::DEFAULT;
    let requested_height = u16::try_from(settings.fluid_tank_max_height)
        .unwrap_or(defaults.fluid_tank_max_height as u16);
    let per_block = (settings.fluid_tank_capacity as u32)
        .checked_mul(1_000)
        .filter(|&capacity| capacity <= i32::MAX as u32 / 9)
        .unwrap_or(defaults.fluid_tank_capacity as u32 * 1_000);
    let native_height = u16::try_from(i32::MAX as u32 / (9 * per_block)).unwrap_or(u16::MAX);
    (per_block, requested_height.min(native_height))
}

/// Create's IRotate.StressImpact.isEnabled: the network still computes its
/// real capacity and demand when stress effects are disabled.
pub(crate) fn stress_enabled() -> bool {
    static ENABLED: LazyLock<bool> = LazyLock::new(|| {
        !table()
            .get("kinetics")
            .and_then(|section| section.get("disableStress"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(crate::release_settings::DISABLE_STRESS)
    });
    *ENABLED
}

pub(crate) fn overstressed(capacity: f32, stress: f32) -> bool {
    capacity < stress && stress_enabled()
}

impl StressValue {
    pub(crate) const fn new(group: &'static str, path: &'static str, default: f32) -> Self {
        Self {
            group,
            path,
            default,
            cached: std::sync::OnceLock::new(),
        }
    }

    fn read(&self, table: &toml::Table) -> Option<f32> {
        let value = table
            .get("kinetics")?
            .get("stressValues")?
            .get("v2")?
            .get(self.group)?
            .get(self.path)?;
        let value = value
            .as_float()
            .or_else(|| value.as_integer().map(|n| n as f64))? as f32;
        value.is_finite().then_some(value)
    }

    pub(crate) fn value(&self) -> f32 {
        *self
            .cached
            .get_or_init(|| self.read(table()).unwrap_or(self.default))
    }
}

#[cfg(test)]
mod stress_tests {
    use super::StressValue;
    #[test]
    fn create_overrides_are_per_block_and_per_role() {
        let root = r#"
            [kinetics.stressValues.v2.impact]
            shaft = 7
            mechanical_press = 0.0
            clutch = "4"
            [kinetics.stressValues.v2.capacity]
            creative_motor = 36.5
        "#
        .parse()
        .unwrap();
        let read = |group, key| StressValue::new(group, key, 8.0).read(&root);
        assert_eq!(read("impact", "shaft"), Some(7.0));
        assert_eq!(read("impact", "mechanical_press"), Some(0.0));
        assert_eq!(read("capacity", "creative_motor"), Some(36.5));
        assert_eq!(read("impact", "creative_motor"), None);
        assert_eq!(read("impact", "clutch"), None);
        assert_eq!(read("capacity", "missing"), None);
    }
}

#[cfg(test)]
mod hose_settings_tests {
    use super::hose_limits;
    use crate::release_settings::StartupSettings;

    #[test]
    fn negative_threshold_keeps_hose_search_finite_and_large_range_does_not_wrap() {
        let raw = "[fluids]\nhosePulleyRange = 100000\nhosePulleyBlockThreshold = -1"
            .parse()
            .unwrap();
        let finite = hose_limits(&StartupSettings::read(&raw));
        assert_eq!(finite.bottomless_threshold, None);
        assert_eq!(finite.validation_ticks, 160);
        assert_eq!(finite.radius_squared, 10_000_000_000);
        assert_eq!(finite.diameter, 200_000);

        let raw = "[fluids]\nhosePulleyBlockThreshold = 200000"
            .parse()
            .unwrap();
        let configured = hose_limits(&StartupSettings::read(&raw));
        assert_eq!(configured.bottomless_threshold, Some(200_000));
        assert_eq!(configured.validation_ticks, 196);
    }
}
