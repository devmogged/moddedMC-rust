//! Read the same startup capacity as the Fabric CEI printer.
use std::sync::OnceLock;

const KEY: &str = "printerFluidCapacity";
const DEFAULT_CAPACITY: u32 = 4000;

fn parse(value: &serde_json::Value) -> u32 {
    value[KEY]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| (1000..=i32::MAX as u32).contains(n))
        .unwrap_or(DEFAULT_CAPACITY)
}

pub(super) fn get() -> u32 {
    static CAPACITY: OnceLock<u32> = OnceLock::new();
    *CAPACITY.get_or_init(|| {
        let Some(root) = moddedmc_api::data_dir().parent() else {
            return DEFAULT_CAPACITY;
        };
        std::fs::read(root.join("create-enchantment-industry").join("fluids.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .map(|value| parse(&value))
            .unwrap_or(DEFAULT_CAPACITY)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_capacity_bounds() {
        assert_eq!(parse(&serde_json::json!({})), 4000);
        assert_eq!(parse(&serde_json::json!({KEY: 6000})), 6000);
        assert_eq!(parse(&serde_json::json!({KEY: 1000})), 1000);
        assert_eq!(parse(&serde_json::json!({KEY: 999})), 4000);
        assert_eq!(parse(&serde_json::json!({KEY: 2147483648_u64})), 4000);
    }
}
