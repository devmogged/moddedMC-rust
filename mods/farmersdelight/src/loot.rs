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
    let straw = match id {
        "minecraft:blocks/short_grass" | "minecraft:blocks/tall_grass" => Some("grass"),
        "minecraft:blocks/wheat" => Some("wheat"),
        "farmersdelight:blocks/sandy_shrub" => Some("sandy_shrub"),
        _ => None,
    };
    if let Some(straw) = straw {
        return vec![LootTableAppend {
            table: format!("farmersdelight:straw/{straw}"),
            inherit_modifiers: false,
        }];
    }
    if let Some(entity) = id.strip_prefix("minecraft:entities/") {
        let pool = match entity {
            "chicken" => "feather",
            "hoglin" => "hoglin",
            "pig" => "pig",
            "cow" | "mooshroom" | "horse" | "donkey" | "mule" | "llama" | "trader_llama" => {
                "leather"
            }
            "rabbit" => "rabbit_hide",
            "shulker" => "shulker_shell",
            "spider" | "cave_spider" => "string",
            "pillager" | "evoker" | "vindicator" => "illager",
            "zombie" | "husk" | "zombie_villager" => "zombie",
            _ => return Vec::new(),
        };
        return vec![LootTableAppend {
            table: format!("farmersdelight:scavenging/{pool}"),
            inherit_modifiers: false,
        }];
    }
    if !crate::config::get().world.generate_fd_chest_loot {
        return Vec::new();
    }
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
