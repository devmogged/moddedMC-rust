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

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    magnet_range: u8,
    advanced_magnet_range: u8,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            magnet_range: 3,
            advanced_magnet_range: 5,
        }
    }
}

impl Config {
    fn valid(&self) -> bool {
        (1..=20).contains(&self.magnet_range) && (1..=20).contains(&self.advanced_magnet_range)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_ranges_and_independent_config() {
        assert_eq!(Config::default().range(false), 3);
        assert_eq!(Config::default().range(true), 5);
        let config: Config = serde_json::from_str(r#"{"advancedMagnetRange":20}"#).unwrap();
        assert!(config.valid());
        assert_eq!(config.range(false), 3);
        assert_eq!(config.range(true), 20);
        let invalid: Config = serde_json::from_str(r#"{"magnetRange":0}"#).unwrap();
        assert!(!invalid.valid());
    }
}
