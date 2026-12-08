//! Released Fabric 2.5.4 CEIFluidsConfig settings.
use std::sync::OnceLock;

const KEY: &str = "printerFluidCapacity";
const DEFAULT_CAPACITY: i32 = 4000;

#[derive(Clone, Copy)]
pub(crate) struct Settings {
    pub experience_vaporize_on_placement: bool,
    pub capacity: i32,
    pub generation_change: i32,
    pub enchantment_cost_multiplier: f64,
    pub denylist_stops_copying: bool,
    pub written_books: bool,
    pub enchanted_books: bool,
    pub create_copies: bool,
    pub package_patterns: bool,
    pub package_addresses: bool,
    pub custom_names: bool,
    pub banner_patterns: bool,
    pub print_as_item_name: bool,
    pub lantern: LanternSettings,
}

#[derive(Clone, Copy)]
pub(crate) struct LanternSettings {
    pub capacity: u32,
    pub drain_rate: u32,
    pub pull: bool,
    pub radius: u32,
    pub force: f64,
}

const DEFAULT: Settings = Settings {
    experience_vaporize_on_placement: true,
    capacity: DEFAULT_CAPACITY,
    generation_change: -3,
    enchantment_cost_multiplier: 1.0,
    denylist_stops_copying: true,
    written_books: true,
    enchanted_books: true,
    create_copies: true,
    package_patterns: true,
    package_addresses: true,
    custom_names: true,
    banner_patterns: true,
    print_as_item_name: false,
    lantern: LanternSettings {
        capacity: 1000,
        drain_rate: 50,
        pull: true,
        radius: 10,
        force: 0.075,
    },
};

fn parse(value: &serde_json::Value) -> Settings {
    let enabled = |key: &str| value[key].as_bool().unwrap_or(true);
    let integer = |key: &str, min, default| {
        value[key]
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .filter(|value| (min..=i32::MAX as u32).contains(value))
            .unwrap_or(default)
    };
    Settings {
        experience_vaporize_on_placement: value["experienceVaporizeOnPlacement"]
            .as_bool()
            .unwrap_or(DEFAULT.experience_vaporize_on_placement),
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
        denylist_stops_copying: enabled("printingEnchantedBookDenylistStopCopying"),
        written_books: enabled("enableWrittenBookPrinting"),
        enchanted_books: enabled("enableEnchantedBookPrinting"),
        create_copies: enabled("enableCreateCopiableItemPrinting"),
        package_patterns: enabled("enablePackagePatternPrinting"),
        package_addresses: enabled("enablePackageAddressPrinting"),
        custom_names: enabled("enableCustomNamePrinting"),
        banner_patterns: enabled("enableBannerPatternPrinting"),
        print_as_item_name: value["printingCustomNameAsItemName"]
            .as_bool()
            .unwrap_or(false),
        lantern: LanternSettings {
            capacity: integer(
                "experienceLanternFluidCapacity",
                100,
                DEFAULT.lantern.capacity,
            ),
            drain_rate: integer("experienceLanternDrainRate", 1, DEFAULT.lantern.drain_rate),
            pull: enabled("experienceLanternPullToggle"),
            radius: integer("experienceLanternPullRadius", 0, DEFAULT.lantern.radius),
            force: value["experienceLanternPullForceMultiplier"]
                .as_f64()
                .filter(|force| (0.0..=0.5).contains(force))
                .unwrap_or(DEFAULT.lantern.force),
        },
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
