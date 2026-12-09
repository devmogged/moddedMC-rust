//! Server settings shared by the controller, limited barrels and packing.
use std::sync::OnceLock;

#[derive(Clone, Copy)]
pub(crate) struct GeneralConfig {
    pub(crate) controller_range: u32,
    pub(crate) count_dyeing: bool,
    pub(crate) too_many_item_entity_drops: u64,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            controller_range: 15,
            count_dyeing: true,
            too_many_item_entity_drops: 200,
        }
    }
}

impl GeneralConfig {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let object = json.as_object()?;
        let defaults = Self::default();
        let controller_range = match object.get("controllerRange") {
            None => defaults.controller_range,
            Some(value) => u32::try_from(value.as_u64()?).ok()?,
        };
        if !(4..=64).contains(&controller_range) {
            return None;
        }
        let count_dyeing = match object.get("limitedBarrelCountDyeingEnabled") {
            None => defaults.count_dyeing,
            Some(value) => value.as_bool()?,
        };
        let too_many_item_entity_drops = match object.get("tooManyItemEntityDrops") {
            None => defaults.too_many_item_entity_drops,
            Some(value) => value.as_u64()?,
        };
        if too_many_item_entity_drops > 1000 {
            return None;
        }
        Some(Self {
            controller_range,
            count_dyeing,
            too_many_item_entity_drops,
        })
    }
}

static CONFIG: OnceLock<GeneralConfig> = OnceLock::new();
static DROP_PACKED: OnceLock<bool> = OnceLock::new();

fn parse_drop_packed(bytes: &[u8]) -> Option<bool> {
    let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    match json.as_object()?.get("dropPacked") {
        None => Some(false),
        Some(value) => value.as_bool(),
    }
}

pub(crate) fn drop_packed() -> bool {
    DROP_PACKED.get().copied().unwrap_or(false)
}

pub(crate) fn configure() {
    DROP_PACKED.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("common.json")) {
            Ok(bytes) => parse_drop_packed(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid common.json; using release defaults");
                false
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => {
                moddedmc_api::warn("Storage: cannot read common.json; using release defaults");
                false
            }
        },
    );
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("general.json")) {
            Ok(bytes) => GeneralConfig::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid general.json; using release defaults");
                GeneralConfig::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => GeneralConfig::default(),
            Err(_) => {
                moddedmc_api::warn("Storage: cannot read general.json; using release defaults");
                GeneralConfig::default()
            }
        },
    );
}

pub(crate) fn get() -> GeneralConfig {
    CONFIG.get().copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_defaults_and_configured_bounds() {
        let defaults = GeneralConfig::parse(b"{}").unwrap();
        assert_eq!(defaults.controller_range, 15);
        assert!(defaults.count_dyeing);
        assert_eq!(defaults.too_many_item_entity_drops, 200);
        for range in [4, 64] {
            let bytes =
                format!(r#"{{"controllerRange":{range},"limitedBarrelCountDyeingEnabled":false}}"#);
            let config = GeneralConfig::parse(bytes.as_bytes()).unwrap();
            assert_eq!(config.controller_range, range);
            assert!(!config.count_dyeing);
        }
        for value in ["3", "65", "-1", "4.5", "null", "\"15\""] {
            let bytes = format!(r#"{{"controllerRange":{value}}}"#);
            assert!(GeneralConfig::parse(bytes.as_bytes()).is_none());
        }
        assert!(GeneralConfig::parse(br#"{"limitedBarrelCountDyeingEnabled":0}"#).is_none());
    }

    #[test]
    fn drop_threshold_accepts_release_bounds_only() {
        for limit in [0, 2, 1000] {
            let bytes = format!(r#"{{"tooManyItemEntityDrops":{limit}}}"#);
            assert_eq!(
                GeneralConfig::parse(bytes.as_bytes())
                    .unwrap()
                    .too_many_item_entity_drops,
                limit
            );
        }
        for value in ["-1", "1001", "2.5", "true", "null", "\"2\""] {
            let bytes = format!(r#"{{"tooManyItemEntityDrops":{value}}}"#);
            assert!(GeneralConfig::parse(bytes.as_bytes()).is_none());
        }
    }

    #[test]
    fn automatic_packing_is_opt_in_and_requires_a_boolean() {
        assert_eq!(parse_drop_packed(b"{}"), Some(false));
        assert_eq!(parse_drop_packed(br#"{"dropPacked":true}"#), Some(true));
        assert_eq!(parse_drop_packed(br#"{"dropPacked":false}"#), Some(false));
        assert_eq!(parse_drop_packed(br#"{"dropPacked":1}"#), None);
    }
}
