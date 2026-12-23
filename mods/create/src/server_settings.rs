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

/// Reviewed CKinetics values below the constructor's `contraptions` group.
/// Keep the exact nested paths on the shared startup reader: the existing
/// Catnip extraction does not follow its group transitions.
pub(crate) struct ContraptionLimits {
    pub blocks_moved: usize,
    pub chassis_range: i32,
    pub piston_poles: i32,
    pub rope_length: i32,
    pub coupling_length: i32,
    pub move_items_to_storage: bool,
}

pub(crate) fn contraption_limits() -> &'static ContraptionLimits {
    static LIMITS: LazyLock<ContraptionLimits> = LazyLock::new(|| {
        use crate::release_settings::StartupScalar;
        let root = table();
        let setting = |key, default| StartupScalar {
            section: &["kinetics", "contraptions"],
            key,
            default,
            bounds: Some((1, i32::MAX)),
        };
        let coupling = setting("maxCartCouplingLength", 32);
        // Preserve the older port's flat override only when the actual
        // release key is absent. A malformed nested key uses the default.
        let coupling = if coupling
            .table(root)
            .is_ok_and(|group| group.is_none_or(|group| !group.contains_key(coupling.key)))
        {
            StartupScalar {
                section: &["kinetics"],
                ..coupling
            }
        } else {
            coupling
        };
        ContraptionLimits {
            blocks_moved: setting("maxBlocksMoved", 2048).or_default(root) as usize,
            chassis_range: setting("maxChassisRange", 16).or_default(root),
            piston_poles: setting("maxPistonPoles", 64).or_default(root),
            rope_length: setting("maxRopeLength", 384).or_default(root),
            coupling_length: coupling.or_default(root),
            move_items_to_storage: StartupScalar {
                section: &["kinetics", "contraptions"],
                key: "moveItemsToStorage",
                default: crate::release_settings::MOVE_ITEMS_TO_STORAGE,
                bounds: None,
            }
            .or_default(root),
        }
    });
    &LIMITS
}

/// CKinetics.minecartContraptionInContainers: a direct kinetics setting,
/// independent of the nested contraption pickup controls.
pub(crate) fn minecart_contraption_in_containers() -> bool {
    table()
        .get("kinetics")
        .and_then(|kinetics| kinetics.get("minecartContraptionInContainers"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(crate::release_settings::MINECART_CONTRAPTION_IN_CONTAINERS)
}

pub(crate) fn backtank_air() -> i32 {
    startup_config().backtank_air
}

pub(crate) fn enchanted_backtank_capacity() -> i32 {
    startup_config().enchanted_backtank_capacity
}

pub(crate) fn max_extendo_grip_actions() -> i32 {
    startup_config().max_extendo_grip_actions
}

pub(crate) fn max_potato_cannon_shots() -> i32 {
    startup_config().max_potato_cannon_shots
}

fn startup_config() -> &'static crate::release_settings::StartupSettings {
    use crate::release_settings::StartupSettings;
    static CONFIG: LazyLock<StartupSettings> = LazyLock::new(|| StartupSettings::read(table()));
    &CONFIG
}

pub(crate) fn mechanical_pump_range() -> u32 {
    startup_config().mechanical_pump_range
}

pub(crate) fn mechanical_arm_range() -> i32 {
    startup_config().mechanical_arm_range
}

pub(crate) fn symmetry_wand_range() -> u32 {
    startup_config().symmetry_wand_range
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BottomlessMode {
    AllowAll,
    DenyAll,
    #[default]
    AllowByTag,
    DenyByTag,
}

impl BottomlessMode {
    pub(crate) fn permits(self, contains: impl FnOnce(&str) -> bool) -> bool {
        match self {
            Self::AllowAll => true,
            Self::DenyAll => false,
            Self::AllowByTag => contains("create:bottomless/allow"),
            Self::DenyByTag => !contains("create:bottomless/deny"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FluidOutput {
    pub(crate) bottomless_mode: BottomlessMode,
    pub(crate) fill_infinite: bool,
    pub(crate) hose_placement: bool,
    pub(crate) pipe_placement: bool,
}

impl FluidOutput {
    fn read(root: &toml::Table) -> Self {
        let fluids = root.get("fluids");
        let setting = |key| fluids.and_then(|section| section.get(key));
        let flag = |key, default| {
            setting(key)
                .and_then(toml::Value::as_bool)
                .unwrap_or(default)
        };
        let bottomless_mode = match setting("bottomlessFluidMode").and_then(toml::Value::as_str) {
            Some("ALLOW_ALL") => BottomlessMode::AllowAll,
            Some("DENY_ALL") => BottomlessMode::DenyAll,
            Some("DENY_BY_TAG") => BottomlessMode::DenyByTag,
            _ => BottomlessMode::AllowByTag,
        };
        Self {
            bottomless_mode,
            fill_infinite: flag("fillInfinite", crate::release_settings::FILL_INFINITE),
            // These two released Catnip fields are mutable, not literals the
            // current importer can prove. CFluids initializes both to true.
            hose_placement: flag("fluidFillPlaceFluidSourceBlocks", true),
            pipe_placement: flag("pipesPlaceFluidSourceBlocks", true),
        }
    }
}

pub(crate) fn fluid_output() -> &'static FluidOutput {
    static CONFIG: LazyLock<FluidOutput> = LazyLock::new(|| FluidOutput::read(table()));
    &CONFIG
}

pub(crate) struct HoseSearch {
    pub(crate) radius_squared: u64,
    pub(crate) diameter: u32,
    pub(crate) bottomless_threshold: Option<usize>,
    pub(crate) validation_ticks: u32,
}

pub(crate) fn hose_search() -> &'static HoseSearch {
    static SETTINGS: LazyLock<HoseSearch> = LazyLock::new(|| hose_limits(startup_config()));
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
    static SETTINGS: LazyLock<(u32, u16)> = LazyLock::new(|| tank_limits(*startup_config()));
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
    use super::{BottomlessMode, FluidOutput, hose_limits};
    use crate::release_settings::StartupSettings;

    #[test]
    fn fluid_output_settings_use_independent_modes_and_exact_tag_ids() {
        let defaults = FluidOutput::read(&toml::Table::new());
        assert_eq!(defaults.bottomless_mode, BottomlessMode::AllowByTag);
        assert!(!defaults.fill_infinite);
        assert!(defaults.hose_placement && defaults.pipe_placement);

        let config = |mode| {
            FluidOutput::read(
                &format!(
                    r#"[fluids]
bottomlessFluidMode = "{mode}"
fillInfinite = true
fluidFillPlaceFluidSourceBlocks = false
pipesPlaceFluidSourceBlocks = "invalid"
"#
                )
                .parse()
                .unwrap(),
            )
        };
        let eligibility = |mode| {
            let mode = config(mode).bottomless_mode;
            [
                mode.permits(|_| false),
                mode.permits(|tag| tag.ends_with("/allow")),
                mode.permits(|tag| tag.ends_with("/deny")),
            ]
        };
        assert_eq!(eligibility("ALLOW_ALL"), [true; 3]);
        assert_eq!(eligibility("DENY_ALL"), [false; 3]);
        assert_eq!(eligibility("ALLOW_BY_TAG"), [false, true, false]);
        assert_eq!(eligibility("DENY_BY_TAG"), [true, true, false]);
        assert_eq!(eligibility("INVALID"), eligibility("ALLOW_BY_TAG"));
        let configured = config("DENY_BY_TAG");
        assert!(configured.fill_infinite);
        assert!(!configured.hose_placement);
        assert!(configured.pipe_placement);
    }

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
