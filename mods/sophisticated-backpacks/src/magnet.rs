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
            magnet_range: release_settings::MAGNET_UPGRADE.2,
            advanced_magnet_range: release_settings::ADVANCED_MAGNET_UPGRADE.2,
            filter_slots: release_settings::MAGNET_UPGRADE.0,
            advanced_filter_slots: release_settings::ADVANCED_MAGNET_UPGRADE.0,
            slots_in_row: release_settings::MAGNET_UPGRADE.1,
            advanced_slots_in_row: release_settings::ADVANCED_MAGNET_UPGRADE.1,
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
