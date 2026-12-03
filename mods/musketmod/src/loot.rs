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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn source_chest_tables_preserve_outpost_ammo_rolls() {
        for chest in [
            "buried_treasure",
            "desert_pyramid",
            "jungle_temple",
            "pillager_outpost",
            "simple_dungeon",
            "stronghold_corridor",
            "stronghold_crossing",
            "stronghold_library",
            "woodland_mansion",
        ] {
            let appended = tables(&format!("minecraft:chests/{chest}"));
            assert_eq!(appended.len(), 1);
            assert_eq!(appended[0].table, format!("musketmod:chests/{chest}"));
            assert!(!appended[0].inherit_modifiers);
        }
        assert!(tables("minecraft:chests/village/village_armorer").is_empty());
        assert!(tables("other:chests/buried_treasure").is_empty());
        assert!(tables("musketmod:chests/pillager_outpost").is_empty());

        let table: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/musketmod/loot_table/chests/pillager_outpost.json"
        ))
        .unwrap();
        let pools = table["pools"].as_array().unwrap();
        assert_eq!(pools.len(), 2);
        assert_eq!(pools[0]["rolls"], 1.0);
        assert_eq!(pools[0]["entries"][1]["name"], "musketmod:pistol");
        assert_eq!(pools[1]["rolls"], 2.0);
        let entries = pools[1]["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["type"], "minecraft:empty");
        assert_eq!(entries[1]["name"], "musketmod:cartridge");
        let count = &entries[1]["functions"][0]["count"];
        assert_eq!(count["type"], "minecraft:uniform");
        assert_eq!(count["min"], 1.0);
        assert_eq!(count["max"], 5.0);
    }
}
