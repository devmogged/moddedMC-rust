use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError,
    services::create_recipe_conversion::{self, Converters},
    tags::{self, Tags},
};
use serde::Deserialize;
use serde_json::{Value, json};

const IRON_KNIFE: &str = "farmersdelight:iron_knife";
const SAWING_TICKS: u32 = 50;
const STRIP_SAWING: &str = "create_central_kitchen:strip_sawing";
static HOST: OnceLock<(Converters, Tags)> = OnceLock::new();
static CONFIG: OnceLock<RecipeConfig> = OnceLock::new();

#[derive(Default, Deserialize)]
#[serde(default)]
struct CommonConfig {
    recipes: RecipeConfig,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RecipeConfig {
    add_tree_bark_to_sawing_recipes: bool,
    convert_cutting_board_recipes_to_sawing_recipes: bool,
    convert_cutting_board_recipes_to_deploying_recipes: bool,
}

impl Default for RecipeConfig {
    fn default() -> Self {
        Self {
            add_tree_bark_to_sawing_recipes: true,
            convert_cutting_board_recipes_to_sawing_recipes: true,
            convert_cutting_board_recipes_to_deploying_recipes: true,
        }
    }
}

fn read_config() -> Result<RecipeConfig, RegistrationError> {
    let path = moddedmc_api::data_dir().join("common.json");
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<CommonConfig>(&text)
            .map(|config| config.recipes)
            .map_err(|error| {
                moddedmc_api::error(&format!(
                    "create-central-kitchen: invalid common.json: {error}"
                ));
                RegistrationError::InvalidDefinition
            }),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(RecipeConfig::default()),
        Err(error) => {
            moddedmc_api::error(&format!(
                "create-central-kitchen: cannot read common.json: {error}"
            ));
            Err(RegistrationError::InvalidDefinition)
        }
    }
}

pub(crate) fn start() -> Result<(), InterfaceUnavailable> {
    let _ = HOST.set((create_recipe_conversion::require()?, tags::require()?));
    Ok(())
}

pub(crate) fn register() -> Result<(), RegistrationError> {
    let (converters, _) = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = CONFIG.set(read_config()?);
    if converters.register("create-central-kitchen:cutting", convert) {
        Ok(())
    } else {
        Err(RegistrationError::InvalidDefinition)
    }
}

fn convert(path: &str, source: &[u8]) -> Vec<Vec<u8>> {
    if path.ends_with("_manual_only.json") {
        return Vec::new();
    }
    let (Some((_, tags)), Some(config)) = (HOST.get(), CONFIG.get()) else {
        return Vec::new();
    };
    let has_tag = |id: &str, tag: &str| tags.contains("item", tag, id);
    let Ok(recipe) = serde_json::from_slice::<Value>(source) else {
        return Vec::new();
    };
    if path.starts_with("create_central_kitchen:recipe/sawing/strip/")
        && recipe.get("type").and_then(Value::as_str) == Some(STRIP_SAWING)
    {
        return strip_recipe(recipe, config)
            .and_then(|recipe| serde_json::to_vec(&recipe).ok())
            .into_iter()
            .collect();
    }
    recipes(&recipe, config, has_tag)
        .iter()
        .filter_map(|value| serde_json::to_vec(value).ok())
        .collect()
}

fn strip_recipe(mut recipe: Value, config: &RecipeConfig) -> Option<Value> {
    let results = recipe.get_mut("results")?.as_array_mut()?;
    if results.is_empty() {
        return None;
    }
    if !config.add_tree_bark_to_sawing_recipes {
        results.truncate(1);
    }
    recipe["type"] = json!("create:cutting");
    Some(recipe)
}

fn recipes(raw: &Value, config: &RecipeConfig, has_tag: impl Fn(&str, &str) -> bool) -> Vec<Value> {
    if raw.get("type").and_then(Value::as_str) != Some("farmersdelight:cutting")
        || raw.get("neoforge:conditions").is_some()
    {
        return Vec::new();
    }
    let Some([ingredient]) = raw
        .get("ingredients")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    else {
        return Vec::new();
    };
    let Some(results) = raw
        .get("result")
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
    else {
        return Vec::new();
    };
    let Some(tool) = raw.get("tool") else {
        return Vec::new();
    };
    let tool = tool_ingredient(tool);
    let mut recipes = Vec::with_capacity(2);
    if config.convert_cutting_board_recipes_to_deploying_recipes {
        recipes.push(json!({
            "type": "create:deploying",
            "ingredients": [ingredient, tool],
            "results": results,
            "wear_held_item": true,
        }));
    }
    if config.convert_cutting_board_recipes_to_sawing_recipes && matches_knife(&tool, &has_tag) {
        recipes.push(json!({
            "type": "create:cutting",
            "ingredients": [ingredient],
            "results": results,
            "processing_time": SAWING_TICKS,
        }));
    }
    recipes
}

