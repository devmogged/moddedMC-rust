//! LeafCarpetModule carpets made from vanilla and Quark leaves.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::CollisionBox,
    block_fire,
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Block, BlockMaterial, Content, State, World},
    items, resources,
};

use crate::{CONTENT, IDENTITY, foliage, module_enabled};

const FIXED: u8 = 0;
const FOLIAGE: u8 = 2;
const DEFAULT_FOLIAGE: u32 = 0x48_B5_18;
pub(crate) type Tint = (u8, u32);

// World and item colors come from the 1.21.1 BlockColors and ItemColors registrations.
pub(crate) const VANILLA_CARPETS: [(&str, &str, Option<Tint>); 10] = [
    ("oak", "Oak", Some((FOLIAGE, DEFAULT_FOLIAGE))),
    ("spruce", "Spruce", Some((FIXED, 0x61_99_61))),
    ("birch", "Birch", Some((FIXED, 0x80_A7_55))),
    ("jungle", "Jungle", Some((FOLIAGE, DEFAULT_FOLIAGE))),
    ("acacia", "Acacia", Some((FOLIAGE, DEFAULT_FOLIAGE))),
    ("dark_oak", "Dark Oak", Some((FOLIAGE, DEFAULT_FOLIAGE))),
    ("mangrove", "Mangrove", Some((FOLIAGE, 0x92_C6_48))),
    ("cherry", "Cherry", None),
    ("azalea", "Azalea", None),
    ("flowering_azalea", "Flowering Azalea", None),
];

const AIR: [&str; 3] = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"];
const OUTLINE: [CollisionBox; 1] = [CollisionBox {
    min: [0.0, 0.0, 0.0],
    max: [1.0, 1.0 / 16.0, 1.0],
}];

struct States {
    carpets: Vec<u32>,
    air: [Option<u32>; AIR.len()],
}

static STATES: OnceLock<States> = OnceLock::new();

pub(crate) fn require(content: Content, physics: BlockPhysics) -> Result<(), InterfaceUnavailable> {
    content.require_can_survive()?;
    content.require_state_shapes()?;
    content.require_model_tint()?;
    physics.require_state_predicates()
}

fn ignore_overlap(config: &serde_json::Value) -> bool {
    config
        .get("ignoreAntiOverlap")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

// Preserve the native manifest-discovery policy, including an unavailable
// presence prefix. The explicit release option only bypasses this veto.
fn leaf_variants_enabled(
    enabled: bool,
    ignore_overlap: bool,
    mut present: impl FnMut(&str) -> Option<bool>,
) -> bool {
    enabled
        && (ignore_overlap
            || !["woodworks", "immersive_weathering"]
                .into_iter()
                .any(|id| present(id) == Some(true)))
}

fn vanilla_advancement_resource(wood: &str) -> String {
    format!(
        "quark:advancement/recipes/building_blocks/building/crafting/leafcarpet/{wood}_leaf_carpet.json"
    )
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let module = module_enabled("leaf-carpets.json");
    let ignore = module
        && std::fs::read_to_string(moddedmc_api::data_dir().join("leaf-carpets.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .is_some_and(|config| ignore_overlap(&config));
    let enabled = leaf_variants_enabled(module, ignore, |id| resources.packaged_mod_present(id));
    for (wood, _, _) in VANILLA_CARPETS {
        if !enabled {
            resources.disable_pack_item(registry, &format!("quark:{wood}_leaf_carpet"))?;
            // Item exclusion filters recipes, but not their recipe-book advancements.
            resources.disable_pack_resource(registry, &vanilla_advancement_resource(wood))?;
        }
    }
    for tree in &foliage::TREES {
        if !enabled || !module_enabled(tree.module) {
            resources.disable_pack_item(registry, &format!("quark:{}_leaf_carpet", tree.path))?;
        }
    }
    if !enabled {
        return Ok(());
    }
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let compost =
        items::require_compostability().map_err(|_| RegistrationError::InvalidDefinition)?;
    let vanilla = VANILLA_CARPETS
        .into_iter()
        .map(|(wood, display, tint)| (wood, display, tint, None));
    let quark =
        foliage::enabled().map(|tree| (tree.path, tree.display, None, Some(tree.map_color)));
    for (wood, display, tint, map_color) in vanilla.chain(quark) {
        let id = format!("quark:{wood}_leaf_carpet");
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: &format!("{display} Leaf Carpet"),
                entity: "",
                item_model: &format!("quark:item/{wood}_leaf_carpet"),
                states: &[State {
                    properties: "",
                    physical: "minecraft:short_grass",
                    model: &format!("quark:block/{wood}_leaf_carpet"),
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: IDENTITY,
                    shape: &[],
                }],
            },
            None,
        )?;
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: &format!(
                    "minecraft:{}_leaves",
                    if map_color.is_some() { "oak" } else { wood }
                ),
                hardness: Some(0.0),
                map_color,
            },
        )?;
        content.set_state_shapes(registry, &id, &[], &OUTLINE, None)?;
        physics.set(registry, &id, 0.0, 0.0, false, "minecraft:grass_block")?;
        physics.set_state_predicates(
            registry,
            &id,
            StatePredicates {
                piston: Some(PistonReaction::Normal),
                ..StatePredicates::default()
            },
        )?;
        fire.set(registry, &id, 5, 20, true, false)?;
        compost.register(registry, &id, 0.2)?;
        if let Some((kind, rgb)) = tint {
            content.set_model_tint(registry, &id, 0, kind, rgb, rgb)?;
        }
    }
    Ok(())
}

