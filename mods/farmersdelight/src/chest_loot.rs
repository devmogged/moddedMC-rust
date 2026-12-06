use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    container_loot::{self, ContainerLoot, LootTableAppend},
};

static HOST: OnceLock<ContainerLoot> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let loot = container_loot::require()?;
    loot.require_tables()?;
    let _ = HOST.set(loot);
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    HOST.get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register_tables(registry, tables)
}

fn tables(id: &str) -> Vec<LootTableAppend> {
    let bonuses: &[&str] = match id {
        "minecraft:blocks/cake" => &["slicing_cake"],
        "minecraft:blocks/short_grass" => &["straw_from_grass"],
        "minecraft:blocks/tall_grass" => &["straw_from_tall_grass"],
        "minecraft:blocks/wheat" => &["straw_from_mature_wheat"],
        "farmersdelight:blocks/sandy_shrub" => &["straw_from_sandy_shrub"],
        "minecraft:entities/zombie"
        | "minecraft:entities/husk"
        | "minecraft:entities/zombie_villager" => &["add_onion_to_zombies"],
        "minecraft:entities/pillager"
        | "minecraft:entities/evoker"
        | "minecraft:entities/vindicator" => &["add_onion_to_illagers"],
        "minecraft:entities/chicken" => &["scavenging_feather"],
        "minecraft:entities/hoglin" => &[
            "scavenging_ham_from_hoglin",
            "scavenging_smoked_ham_from_hoglin",
        ],
        "minecraft:entities/pig" => &["scavenging_ham_from_pig", "scavenging_smoked_ham_from_pig"],
        "minecraft:entities/cow"
        | "minecraft:entities/mooshroom"
        | "minecraft:entities/horse"
        | "minecraft:entities/donkey"
        | "minecraft:entities/mule"
        | "minecraft:entities/llama"
        | "minecraft:entities/trader_llama" => &["scavenging_leather"],
        "minecraft:entities/rabbit" => &["scavenging_rabbit_hide"],
        "minecraft:entities/shulker" => &["scavenging_shulker_shell"],
        "minecraft:entities/spider" | "minecraft:entities/cave_spider" => &["scavenging_string"],
        id if id.starts_with("minecraft:blocks/")
            && (id == "minecraft:blocks/candle_cake" || id.ends_with("_candle_cake")) =>
        {
            &["slicing_candle_cake"]
        }
        _ => return chest_tables(id),
    };
    bonuses
        .iter()
        .map(|name| LootTableAppend {
            table: format!("farmersdelight:bonuses/{name}"),
            inherit_modifiers: false,
        })
        .collect()
}

fn chest_tables(id: &str) -> Vec<LootTableAppend> {
    let Some(chest) = id.strip_prefix("minecraft:chests/") else {
        return Vec::new();
    };
    let table = match chest {
        "abandoned_mineshaft"
        | "bastion_hoglin_stable"
        | "bastion_treasure"
        | "end_city_treasure"
        | "pillager_outpost"
        | "ruined_portal"
        | "shipwreck_supply"
        | "simple_dungeon" => chest,
        "village/village_butcher"
        | "village/village_desert_house"
        | "village/village_plains_house"
        | "village/village_savanna_house"
        | "village/village_snowy_house"
        | "village/village_taiga_house" => chest.trim_start_matches("village/"),
        _ => return Vec::new(),
    };
    vec![LootTableAppend {
        table: format!("farmersdelight:chests/fd_{table}"),
        inherit_modifiers: false,
    }]
}
