//! The exact existing Create cooking resources selected for ordinary carried processing.
//! The recipe data is owned by Create; this profile only admits those ten live
//! recipe IDs with the same structural result, time, and XP. It does not
//! install recipes, infer tags, or grant a package the right to other cargo.

use moddedmc_api::crafting::CookingKind;
use serde::Deserialize;
use std::sync::OnceLock;

pub(super) const RAW_ZINC: &str = "create:raw_zinc";
pub(super) const ZINC_INGOT: &str = "create:zinc_ingot";

struct Source {
    input: &'static str,
    output: &'static str,
    tag: Option<&'static str>,
    smelting: (&'static str, &'static str),
    blasting: (&'static str, &'static str),
}

// Source paths are the actual checked-in native recipe resources, not a
// second copy of their cooking parameters or a synthetic recipe catalogue.
// The explicitly selected original input matters even for the old tag recipe.
macro_rules! source {
    ($input:expr, $output:expr, $tag:expr, $name:literal) => {
        Source {
            input: $input,
            output: $output,
            tag: $tag,
            smelting: (
                concat!("create:smelting/", $name),
                include_str!(concat!(
                    "../../create/resources/data/create/recipe/smelting/",
                    $name,
                    ".json"
                )),
            ),
            blasting: (
                concat!("create:blasting/", $name),
                include_str!(concat!(
                    "../../create/resources/data/create/recipe/blasting/",
                    $name,
                    ".json"
                )),
            ),
        }
    };
}

const SOURCES: &[Source] = &[
    source!(RAW_ZINC, ZINC_INGOT, Some("c:raw_materials/zinc"), "zinc_ingot_from_raw_ore"),
    source!("create:crushed_raw_copper", "minecraft:copper_ingot", None, "copper_ingot_from_crushed"),
    source!("create:crushed_raw_gold", "minecraft:gold_ingot", None, "gold_ingot_from_crushed"),
    source!("create:crushed_raw_iron", "minecraft:iron_ingot", None, "iron_ingot_from_crushed"),
    source!("create:crushed_raw_zinc", ZINC_INGOT, None, "zinc_ingot_from_crushed"),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecipeData {
    #[serde(rename = "type")]
    recipe_type: String,
    category: String,
    cookingtime: u32,
    experience: f32,
    ingredient: Ingredient,
    result: ResultData,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ingredient {
    item: Option<String>,
    tag: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultData {
    id: String,
    count: u32,
}

pub(super) struct Profile {
    pub input: &'static str,
    pub output: &'static str,
    pub kind: CookingKind,
    pub id: &'static str,
    pub ticks: u32,
    pub experience: f32,
}

fn decode(source: &Source, kind: CookingKind, (id, text): (&'static str, &str)) -> Option<Profile> {
    let data: RecipeData = serde_json::from_str(text).ok()?;
    let expected_type = match kind {
        CookingKind::Smelting => "minecraft:smelting",
        CookingKind::Blasting => "minecraft:blasting",
        CookingKind::Smoking => return None,
    };
    let ingredient = if let Some(tag) = source.tag {
        data.ingredient.item.is_none() && data.ingredient.tag.as_deref() == Some(tag)
    } else {
        data.ingredient.tag.is_none()
            && data.ingredient.item.as_deref() == Some(source.input)
    };
    (ingredient
        && data.recipe_type == expected_type
        && data.category == "misc"
        && data.cookingtime > 0
        && data.experience.is_finite()
        && data.experience >= 0.0
        && data.result.id == source.output
        && data.result.count == 1)
        .then_some(Profile {
            input: source.input,
            output: source.output,
            kind,
            id,
            ticks: data.cookingtime,
            experience: data.experience,
        })
}

fn profiles() -> &'static [Profile] {
    static PROFILES: OnceLock<Vec<Profile>> = OnceLock::new();
    PROFILES.get_or_init(|| {
        SOURCES
            .iter()
            .flat_map(|source| [
                decode(source, CookingKind::Smelting, source.smelting),
                decode(source, CookingKind::Blasting, source.blasting),
            ])
            .flatten()
            .collect()
    })
}

pub(super) fn input_id(id: &str) -> Option<&'static str> {
    SOURCES.iter().find(|source| source.input == id).map(|source| source.input)
}

pub(super) fn for_kind(input: &str, kind: CookingKind) -> Option<&'static Profile> {
    profiles().iter().find(|profile| profile.input == input && profile.kind == kind)
}

pub(super) fn for_recipe(input: &str, id: &str) -> Option<&'static Profile> {
    profiles().iter().find(|profile| profile.input == input && profile.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_create_recipe_resources_are_exact_plain_inputs_and_outputs() -> Result<(), &'static str> {
        assert_eq!(profiles().len(), 10);
        for (input, output, xp) in [
            (RAW_ZINC, ZINC_INGOT, 0.7_f32),
            ("create:crushed_raw_copper", "minecraft:copper_ingot", 0.1_f32),
            ("create:crushed_raw_gold", "minecraft:gold_ingot", 0.1_f32),
            ("create:crushed_raw_iron", "minecraft:iron_ingot", 0.1_f32),
            ("create:crushed_raw_zinc", ZINC_INGOT, 0.1_f32),
        ] {
            assert_eq!(input_id(input), Some(input));
            for (kind, ticks) in [(CookingKind::Smelting, 200), (CookingKind::Blasting, 100)] {
                let profile = for_kind(input, kind).ok_or("missing selected recipe")?;
                assert_eq!(profile.input, input);
                assert_eq!(profile.output, output);
                assert_eq!(profile.ticks, ticks);
                assert_eq!(profile.experience.to_bits(), xp.to_bits());
                assert!(std::ptr::eq(for_recipe(input, profile.id).ok_or("same recipe")?, profile));
            }
            assert!(for_kind(input, CookingKind::Smoking).is_none());
        }
        assert!(input_id("create:crushed_raw_tin").is_none());
        assert!(input_id(ZINC_INGOT).is_none());
        Ok(())
    }

    #[test]
    fn selected_recipe_decoder_rejects_ambiguous_or_private_recipe_data() {
        let source = &SOURCES[1];
        let (id, text) = source.smelting;
        assert!(decode(source, CookingKind::Smelting, (id, text)).is_some());
        for malformed in [
            text.replace("create:crushed_raw_copper", "create:crushed_raw_tin"),
            text.replace("minecraft:copper_ingot", "minecraft:iron_ingot"),
            text.replace("\"count\": 1", "\"count\": 2"),
            text.replace("\"count\": 1", "\"count\": 1, \"components\": {}"),
            text.replace("\"item\":", "\"tag\":"),
        ] {
            // Only the checked-in static sources feed the actual profile;
            // the changed test image is borrowed for the same parser.
            assert!(decode(source, CookingKind::Smelting, (id, &malformed)).is_none());
        }
    }
}
