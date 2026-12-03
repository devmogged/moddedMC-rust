//! Capacity for the Fabric CEI 2.5.4 Classic Blaze Enchanter tanks.
use std::sync::OnceLock;

const DEFAULT_CAPACITY: u32 = 4000;
const CONFIG_FILE: &str = "classic.json";
const CONFIG_DIRECTORY: &str = "create-enchantment-industry";
const KEY: &str = "classicBlazeEnchanterFluidCapacity";

fn parse(value: &serde_json::Value) -> u32 {
    value[KEY]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| (1000..=i32::MAX as u32).contains(n))
        .unwrap_or(DEFAULT_CAPACITY)
}

fn load() -> u32 {
    let Some(config_root) = moddedmc_api::data_dir().parent() else {
        return DEFAULT_CAPACITY;
    };
    let path = config_root.join(CONFIG_DIRECTORY).join(CONFIG_FILE);
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .map(|value| parse(&value))
        .unwrap_or(DEFAULT_CAPACITY)
}

pub(super) fn get() -> u32 {
    static CAPACITY: OnceLock<u32> = OnceLock::new();
    *CAPACITY.get_or_init(load)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_matches_release_default_and_minimum() {
        assert_eq!(parse(&serde_json::json!({})), 4000);
        assert_eq!(parse(&serde_json::json!({KEY: 6000})), 6000);
        assert_eq!(parse(&serde_json::json!({KEY: 999})), 4000);
        assert_eq!(parse(&serde_json::json!({KEY: -1})), 4000);
    }
}
