//! Server settings shared by the controller, limited barrels and packing.
use std::sync::OnceLock;

pub(crate) use crate::release_settings::JsonGeneralConfig as GeneralConfig;

impl GeneralConfig {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        Self::read_value(&json)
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
mod generated_general_tests {
    use super::*;
    use crate::release_settings;

    fn previous(bytes: &[u8]) -> Option<(u32, bool, u64)> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let object = json.as_object()?;
        let controller_range = match object.get("controllerRange") {
            None => release_settings::CONTROLLER_RANGE,
            Some(value) => u32::try_from(value.as_u64()?).ok()?,
        };
        if !(4..=64).contains(&controller_range) {
            return None;
        }
        let count_dyeing = match object.get("limitedBarrelCountDyeingEnabled") {
            None => release_settings::LIMITED_BARREL_COUNT_DYEING_ENABLED,
            Some(value) => value.as_bool()?,
        };
        let too_many_item_entity_drops = match object.get("tooManyItemEntityDrops") {
            None => release_settings::TOO_MANY_ITEM_ENTITY_DROPS,
            Some(value) => value.as_u64()?,
        };
        (too_many_item_entity_drops <= 1000).then_some((
            controller_range,
            count_dyeing,
            too_many_item_entity_drops,
        ))
    }

    #[test]
    fn generated_general_preserves_value_admission_and_last_key_wins() {
        for input in [
            "{}",
            r#"{"controllerRange":4,"limitedBarrelCountDyeingEnabled":false,"tooManyItemEntityDrops":0}"#,
            r#"{"controllerRange":64,"tooManyItemEntityDrops":1000,"unknown":true}"#,
            r#"{"controllerRange":3}"#,
            r#"{"controllerRange":65}"#,
            r#"{"controllerRange":4294967296}"#,
            r#"{"controllerRange":4.0}"#,
            r#"{"controllerRange":-1}"#,
            r#"{"controllerRange":null}"#,
            r#"{"limitedBarrelCountDyeingEnabled":1}"#,
            r#"{"tooManyItemEntityDrops":1001}"#,
            r#"{"tooManyItemEntityDrops":"200"}"#,
            r#"{"controllerRange":3,"controllerRange":4}"#,
            r#"{"controllerRange":4,"controllerRange":3}"#,
            "[]",
            "null",
            "not json",
        ] {
            let actual = GeneralConfig::parse(input.as_bytes()).map(|s| {
                (
                    s.controller_range,
                    s.count_dyeing,
                    s.too_many_item_entity_drops,
                )
            });
            assert_eq!(actual, previous(input.as_bytes()), "{input}");
        }
    }
}
