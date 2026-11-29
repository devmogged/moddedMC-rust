use moddedmc_api::container_loot::LootPool;

pub fn pools(key: &str) -> Vec<LootPool> {
    let Some(chest) = key.strip_prefix("minecraft:chests/") else {
        return Vec::new();
    };
    let pool = |item: &str, count, chance| LootPool {
        item: format!("musketmod:{item}"),
        count,
        chance,
    };
    if chest == "pillager_outpost" {
        // The ABI accepts a fixed count, not the source uniform 1..=5.
        return vec![
            pool("pistol", 1, 0.5),
            pool("cartridge", 3, 0.5),
            pool("cartridge", 3, 0.5),
        ];
    }
    let denominator = match chest {
        "buried_treasure" => 6.0,
        "desert_pyramid" => 20.0,
        "jungle_temple" | "simple_dungeon" => 10.0,
        "stronghold_corridor" | "woodland_mansion" => 5.0,
        "stronghold_crossing" | "stronghold_library" => 2.0,
        _ => return Vec::new(),
    };
    vec![pool(
        "musket_upgrade_smithing_template",
        1,
        1.0 / denominator,
    )]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_chest_weights_and_scope() {
        assert_eq!(
            pools("minecraft:chests/buried_treasure")[0].chance,
            1.0 / 6.0
        );
        assert_eq!(pools("minecraft:chests/stronghold_library")[0].chance, 0.5);
        assert_eq!(pools("minecraft:chests/pillager_outpost").len(), 3);
        assert!(pools("minecraft:chests/village/village_armorer").is_empty());
        assert!(pools("other:chests/buried_treasure").is_empty());
    }
}
