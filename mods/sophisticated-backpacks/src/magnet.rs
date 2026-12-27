//! SophisticatedCore MagnetUpgradeWrapper pickup settings and release ranges.
use super::*;

use crate::release_settings::JsonMagnetConfig as Config;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub(super) struct Pickup {
    pub items: bool,
    pub xp: bool,
}

impl Default for Pickup {
    fn default() -> Self {
        Self {
            items: true,
            xp: true,
        }
    }
}

impl Pickup {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Core MagnetUpgradeWrapper: empty scans retry in ten ticks; a nonempty
/// item scan that inserts nothing backs off for forty ticks.
pub(super) fn item_cooldown(enabled: bool, empty: bool, collected: bool) -> u64 {
    if enabled && (empty || collected) {
        10
    } else {
        40
    }
}

/// An eligible XP orb that cannot be inserted triggers the full cooldown.
pub(super) fn xp_cooldown(can_fill: bool, blocked: bool) -> u64 {
    if can_fill && !blocked { 10 } else { 40 }
}

impl Config {
    // Core FilteredUpgradeConfigBase.java:11; Backpacks Config.java:173–174.
    fn slots(self, advanced: bool) -> usize {
        if advanced {
            self.advanced_filter_slots
        } else {
            self.filter_slots
        }
    }

    fn range(self, advanced: bool) -> u8 {
        if advanced {
            self.advanced_magnet_range
        } else {
            self.magnet_range
        }
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub(super) fn configure() {
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("magnet.json")) {
            Ok(bytes) => serde_json::from_slice::<Config>(&bytes)
                .ok()
                .filter(Config::valid)
                .unwrap_or_else(|| {
                    moddedmc_api::warn("Backpacks: invalid magnet.json; using release defaults");
                    Config::default()
                }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(_) => {
                moddedmc_api::warn("Backpacks: cannot read magnet.json; using release defaults");
                Config::default()
            }
        },
    );
}

pub(super) fn range(advanced: bool) -> u8 {
    CONFIG.get().copied().unwrap_or_default().range(advanced)
}

pub(super) fn filter_slots(advanced: bool) -> usize {
    CONFIG.get().copied().unwrap_or_default().slots(advanced)
}

pub(super) fn filter_row_width(advanced: bool) -> usize {
    let config = CONFIG.get().copied().unwrap_or_default();
    if advanced {
        config.advanced_slots_in_row
    } else {
        config.slots_in_row
    }
}

#[cfg(test)]
mod generated_magnet_tests {
    use super::*;
    use crate::release_settings as release;

    #[derive(Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    struct PreviousConfig {
        magnet_range: u8,
        advanced_magnet_range: u8,
        filter_slots: usize,
        advanced_filter_slots: usize,
        slots_in_row: usize,
        advanced_slots_in_row: usize,
    }

    impl Default for PreviousConfig {
        fn default() -> Self {
            Self {
                magnet_range: release::MAGNET_UPGRADE.2,
                advanced_magnet_range: release::ADVANCED_MAGNET_UPGRADE.2,
                filter_slots: release::MAGNET_UPGRADE.0,
                advanced_filter_slots: release::ADVANCED_MAGNET_UPGRADE.0,
                slots_in_row: release::MAGNET_UPGRADE.1,
                advanced_slots_in_row: release::ADVANCED_MAGNET_UPGRADE.1,
            }
        }
    }

    impl PreviousConfig {
        fn valid(&self) -> bool {
            (1..=20).contains(&self.magnet_range)
                && (1..=20).contains(&self.advanced_magnet_range)
                && (1..=20).contains(&self.filter_slots)
                && (1..=20).contains(&self.advanced_filter_slots)
                && (1..=6).contains(&self.slots_in_row)
                && (1..=6).contains(&self.advanced_slots_in_row)
        }
    }

    #[test]
    fn generated_magnet_profile_preserves_exact_serde_and_limits() {
        for input in [
            "{}",
            r#"{"magnetRange":20,"advancedMagnetRange":1,"filterSlots":20,"advancedFilterSlots":1,"slotsInRow":6,"advancedSlotsInRow":1}"#,
            r#"{"filterSlots":7,"unrelated":1}"#,
            r#"{"magnetRange":0}"#,
            r#"{"advancedMagnetRange":21}"#,
            r#"{"advancedFilterSlots":0}"#,
            r#"{"slotsInRow":7}"#,
            r#"{"magnetRange":-1}"#,
            r#"{"magnetRange":256}"#,
            r#"{"magnetRange":3.0}"#,
            r#"{"filterSlots":"9"}"#,
            r#"{"filterSlots":null}"#,
            r#"{"filterSlots":9,"filterSlots":10}"#,
            "null",
            "[]",
            "[3,5,9,16,3,4]",
        ] {
            let before = serde_json::from_str::<PreviousConfig>(input)
                .ok()
                .filter(PreviousConfig::valid)
                .map(|s| {
                    (
                        s.magnet_range,
                        s.advanced_magnet_range,
                        s.filter_slots,
                        s.advanced_filter_slots,
                        s.slots_in_row,
                        s.advanced_slots_in_row,
                    )
                });
            let after = serde_json::from_str::<Config>(input)
                .ok()
                .filter(Config::valid)
                .map(|s| {
                    (
                        s.range(false),
                        s.range(true),
                        s.slots(false),
                        s.slots(true),
                        s.slots_in_row,
                        s.advanced_slots_in_row,
                    )
                });
            assert_eq!(after, before, "{input}");
        }
    }
}