fn tool_ingredient(tool: &Value) -> Value {
    if let Some(children) = tool.as_array() {
        return Value::Array(children.iter().map(tool_ingredient).collect());
    }
    if tool.get("type").and_then(Value::as_str) != Some("farmersdelight:item_ability") {
        return tool.clone();
    }
    let tag = match tool.get("action").and_then(Value::as_str) {
        Some("knife_dig") => "c:tools/knife",
        Some("axe_strip" | "axe_dig" | "axe_scrape" | "axe_wax_off") => "minecraft:axes",
        Some("shovel_dig") => "minecraft:shovels",
        Some("shears_harvest") => "c:tools/shear",
        _ => return Value::Null,
    };
    json!({"tag": tag})
}

fn matches_knife(ingredient: &Value, has_tag: &impl Fn(&str, &str) -> bool) -> bool {
    match ingredient {
        Value::Array(children) => children.iter().any(|child| matches_knife(child, has_tag)),
        Value::String(item) => {
            item == IRON_KNIFE
                || item
                    .strip_prefix('#')
                    .is_some_and(|tag| has_tag(IRON_KNIFE, tag))
        }
        Value::Object(properties) => {
            properties.get("item").and_then(Value::as_str) == Some(IRON_KNIFE)
                || properties
                    .get("tag")
                    .and_then(Value::as_str)
                    .is_some_and(|tag| has_tag(IRON_KNIFE, tag))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iron_knife_recipes_preserve_output_chances_when_converted() {
        let mut source = json!({
            "type": "farmersdelight:cutting",
            "ingredients": [{"item":"minecraft:beef"}],
            "tool": [{"type":"farmersdelight:item_ability", "action":"knife_dig"}],
            "result": [{"chance":0.25, "item":{"id":"farmersdelight:minced_beef", "count":2}}],
        });
        let knife =
            |item: &str, tag: &str| item == "farmersdelight:iron_knife" && tag == "c:tools/knife";
        let converted = recipes(&source, &RecipeConfig::default(), knife);
        assert_eq!(converted[0]["ingredients"][1][0]["tag"], "c:tools/knife");
        assert_eq!(converted[0]["wear_held_item"], true);
        assert_eq!(converted[1]["type"], "create:cutting");
        assert_eq!(converted[1]["processing_time"], 50);
        assert!(
            converted
                .iter()
                .all(|recipe| recipe["results"] == source["result"])
        );

        source["tool"] = json!({"tag":"minecraft:axes"});
        let converted = recipes(&source, &RecipeConfig::default(), knife);
        assert_eq!(converted.len(), 1);
        assert_eq!(converted[0]["type"], "create:deploying");
    }

    #[test]
    fn disabled_converters_leave_stripping_without_the_byproduct() {
        let config = serde_json::from_str::<CommonConfig>(
            r#"{"recipes":{"addTreeBarkToSawingRecipes":false,
                "convertCuttingBoardRecipesToSawingRecipes":false,
                "convertCuttingBoardRecipesToDeployingRecipes":false}}"#,
        )
        .expect("valid release option names")
        .recipes;
        let cutting = json!({
            "type": "farmersdelight:cutting",
            "ingredients": [{"item":"minecraft:beef"}],
            "tool": {"item":"farmersdelight:iron_knife"},
            "result": [{"item":{"id":"farmersdelight:minced_beef","count":2}}],
        });
        assert!(recipes(&cutting, &config, |_, _| true).is_empty());
        let stripping = json!({
            "type": STRIP_SAWING,
            "ingredients": [{"item":"minecraft:oak_log"}],
            "results": [{"id":"minecraft:stripped_oak_log"}, {"id":"farmersdelight:tree_bark"}],
        });
        let recipe = strip_recipe(stripping, &config).expect("two valid outputs");
        assert_eq!(recipe["type"], "create:cutting");
        assert_eq!(
            recipe["results"],
            json!([{"id":"minecraft:stripped_oak_log"}])
        );
    }
}
