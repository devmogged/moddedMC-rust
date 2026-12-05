//! Fabric 2.5.4 global Blaze processing configuration. Active operations
//! retain the price and result calculated when they were admitted.
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Settings {
    normal_level: i32,
    super_level: i32,
    pub curse_chance: f64,
    pub curse_count: i32,
    pub curse_max: i32,
    enchanter_extension: i32,
    forger_extension: i32,
    pub ignore_compatibility: bool,
    pub extract_extension: bool,
    enchanter_heat: [f32; 2],
    enchanter_mode: [f32; 2],
    forger_heat: [f32; 2],
    forger_mode: [f32; 3],
    pub conflict_cost: i32,
    pub repair_cost: i32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            normal_level: 30,
            super_level: 60,
            curse_chance: 0.5,
            curse_count: 1,
            curse_max: 1,
            enchanter_extension: 1,
            forger_extension: 1,
            ignore_compatibility: true,
            extract_extension: false,
            enchanter_heat: [1.; 2],
            enchanter_mode: [1.; 2],
            forger_heat: [1.; 2],
            forger_mode: [1.; 3],
            conflict_cost: 1,
            repair_cost: 2,
        }
    }
}

impl Settings {
    fn parse(enchantments: &Value, processing: &Value) -> Self {
        let integer = |value: &Value, key: &str, min: i32, max: i32, default: i32| {
            value[key]
                .as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .filter(|n| (min..=max).contains(n))
                .unwrap_or(default)
        };
        let enchant_int = |key, min, max, default| integer(enchantments, key, min, max, default);
        let process_int = |key, default| integer(processing, key, 0, i32::MAX, default);
        let multiplier = |key: &str| {
            processing[key]
                .as_f64()
                .filter(|n| (0.0..=f64::from(f32::MAX)).contains(n))
                .map_or(1., |n| n as f32)
        };
        Self {
            normal_level: enchant_int("blazeEnchanterMaxEnchantLevel", 0, 255, 30),
            super_level: enchant_int("blazeEnchanterMaxSuperEnchantLevel", 0, 255, 60),
            curse_chance: enchantments["blazeEnchanterBlockedLightningCurseChance"]
                .as_f64()
                .filter(|n| (0.0..=1.0).contains(n))
                .unwrap_or(0.5),
            curse_count: enchant_int("blazeEnchanterBlockedLightningCurseCount", 0, 16, 1),
            curse_max: enchant_int("blazeEnchanterBlockedLightningCurseMaxLevel", 1, 255, 1),
            enchanter_extension: enchant_int("blazeEnchanterMaxLevelExtension", 0, 255, 1),
            forger_extension: enchant_int("blazeForgerMaxLevelExtension", 0, 255, 1),
            ignore_compatibility: enchantments["ignoreEnchantmentCompatibility"]
                .as_bool()
                .unwrap_or(true),
            extract_extension: enchantments["extractEnchantmentRespectLevelExtension"]
                .as_bool()
                .unwrap_or(false),
            enchanter_heat: [
                multiplier("blazeEnchanterNormalEnchantingCostMultiplier"),
                multiplier("blazeEnchanterSuperEnchantingCostMultiplier"),
            ],
            enchanter_mode: [
                multiplier("blazeEnchanterDirectEnchantingCostMultiplier"),
                multiplier("blazeEnchanterTemplateEnchantingCostMultiplier"),
            ],
            forger_heat: [
                multiplier("blazeForgerNormalForgingCostMultiplier"),
                multiplier("blazeForgerSuperForgingCostMultiplier"),
            ],
            forger_mode: [
                multiplier("blazeForgerMergeCostMultiplier"),
                multiplier("blazeForgerApplyCostMultiplier"),
                multiplier("blazeForgerExtractCostMultiplier"),
            ],
            conflict_cost: process_int("blazeForgerConflictExtraLevelCost", 1),
            repair_cost: process_int("blazeForgerDurabilityRepairLevelCost", 2),
        }
    }

