//! SophisticatedCore MagnetUpgradeWrapper pickup settings and release ranges.
use super::*;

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

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    magnet_range: u8,
    advanced_magnet_range: u8,
    filter_slots: usize,
    advanced_filter_slots: usize,
    slots_in_row: usize,
    advanced_slots_in_row: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            magnet_range: 3,
            advanced_magnet_range: 5,
            filter_slots: 9,
            advanced_filter_slots: 16,
            slots_in_row: 3,
            advanced_slots_in_row: 4,
        }
    }
}

impl Config {
    fn valid(&self) -> bool {
        (1..=20).contains(&self.magnet_range)
            && (1..=20).contains(&self.advanced_magnet_range)
            && (1..=20).contains(&self.filter_slots)
            && (1..=20).contains(&self.advanced_filter_slots)
            && (1..=6).contains(&self.slots_in_row)
            && (1..=6).contains(&self.advanced_slots_in_row)
    }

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
mod tests {
    use super::*;

    #[test]
    fn placed_cooldown_combines_independent_pickup_paths() {
        assert_eq!(item_cooldown(false, true, false), 40);
        assert_eq!(item_cooldown(true, true, false), 10);
        assert_eq!(item_cooldown(true, false, false), 40);
        assert_eq!(item_cooldown(true, false, true), 10);
        assert_eq!(xp_cooldown(false, false), 40);
        assert_eq!(xp_cooldown(true, true), 40);
        assert_eq!(
            item_cooldown(true, false, false).min(xp_cooldown(true, false)),
            10
        );
    }

    #[test]
    fn release_ranges_and_independent_config() {
        assert_eq!(Config::default().range(false), 3);
        assert_eq!(Config::default().range(true), 5);
        assert_eq!(Config::default().slots(false), 9);
        assert_eq!(Config::default().slots(true), 16);
        let config: Config = serde_json::from_str(
            r#"{"advancedMagnetRange":20,"filterSlots":2,"advancedFilterSlots":20}"#,
        )
        .unwrap();
        assert!(config.valid());
        assert_eq!(config.range(false), 3);
        assert_eq!(config.range(true), 20);
        assert_eq!(config.slots(false), 2);
        assert_eq!(config.slots(true), 20);
        let invalid: Config = serde_json::from_str(r#"{"magnetRange":0}"#).unwrap();
        assert!(!invalid.valid());
        let invalid: Config = serde_json::from_str(r#"{"advancedFilterSlots":21}"#).unwrap();
        assert!(!invalid.valid());
    }
}
