//! Read the capacities of Fabric CEI tanks from their shared config.
use std::sync::OnceLock;

const PRINTER: &str = "printerFluidCapacity";
const LANTERN: &str = "experienceLanternFluidCapacity";

fn parse(value: &serde_json::Value, key: &str, min: u32, default: u32) -> u32 {
    value[key]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| (min..=i32::MAX as u32).contains(n))
        .unwrap_or(default)
}

fn configured(key: &str, min: u32, default: u32) -> u32 {
    static CONFIG: OnceLock<Option<serde_json::Value>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let root = moddedmc_api::data_dir().parent()?;
            std::fs::read(root.join("create-enchantment-industry").join("fluids.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        })
        .as_ref()
        .map_or(default, |value| parse(value, key, min, default))
}

pub(super) fn printer() -> u32 {
    static CAPACITY: OnceLock<u32> = OnceLock::new();
    *CAPACITY.get_or_init(|| configured(PRINTER, 1000, 4000))
}

pub(super) fn lantern() -> u32 {
    static CAPACITY: OnceLock<u32> = OnceLock::new();
    *CAPACITY.get_or_init(|| configured(LANTERN, 100, 1000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_capacity_bounds() {
        let printer = |value: &serde_json::Value| parse(value, PRINTER, 1000, 4000);
        assert_eq!(printer(&serde_json::json!({})), 4000);
        assert_eq!(printer(&serde_json::json!({PRINTER: 6000})), 6000);
        assert_eq!(printer(&serde_json::json!({PRINTER: 1000})), 1000);
        assert_eq!(printer(&serde_json::json!({PRINTER: 999})), 4000);
        assert_eq!(printer(&serde_json::json!({PRINTER: 2147483648_u64})), 4000);
        assert_eq!(
            parse(&serde_json::json!({LANTERN: 100}), LANTERN, 100, 1000),
            100
        );
        assert_eq!(
            parse(&serde_json::json!({LANTERN: 99}), LANTERN, 100, 1000),
            1000
        );
    }
}
