//! Banner pattern items from Alex's Mobs 1.22.9.
use super::MobNbt;
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};

const PATTERNS: &[(&str, &str, &str, &str)] = &[
    (
        "alexsmobs:banner_pattern_bear",
        "Bear Banner Pattern",
        "#alexsmobs:pattern_for_bear",
        "minecraft:item/flower_banner_pattern",
    ),
    (
        "alexsmobs:banner_pattern_australia_0",
        "Banner Pattern (Star Cross)",
        "#alexsmobs:pattern_for_australia_0",
        "minecraft:item/creeper_banner_pattern",
    ),
    (
        "alexsmobs:banner_pattern_australia_1",
        "Banner Pattern (Union Jack Ensign)",
        "#alexsmobs:pattern_for_australia_1",
        "minecraft:item/creeper_banner_pattern",
    ),
    (
        "alexsmobs:banner_pattern_brazil",
        "Banner Pattern (Brazil)",
        "#alexsmobs:pattern_for_brazil",
        "minecraft:item/creeper_banner_pattern",
    ),
    (
        "alexsmobs:banner_pattern_new_mexico",
        "Banner Pattern (Sun Symbol)",
        "#alexsmobs:pattern_for_new_mexico",
        "minecraft:item/creeper_banner_pattern",
    ),
];

fn defaults(tag: &str) -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(MobNbt::from([
                ("minecraft:max_stack_size".into(), Value::Int(1)),
                (
                    "minecraft:provides_banner_patterns".into(),
                    Value::String(tag.into()),
                ),
            ])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(id, display_name, tag, model) in PATTERNS {
        items.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
            &defaults(tag)?,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pattern_items_match_release_data() {
        let cases = [
            (
                "alexsmobs:bear_fur",
                "alexsmobs:bear",
                include_str!("../resources/data/alexsmobs/recipe/banner_pattern_bear.json"),
                include_str!(
                    "../resources/data/alexsmobs/tags/banner_pattern/pattern_for_bear.json"
                ),
                include_str!("../resources/data/alexsmobs/banner_pattern/bear.json"),
            ),
            (
                "alexsmobs:kangaroo_hide",
                "alexsmobs:australia_0",
                include_str!("../resources/data/alexsmobs/recipe/banner_pattern_australia_0.json"),
                include_str!(
                    "../resources/data/alexsmobs/tags/banner_pattern/pattern_for_australia_0.json"
                ),
                include_str!("../resources/data/alexsmobs/banner_pattern/australia_0.json"),
            ),
            (
                "alexsmobs:emu_feather",
                "alexsmobs:australia_1",
                include_str!("../resources/data/alexsmobs/recipe/banner_pattern_australia_1.json"),
                include_str!(
                    "../resources/data/alexsmobs/tags/banner_pattern/pattern_for_australia_1.json"
                ),
                include_str!("../resources/data/alexsmobs/banner_pattern/australia_1.json"),
            ),
            (
                "alexsmobs:shed_snake_skin",
                "alexsmobs:brazil",
                include_str!("../resources/data/alexsmobs/recipe/banner_pattern_brazil.json"),
                include_str!(
                    "../resources/data/alexsmobs/tags/banner_pattern/pattern_for_brazil.json"
                ),
                include_str!("../resources/data/alexsmobs/banner_pattern/brazil.json"),
            ),
            (
                "alexsmobs:tarantula_hawk_wing_fragment",
                "alexsmobs:new_mexico",
                include_str!("../resources/data/alexsmobs/recipe/banner_pattern_new_mexico.json"),
                include_str!(
                    "../resources/data/alexsmobs/tags/banner_pattern/pattern_for_new_mexico.json"
                ),
                include_str!("../resources/data/alexsmobs/banner_pattern/new_mexico.json"),
            ),
        ];
        assert_eq!(PATTERNS.len(), cases.len());
        let loom: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/minecraft/tags/item/loom_patterns.json"
        ))
        .unwrap();
        assert_eq!(loom["replace"], false);
        assert_eq!(
            loom["values"],
            serde_json::json!(PATTERNS.iter().map(|entry| entry.0).collect::<Vec<_>>())
        );
        for (&(id, _, tag, _), (ingredient, pattern, recipe, tag_data, definition)) in
            PATTERNS.iter().zip(cases)
        {
            let nbt: MobNbt = fastnbt::from_bytes(&defaults(tag).unwrap()).unwrap();
            let Value::Compound(components) = &nbt["components"] else {
                panic!("missing components")
            };
            assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
            assert_eq!(
                components["minecraft:provides_banner_patterns"],
                Value::String(tag.into())
            );
            let recipe: serde_json::Value = serde_json::from_str(recipe).unwrap();
            assert_eq!(recipe["type"], "minecraft:crafting_shapeless");
            assert_eq!(
                recipe["ingredients"],
                serde_json::json!([{"item":"minecraft:paper"}, {"item":ingredient}])
            );
            assert_eq!(recipe["result"], serde_json::json!({"id":id,"count":1}));
            let tag_data: serde_json::Value = serde_json::from_str(tag_data).unwrap();
            assert_eq!(tag_data["replace"], false);
            assert_eq!(tag_data["values"], serde_json::json!([pattern]));
            assert_eq!(
                tag,
                format!(
                    "#alexsmobs:pattern_for_{}",
                    pattern.split_once(':').unwrap().1
                )
            );
            let definition: serde_json::Value = serde_json::from_str(definition).unwrap();
            assert_eq!(definition["asset_id"], pattern);
            assert_eq!(
                definition["translation_key"],
                format!("block.minecraft.banner.{}", pattern.replace(':', "."))
            );
        }
    }
}
