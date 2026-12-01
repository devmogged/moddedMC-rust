use moddedmc_api::container_loot::LootTableAppend;

const TARGETS: &[&str] = &[
    "desert_pyramid",
    "end_city_treasure",
    "jungle_temple",
    "nether_bridge",
    "ruined_portal",
    "simple_dungeon",
    "stronghold_corridor",
    "village/village_weaponsmith",
];

/// Evaluate the original local resource table as a nested pool, retaining
/// its weights, roll ranges and modifiers. No original resources are bundled.
pub(crate) fn tables(key: &str) -> Vec<LootTableAppend> {
    let Some(chest) = key.strip_prefix("minecraft:chests/") else {
        return Vec::new();
    };
    if !TARGETS.contains(&chest) {
        return Vec::new();
    }
    vec![LootTableAppend {
        table: format!("magistuarmory:chests/{chest}"),
        inherit_modifiers: true,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_eight_release_targets_append_exact_local_table_once() {
        assert_eq!(TARGETS.len(), 8);
        for target in TARGETS {
            let tables = tables(&format!("minecraft:chests/{target}"));
            assert_eq!(tables.len(), 1);
            assert_eq!(tables[0].table, format!("magistuarmory:chests/{target}"));
            assert!(tables[0].inherit_modifiers);
        }
        assert!(tables("minecraft:chests/village/village_armorer").is_empty());
        assert!(tables("other:chests/simple_dungeon").is_empty());
        assert!(tables("magistuarmory:chests/simple_dungeon").is_empty());
    }
}
