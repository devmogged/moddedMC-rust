//! Released Fabric 2.5.4 CEIFluidsConfig printer capacity and book settings.
use std::sync::OnceLock;

const KEY: &str = "printerFluidCapacity";
const DEFAULT_CAPACITY: i32 = 4000;

#[derive(Clone, Copy)]
pub(crate) struct Settings {
    pub capacity: i32,
    pub generation_change: i32,
    pub enchantment_cost_multiplier: f64,
    pub denylist_stop_copying: bool,
}

const DEFAULT: Settings = Settings {
    capacity: DEFAULT_CAPACITY,
    generation_change: -3,
    enchantment_cost_multiplier: 1.0,
    denylist_stop_copying: true,
};

fn parse(value: &serde_json::Value) -> Settings {
    Settings {
        capacity: value[KEY]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .filter(|n| *n >= 1000)
            .unwrap_or(DEFAULT.capacity),
        generation_change: value["printingGenerationChange"]
            .as_i64()
            .filter(|n| (-3..=1).contains(n))
            .map_or(DEFAULT.generation_change, |n| n as i32),
        enchantment_cost_multiplier: value["printingEnchantedBookCostMultiplier"]
            .as_f64()
            .filter(|n| (0.01..=100.0).contains(n))
            .unwrap_or(DEFAULT.enchantment_cost_multiplier),
        denylist_stop_copying: value["printingEnchantedBookDenylistStopCopying"]
            .as_bool()
            .unwrap_or(DEFAULT.denylist_stop_copying),
    }
}

pub(crate) fn get() -> Settings {
    // Pure unit tests run without a loaded mod host.
    if cfg!(test) {
        return DEFAULT;
    }
    static SETTINGS: OnceLock<Settings> = OnceLock::new();
    *SETTINGS.get_or_init(|| {
        std::fs::read(moddedmc_api::data_dir().join("fluids.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .map(|value| parse(&value))
            .unwrap_or(DEFAULT)
    })
}

pub(crate) fn capacity() -> i32 {
    get().capacity
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_capacity_bounds() {
        assert_eq!(parse(&serde_json::json!({})).capacity, 4000);
        assert_eq!(parse(&serde_json::json!({KEY: 6000})).capacity, 6000);
        assert_eq!(parse(&serde_json::json!({KEY: 1000})).capacity, 1000);
        assert_eq!(parse(&serde_json::json!({KEY: 999})).capacity, 4000);
        assert_eq!(
            parse(&serde_json::json!({KEY: 2147483648_i64})).capacity,
            4000
        );
    }

    #[test]
    fn released_book_settings_bounds() {
        let configured = parse(&serde_json::json!({
            "printingGenerationChange": 1,
            "printingEnchantedBookCostMultiplier": 1.5
        }));
        assert_eq!(configured.generation_change, 1);
        assert_eq!(configured.enchantment_cost_multiplier, 1.5);
        let invalid = parse(&serde_json::json!({
            "printingGenerationChange": 2,
            "printingEnchantedBookCostMultiplier": 0.001
        }));
        assert_eq!(invalid.generation_change, -3);
        assert_eq!(invalid.enchantment_cost_multiplier, 1.0);
    }
}