pub(crate) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> bool {
    let Some(content) = CONTENT.get() else {
        return true;
    };
    let states = STATES.get_or_init(|| States {
        carpets: VANILLA_CARPETS
            .into_iter()
            .map(|(wood, _, _)| wood)
            .chain(foliage::TREES.iter().map(|tree| tree.path))
            .filter_map(|wood| content.state(&format!("quark:{wood}_leaf_carpet")))
            .collect(),
        air: AIR.map(|id| content.state(id)),
    });
    if !states.carpets.contains(&state) {
        return true;
    }
    crate::release_support::LEAF_CARPET
        .check(world, pos, 0, |below| states.air.contains(&Some(below)))
        == Some(true)
}

#[cfg(test)]
mod overlap_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn vanilla_advancement_exclusions_match_released_recipe_resources() {
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
            "resources/data/quark/advancement/recipes/building_blocks/building/crafting/leafcarpet",
        );
        let expected = [
            "acacia",
            "azalea",
            "birch",
            "cherry",
            "dark_oak",
            "flowering_azalea",
            "jungle",
            "mangrove",
            "oak",
            "spruce",
        ];
        let mut registered: Vec<_> = VANILLA_CARPETS.map(|(wood, _, _)| wood).to_vec();
        registered.sort_unstable();
        assert_eq!(registered, expected);

        let mut files: Vec<_> = std::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort_unstable();
        let expected_files = expected.map(|wood| format!("{wood}_leaf_carpet.json"));
        assert_eq!(files, expected_files);
        for wood in expected {
            let resource = vanilla_advancement_resource(wood);
            let recipe = format!("quark:building/crafting/leafcarpet/{wood}_leaf_carpet");
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("resources/data/quark")
                .join(resource.strip_prefix("quark:").unwrap());
            let data: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            assert_eq!(
                data["neoforge:conditions"],
                json!([{"type": "zeta:flag", "flag": "leaf_carpet"}])
            );
            assert_eq!(data["parent"], json!("minecraft:recipes/root"));
            assert_eq!(
                data["criteria"]["has_the_recipe"]["conditions"]["recipe"],
                json!(recipe)
            );
            assert_eq!(
                data["criteria"]["has_the_recipe"]["trigger"],
                json!("minecraft:recipe_unlocked")
            );
            assert_eq!(data["criteria"]["test"]["trigger"], json!("minecraft:tick"));
            assert_eq!(data["requirements"], json!([["has_the_recipe", "test"]]));
            assert_eq!(data["rewards"]["recipes"], json!([recipe]));
        }
    }

    #[test]
    fn only_the_explicit_boolean_override_is_enabled() {
        for config in [
            serde_json::Value::Null,
            json!({}),
            json!({"ignoreAntiOverlap": false}),
            json!({"ignoreAntiOverlap": null}),
            json!({"ignoreAntiOverlap": "true"}),
            json!({"ignoreAntiOverlap": 1}),
        ] {
            assert!(!ignore_overlap(&config));
        }
        assert!(ignore_overlap(&json!({"ignoreAntiOverlap": true})));
    }

    #[test]
    fn existing_discovered_overlap_and_unavailable_prefix_policy_is_preserved() {
        for discovered in ["woodworks", "immersive_weathering"] {
            assert!(!leaf_variants_enabled(true, false, |id| {
                Some(id == discovered)
            }));
        }
        let mut checked = Vec::new();
        assert!(leaf_variants_enabled(true, false, |id| {
            checked.push(id.to_owned());
            None
        }));
        assert_eq!(
            checked,
            ["woodworks", "immersive_weathering"].map(String::from)
        );
        assert!(leaf_variants_enabled(true, false, |_| Some(false)));
        assert!(leaf_variants_enabled(true, true, |_| {
            panic!("explicit override skips discovery")
        }));
        for ignore in [false, true] {
            assert!(!leaf_variants_enabled(false, ignore, |_| {
                panic!("disabled module skips discovery")
            }));
        }
    }
}