    pub fn max_level(self, special: bool) -> i32 {
        if special {
            self.normal_level.max(self.super_level)
        } else {
            self.normal_level.min(self.super_level)
        }
    }

    pub fn default_extension(self, forger: bool) -> i32 {
        if forger {
            self.forger_extension
        } else {
            self.enchanter_extension
        }
    }

    #[cfg(test)]
    pub fn extension(self, id: &str, forger: bool) -> i32 {
        crate::data_maps::processing_rules().unwrap().extension(
            id,
            forger,
            self.default_extension(forger),
        )
    }

    pub fn enchanter_multiplier(self, special: bool, template: bool) -> f32 {
        self.enchanter_heat[usize::from(special)] * self.enchanter_mode[usize::from(template)]
    }

    pub fn forger_multiplier(self, special: bool, mode: crate::blaze_forger::Mode) -> f32 {
        use crate::blaze_forger::Mode;
        self.forger_heat[usize::from(special)]
            * self.forger_mode[match mode {
                Mode::Merge => 0,
                Mode::Apply => 1,
                Mode::Extract => 2,
            }]
    }
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();

pub(crate) fn load() {
    let read = |name: &str| match std::fs::read(moddedmc_api::data_dir().join(name)) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => {
                moddedmc_api::warn(&format!("Invalid CEI {name}: {error}"));
                Value::Null
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Value::Null,
        Err(error) => {
            moddedmc_api::warn(&format!("Cannot read CEI {name}: {error}"));
            Value::Null
        }
    };
    let enchantments = read("enchantments.json");
    let processing = read("processing.json");
    let _ = SETTINGS.set(Settings::parse(&enchantments, &processing));
}

pub(crate) fn settings() -> Settings {
    SETTINGS.get().copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blaze_forger::Mode;

    #[test]
    fn release_defaults_and_independent_config_multipliers() {
        let defaults = Settings::parse(&Value::Null, &Value::Null);
        assert_eq!(defaults.max_level(false), 30);
        assert_eq!(defaults.max_level(true), 60);
        let configured = Settings::parse(
            &serde_json::json!({
                "blazeEnchanterMaxEnchantLevel": 37,
                "blazeEnchanterMaxSuperEnchantLevel": 24,
                "blazeEnchanterMaxLevelExtension": 3,
                "blazeForgerMaxLevelExtension": 2,
                "ignoreEnchantmentCompatibility": false,
                "extractEnchantmentRespectLevelExtension": true,
                "blazeEnchanterBlockedLightningCurseCount": 0
            }),
            &serde_json::json!({
                "blazeEnchanterSuperEnchantingCostMultiplier": 2.0,
                "blazeEnchanterTemplateEnchantingCostMultiplier": 1.5,
                "blazeForgerNormalForgingCostMultiplier": 2.0,
                "blazeForgerApplyCostMultiplier": 3.0,
                "blazeForgerConflictExtraLevelCost": 5,
                "blazeForgerDurabilityRepairLevelCost": 0
            }),
        );
        assert_eq!(configured.max_level(false), 24);
        assert_eq!(configured.max_level(true), 37);
        assert_eq!(configured.extension("minecraft:efficiency", false), 3);
        assert_eq!(configured.extension("minecraft:efficiency", true), 2);
        assert_eq!(configured.extension("minecraft:mending", true), 0);
        assert_eq!(configured.enchanter_multiplier(true, true), 3.0);
        assert_eq!(configured.enchanter_multiplier(false, false), 1.0);
        assert_eq!(configured.forger_multiplier(false, Mode::Apply), 6.0);
        assert_eq!(configured.forger_multiplier(false, Mode::Extract), 2.0);
        assert_eq!(configured.conflict_cost, 5);
        assert_eq!(configured.repair_cost, 0);
        assert_eq!(configured.curse_count, 0);
        assert!(configured.extract_extension);
        assert!(!configured.ignore_compatibility);
    }
}
