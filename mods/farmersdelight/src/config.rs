use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{RegistrationError, Registry, resources};
use serde::Deserialize;

static CONFIG: OnceLock<Common> = OnceLock::new();

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Common {
    pub settings: Settings,
    pub farming: Farming,
    pub crafting: Crafting,
    pub overrides: Overrides,
    pub world: World,
    pub debug: DebugSettings,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Settings {
    #[serde(rename = "enableFarmerFDTrades")]
    pub enable_farmer_fd_trades: bool,
    #[serde(rename = "enableWanderingTraderFDTrades")]
    pub enable_wandering_trader_fd_trades: bool,
    pub enable_rope_reeling: bool,
    pub canvas_sign_dark_background_list: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enable_farmer_fd_trades: true,
            enable_wandering_trader_fd_trades: true,
            enable_rope_reeling: true,
            canvas_sign_dark_background_list: [
                "gray", "purple", "blue", "brown", "green", "red", "black",
            ]
            .map(str::to_owned)
            .into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Farming {
    pub rich_soil_boost_chance: f64,
    pub enable_tomato_vine_climbing_tagged_ropes: bool,
    pub default_tomato_vine_rope: String,
}

impl Default for Farming {
    fn default() -> Self {
        Self {
            rich_soil_boost_chance: 0.2,
            enable_tomato_vine_climbing_tagged_ropes: true,
            default_tomato_vine_rope: "farmersdelight:rope".into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Crafting {
    pub enable_vanilla_crop_crates: bool,
    pub enable_cooking_pot_recipe_book: bool,
    pub cutting_board_fortune_bonus: f64,
}

impl Default for Crafting {
    fn default() -> Self {
        Self {
            enable_vanilla_crop_crates: true,
            enable_cooking_pot_recipe_book: true,
            cutting_board_fortune_bonus: 0.1,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Overrides {
    pub enable_cutting_board_dispenser_behavior: bool,
    pub enable_pumpkin_pie_sneak_to_place: bool,
    pub enable_vanilla_soup_extra_effects: bool,
    pub enable_rabbit_stew_buff: bool,
    #[serde(rename = "stack_size")]
    pub stack_size: StackSize,
}

impl Default for Overrides {
    fn default() -> Self {
        Self {
            enable_cutting_board_dispenser_behavior: true,
            enable_pumpkin_pie_sneak_to_place: false,
            enable_vanilla_soup_extra_effects: true,
            enable_rabbit_stew_buff: true,
            stack_size: StackSize::default(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct StackSize {
    pub enable_stackable_soup_items: bool,
    pub soup_item_list: Vec<String>,
}

impl Default for StackSize {
    fn default() -> Self {
        Self {
            enable_stackable_soup_items: true,
            soup_item_list: [
                "minecraft:mushroom_stew",
                "minecraft:beetroot_soup",
                "minecraft:rabbit_stew",
            ]
            .map(str::to_owned)
            .into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct World {
    #[serde(rename = "generateFDChestLoot")]
    pub generate_fd_chest_loot: bool,
    pub generate_village_compost_heaps: bool,
    #[serde(rename = "generateFDCropsOnVillageFarms")]
    pub generate_fd_crops_on_village_farms: bool,
}

impl Default for World {
    fn default() -> Self {
        Self {
            generate_fd_chest_loot: true,
            generate_village_compost_heaps: true,
            generate_fd_crops_on_village_farms: true,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct DebugSettings {
    pub enable_tomato_rope_permanence: bool,
}

impl Default for DebugSettings {
    fn default() -> Self {
        Self {
            enable_tomato_rope_permanence: true,
        }
    }
}

pub(crate) fn load() -> Result<(), RegistrationError> {
    let result = match fs::read_to_string(moddedmc_api::data_dir().join("common.json")) {
        Ok(text) => serde_json::from_str(&text).map_err(|error| error.to_string()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Common::default()),
        Err(error) => Err(error.to_string()),
    };
    let config = result.map_err(|error| {
        moddedmc_api::error(&format!("farmersdelight: invalid common.json: {error}"));
        RegistrationError::InvalidDefinition
    })?;
    if !(0.0..=1.0).contains(&config.farming.rich_soil_boost_chance) {
        moddedmc_api::error("farmersdelight: richSoilBoostChance must be between 0 and 1");
        return Err(RegistrationError::InvalidDefinition);
    }
    if !(0.0..=1.0).contains(&config.crafting.cutting_board_fortune_bonus) {
        moddedmc_api::error("farmersdelight: cuttingBoardFortuneBonus must be between 0 and 1");
        return Err(RegistrationError::InvalidDefinition);
    }
    CONFIG
        .set(config)
        .map_err(|_| RegistrationError::InvalidDefinition)
}

pub(crate) fn get() -> &'static Common {
    CONFIG.get_or_init(Common::default)
}

pub(super) fn configure_pack(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let config = get();
    if !config.crafting.enable_vanilla_crop_crates {
        let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        // The release conditions the packing recipes only so existing crates remain unpackable.
        for crop in ["beetroot", "carrot", "potato"] {
            resources.disable_pack_resource(
                registry,
                &format!("farmersdelight:recipe/{crop}_crate.json"),
            )?;
            resources.disable_pack_resource(
                registry,
                &format!("farmersdelight:advancement/recipes/building_blocks/{crop}_crate.json"),
            )?;
        }
    }
    if !config.world.generate_fd_crops_on_village_farms {
        let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for (biome, _) in crate::wild_generation::VILLAGE_COMPOST_HEAPS {
            resources.disable_pack_resource(
                registry,
                &format!("minecraft:worldgen/processor_list/farm_{biome}.json"),
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_defaults_and_partial_overrides() {
        let default: Common = serde_json::from_str("{}").unwrap();
        assert!(default.settings.enable_rope_reeling);
        assert!(default.settings.enable_farmer_fd_trades);
        assert!(default.settings.enable_wandering_trader_fd_trades);
        assert_eq!(default.farming.rich_soil_boost_chance, 0.2);
        assert!(default.farming.enable_tomato_vine_climbing_tagged_ropes);
        assert_eq!(
            default.farming.default_tomato_vine_rope,
            "farmersdelight:rope"
        );
        assert!(default.overrides.enable_cutting_board_dispenser_behavior);
        assert!(default.crafting.enable_cooking_pot_recipe_book);
        assert!(default.debug.enable_tomato_rope_permanence);

        let custom: Common = serde_json::from_str(include_str!(
            "../../../tests/fixtures/farmersdelight-rope-config/common.json"
        ))
        .unwrap();
        assert!(!custom.settings.enable_rope_reeling);
        assert!(!custom.farming.enable_tomato_vine_climbing_tagged_ropes);
        assert_eq!(
            custom.farming.default_tomato_vine_rope,
            "minecraft:iron_bars"
        );
        assert!(!custom.overrides.enable_cutting_board_dispenser_behavior);
        assert!(!custom.debug.enable_tomato_rope_permanence);
    }

    #[test]
    fn trade_flags_and_boost_are_independent() {
        let farmer_off: Common = serde_json::from_str(include_str!(
            "../../../tests/fixtures/farmersdelight-trade-soil-config/farmer-off.json"
        ))
        .unwrap();
        assert!(!farmer_off.settings.enable_farmer_fd_trades);
        assert!(farmer_off.settings.enable_wandering_trader_fd_trades);
        assert_eq!(farmer_off.farming.rich_soil_boost_chance, 0.0);
        let wanderer_off: Common = serde_json::from_str(include_str!(
            "../../../tests/fixtures/farmersdelight-trade-soil-config/wanderer-off.json"
        ))
        .unwrap();
        assert!(wanderer_off.settings.enable_farmer_fd_trades);
        assert!(!wanderer_off.settings.enable_wandering_trader_fd_trades);
        assert_eq!(wanderer_off.farming.rich_soil_boost_chance, 1.0);
    }

    #[test]
    fn release_crafting_and_world_config_loads_exact_keys() {
        let config: Common = serde_json::from_str(include_str!(
            "../../../tests/fixtures/farmersdelight-release-config/common.json"
        ))
        .unwrap();
        assert!(!config.crafting.enable_vanilla_crop_crates);
        assert_eq!(config.crafting.cutting_board_fortune_bonus, 1.0);
        assert!(config.overrides.enable_pumpkin_pie_sneak_to_place);
        assert!(!config.world.generate_fd_chest_loot);
        assert!(!config.world.generate_village_compost_heaps);
        assert!(!config.world.generate_fd_crops_on_village_farms);
    }

    #[test]
    fn cooking_pot_recipe_book_switch_is_independent() {
        let config: Common =
            serde_json::from_str(r#"{"crafting":{"enableCookingPotRecipeBook":false}}"#).unwrap();
        assert!(!config.crafting.enable_cooking_pot_recipe_book);
        assert!(config.crafting.enable_vanilla_crop_crates);
    }
}
