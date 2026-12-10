use moddedmc_api::container_loot::LootTableAppend;

pub fn tables(key: &str) -> Vec<LootTableAppend> {
    let Some(chest) = key.strip_prefix("minecraft:chests/") else {
        return Vec::new();
    };
    match chest {
        "buried_treasure"
        | "desert_pyramid"
        | "jungle_temple"
        | "pillager_outpost"
        | "simple_dungeon"
        | "stronghold_corridor"
        | "stronghold_crossing"
        | "stronghold_library"
        | "woodland_mansion" => {}
        _ => return Vec::new(),
    }
    // Roll the source's nested table once, without recursively applying modifiers.
    vec![LootTableAppend {
        table: format!("musketmod:chests/{chest}"),
        inherit_modifiers: false,
    }]
}
