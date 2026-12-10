//! BottledCloudModule ordinary glass-bottle acquisition (Quark 4.1-489).
use std::sync::OnceLock;

use moddedmc_api::{InterfaceUnavailable, RegistrationError, Registry, native_item_use, resources};

const CONFIG: &str = "bottled-cloud.json";
const BOTTLE: &str = "minecraft:glass_bottle";
const CLOUD: &str = "quark:bottled_cloud";
const ADVANCEMENT: &str = "quark:advancement/content/get_bottled_cloud.json";

#[derive(Clone, Copy)]
struct Levels {
    bottom: i32,
    top: i32,
}

impl Levels {
    fn from_config(config: Option<&serde_json::Value>) -> Self {
        let value = |key, default| {
            config
                .and_then(|config| config.get(key)?.as_i64())
                .and_then(|number| i32::try_from(number).ok())
                .unwrap_or(default)
        };
        Self {
            bottom: value("cloudLevelBottom", 191),
            top: value("cloudLevelTop", 196),
        }
    }

    fn admits(self, y: f64) -> bool {
        y > f64::from(self.bottom) && y < f64::from(self.top)
    }
}

static LEVELS: OnceLock<Levels> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    if crate::module_enabled(CONFIG) {
        native_item_use::require()?;
        let config = std::fs::read_to_string(moddedmc_api::data_dir().join(CONFIG))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        let _ = LEVELS.set(Levels::from_config(config.as_ref()));
    }
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if LEVELS.get().is_none() {
        return resources::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .disable_pack_resource(reg, ADVANCEMENT);
    }
    native_item_use::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_use(reg, &[BOTTLE], collect)
}

fn collect(action: &native_item_use::Use<'_>) -> bool {
    let Some((levels, player)) = LEVELS.get().zip(action.player.view()) else {
        return false;
    };
    if !levels.admits(player.position[1]) {
        return false;
    }
    let Ok(output) = fastnbt::to_bytes(&fastnbt::nbt!({"id": CLOUD, "count": 1i32})) else {
        return false;
    };
    // The release shrinks the physical bottle in both survival and creative,
    // then inserts one fresh bottled cloud (or drops it if the inventory is full).
    action.exchange(&output, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_band_uses_strict_fractional_player_height_and_release_defaults() {
        let levels = Levels::from_config(None);
        for y in [190.9, 191.0, 196.0, 196.1, f64::NAN] {
            assert!(!levels.admits(y));
        }
        for y in [191.0001, 193.0, 195.9999] {
            assert!(levels.admits(y));
        }
    }

    #[test]
    fn config_changes_the_band_without_reordering_the_bounds() {
        let config = serde_json::json!({"cloudLevelBottom": 80, "cloudLevelTop": 83});
        let levels = Levels::from_config(Some(&config));
        assert!(levels.admits(81.5));
        assert!(!levels.admits(193.0));
        let config = serde_json::json!({"cloudLevelBottom": 83, "cloudLevelTop": 80});
        assert!(!Levels::from_config(Some(&config)).admits(81.5));
    }
}
