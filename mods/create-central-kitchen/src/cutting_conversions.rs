use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError,
    services::create_recipe_conversion::{self, Converters},
    tags::{self, Tags},
};
use serde_json::{Value, json};

const IRON_KNIFE: &str = "farmersdelight:iron_knife";
const SAWING_TICKS: u32 = 50;
static HOST: OnceLock<(Converters, Tags)> = OnceLock::new();

pub(crate) fn start() -> Result<(), InterfaceUnavailable> {
    let _ = HOST.set((create_recipe_conversion::require()?, tags::require()?));
    Ok(())
}

pub(crate) fn register() -> Result<(), RegistrationError> {
    let (converters, _) = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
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
    let Some((_, tags)) = HOST.get() else {
        return Vec::new();
    };
    let has_tag = |id: &str, tag: &str| tags.contains("item", tag, id);
    let Ok(recipe) = serde_json::from_slice::<Value>(source) else {
        return Vec::new();
    };
    recipes(&recipe, has_tag)
        .iter()
        .filter_map(|value| serde_json::to_vec(value).ok())
        .collect()
}

fn recipes(raw: &Value, has_tag: impl Fn(&str, &str) -> bool) -> Vec<Value> {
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
    let mut recipes = vec![json!({
        "type": "create:deploying",
        "ingredients": [ingredient, tool],
        "results": results,
        "wear_held_item": true,
    })];
    if matches_knife(&tool, &has_tag) {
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
        let converted = recipes(&source, knife);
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
        let converted = recipes(&source, knife);
        assert_eq!(converted.len(), 1);
        assert_eq!(converted[0]["type"], "create:deploying");
    }
}
