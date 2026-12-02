//! Additional items from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};

pub const GLOVE: &str = "alexsmobs:falconry_glove";
pub const WORM: &str = "alexsmobs:mysterious_worm";

fn defaults(components: impl IntoIterator<Item = (String, Value)>) -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        ("components".into(), Value::Compound(components.into_iter().collect())),
    ])).map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: GLOVE,
            display_name: "Falconry Glove",
            carrier: "minecraft:paper",
            model: "minecraft:item/leather",
        },
        &defaults([("minecraft:max_stack_size".into(), Value::Int(1))])?,
    )?;
    // shortcut: the original hand/inventory models and creative-tab exclusion
    // need client asset and creative tab support.
    for id in ["alexsmobs:falconry_glove_inventory", "alexsmobs:falconry_glove_hand"] {
        items::require().map_err(missing)?.add_item(reg, &Item {
            id,
            display_name: "This is not a Falconry Glove",
            carrier: "minecraft:paper",
            model: "minecraft:item/leather",
        })?;
    }
    // shortcut: summoning requires an item-entity tick hook before void removal.
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: WORM,
            display_name: "Mysterious Worm",
            carrier: "minecraft:paper",
            model: "minecraft:item/fermented_spider_eye",
        },
        &defaults([("minecraft:rarity".into(), Value::String("rare".into()))])?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn glove_recipe_matches_release() {
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/falconry_glove.json"
        )).unwrap();
        assert_eq!(recipe["result"]["id"], super::GLOVE);
        assert_eq!(recipe["key"]["H"]["item"], "alexsmobs:bear_fur");
        assert_eq!(recipe["key"]["L"]["item"], "minecraft:leather");
        assert_eq!(recipe["pattern"], serde_json::json!([" L ", "LLL", " H "]));
    }
}
