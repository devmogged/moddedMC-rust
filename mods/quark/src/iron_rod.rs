//! IronRodModule's released states and End Rod placement.

use std::{fs, sync::OnceLock};

use moddedmc_api::{
    Pos, RegistrationError, Registry, block_light,
    block_physics::{BlockPhysics, StatePredicates},
    content::{Block, BlockMaterial, Content, Placement, State, UNLOADED_STATE},
    resources,
};

use crate::{CONTENT, IDENTITY, module_enabled};

const ID: &str = "quark:iron_rod";
const CONFIG: &str = "iron-rod.json";
const RECIPE_FILES: [&str; 4] = [
    "quark:recipe/automation/crafting/iron_rod.json",
    "quark:advancement/recipes/redstone/automation/crafting/iron_rod.json",
    "quark:recipe/automation/crafting/iron_rod_pre_end.json",
    "quark:advancement/recipes/redstone/automation/crafting/iron_rod_pre_end.json",
];
const DIRECTIONS: [(&str, i16, i16, [i32; 3]); 6] = [
    ("down", 180, 0, [0, -1, 0]),
    ("up", 0, 0, [0, 1, 0]),
    ("north", 90, 0, [0, 0, -1]),
    ("south", 90, 180, [0, 0, 1]),
    ("west", 90, 270, [-1, 0, 0]),
    ("east", 90, 90, [1, 0, 0]),
];
static STATES: OnceLock<[[Option<u32>; 2]; 6]> = OnceLock::new();

fn properties(facing: &str, connected: bool) -> String {
    format!("connected={connected},facing={facing}")
}

fn state_ids(content: Content) -> &'static [[Option<u32>; 2]; 6] {
    STATES.get_or_init(|| {
        DIRECTIONS.map(|(facing, _, _, _)| {
            [true, false]
                .map(|connected| content.state(&format!("{ID}[{}]", properties(facing, connected))))
        })
    })
}

fn pre_end_recipe(value: &serde_json::Value) -> bool {
    value
        .get("usePreEndRecipe")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

fn disabled_recipe_files(enabled: bool, pre_end: bool) -> &'static [&'static str] {
    match (enabled, pre_end) {
        (false, _) => &RECIPE_FILES,
        (true, false) => &RECIPE_FILES[2..],
        (true, true) => &RECIPE_FILES[..2],
    }
}

pub fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let enabled = module_enabled(CONFIG);
    let pre_end = enabled
        && fs::read_to_string(moddedmc_api::data_dir().join(CONFIG))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .is_some_and(|value| pre_end_recipe(&value));
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for file in disabled_recipe_files(enabled, pre_end) {
        resources.disable_pack_resource(registry, file)?;
    }
    if !enabled {
        return Ok(());
    }
    // EndRod defaults upward. The first released BooleanProperty value is true.
    let variants: Vec<_> = [1, 0, 2, 3, 4, 5]
        .into_iter()
        .flat_map(|index| {
            let (facing, x, y, _) = DIRECTIONS[index];
            [true, false].map(move |connected| {
                (
                    properties(facing, connected),
                    format!("minecraft:end_rod[facing={facing}]"),
                    if connected {
                        "quark:block/iron_rod_base"
                    } else {
                        "quark:block/iron_rod"
                    },
                    x,
                    y,
                )
            })
        })
        .collect();
    let states: Vec<_> = variants
        .iter()
        .map(|(properties, physical, model, x, y)| State {
            properties,
            physical,
            model,
            rotating_model: "",
            x: *x,
            y: *y,
            orientation: IDENTITY,
            shape: &[],
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Iron Rod",
            entity: "",
            item_model: "quark:item/iron_rod",
            states: &states,
        },
        Some(crate::place_block),
    )?;
    content.set_block_entityless(registry, ID)?;
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:glass",
            hardness: Some(5.0),
            map_color: Some("color_gray"),
        },
    )?;
    physics.set(registry, ID, 5.0, 10.0, false, "minecraft:iron_block")?;
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (properties, _, _, _, _) in &variants {
        let selector = format!("{ID}[{properties}]");
        light.set_emission(registry, &selector, 0)?;
        physics.set_state_predicates(
            registry,
            &selector,
            StatePredicates {
                solid: Some(true),
                ..StatePredicates::default()
            },
        )?;
    }
    Ok(())
}

pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    let states = state_ids(*CONTENT.get()?);
    if states[1][0] != Some(args.state) {
        return None;
    }
    let facing = usize::from(args.face);
    let (_, _, _, [x, y, z]) = *DIRECTIONS.get(facing)?;
    let backing = Pos {
        x: args.position.x - x,
        y: args.position.y - y,
        z: args.position.z - z,
    };
    let mut state = [UNLOADED_STATE];
    let stacked =
        args.world.read(&[backing], &mut state) && states[facing].contains(&Some(state[0]));
    states[if stacked { facing ^ 1 } else { facing }][0]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn iron_rod_config_excludes_the_other_recipe_and_advancement() {
        assert_eq!(disabled_recipe_files(true, false), &RECIPE_FILES[2..]);
        assert_eq!(disabled_recipe_files(true, true), &RECIPE_FILES[..2]);
        assert_eq!(disabled_recipe_files(false, false), &RECIPE_FILES);
        assert_eq!(disabled_recipe_files(false, true), &RECIPE_FILES);
    }

    #[test]
    fn pre_end_recipe_requires_an_explicit_boolean_true() {
        assert!(pre_end_recipe(&json!({"usePreEndRecipe": true})));
        for value in [
            json!({}),
            json!({"usePreEndRecipe": false}),
            json!({"usePreEndRecipe": "true"}),
            json!({"usePreEndRecipe": 1}),
            json!(null),
        ] {
            assert!(!pre_end_recipe(&value));
        }
    }

    #[test]
    fn both_packaged_recipe_pairs_retain_the_released_ingredients_and_unlocks() {
        let default: Value = serde_json::from_str(include_str!(
            "../resources/data/quark/recipe/automation/crafting/iron_rod.json"
        ))
        .unwrap();
        let pre_end: Value = serde_json::from_str(include_str!(
            "../resources/data/quark/recipe/automation/crafting/iron_rod_pre_end.json"
        ))
        .unwrap();
        assert_eq!(default["pattern"], json!(["I", "I", "R"]));
        assert_eq!(pre_end["pattern"], json!(["I", "I", "I"]));
        for recipe in [&default, &pre_end] {
            assert_eq!(recipe["type"], "minecraft:crafting_shaped");
            assert_eq!(recipe["key"]["I"]["tag"], "c:ingots/iron");
            assert_eq!(recipe["result"], json!({"id": ID, "count": 1}));
        }
        assert_eq!(default["key"]["R"]["item"], "minecraft:end_rod");
        assert!(pre_end["key"].get("R").is_none());

        let default_advance: Value = serde_json::from_str(include_str!(
            "../resources/data/quark/advancement/recipes/redstone/automation/crafting/iron_rod.json"
        ))
        .unwrap();
        let pre_end_advance: Value = serde_json::from_str(include_str!(
            "../resources/data/quark/advancement/recipes/redstone/automation/crafting/iron_rod_pre_end.json"
        ))
        .unwrap();
        for (advancement, recipe) in [
            (default_advance, "quark:automation/crafting/iron_rod"),
            (
                pre_end_advance,
                "quark:automation/crafting/iron_rod_pre_end",
            ),
        ] {
            assert_eq!(advancement["rewards"]["recipes"], json!([recipe]));
            assert_eq!(
                advancement["criteria"]["has_the_recipe"]["conditions"]["recipe"],
                recipe
            );
        }
    }
}
