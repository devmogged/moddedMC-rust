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
