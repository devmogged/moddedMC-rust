//! Native furnace variants from VariantFurnacesModule and SoulFurnaceBlock.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::UNLOADED_STATE,
    block_light,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, NeighborShape, Placement, State, World},
    resources, tags,
};

use crate::{CONTENT, IDENTITY, module_enabled};

const BLACKSTONE: &str = "quark:blackstone_furnace";
const DEEPSLATE: &str = "quark:deepslate_furnace";
const SOUL_FIRE_BASE: &str = "minecraft:soul_fire_base_blocks";
const FACING: [(&str, i16); 4] = [("north", 0), ("east", 90), ("south", 180), ("west", 270)];

static TAGS: OnceLock<tags::Tags> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TAGS.set(tags::require()?);
    Ok(())
}

fn direct_recipe_advancement(id: &str) -> Option<&'static str> {
    match id {
        BLACKSTONE => Some(
            "quark:advancement/recipes/misc/building/crafting/furnaces/blackstone_furnace.json",
        ),
        DEEPSLATE => Some(
            "quark:advancement/recipes/misc/building/crafting/furnaces/deepslate_furnace.json",
        ),
        _ => None,
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let enabled = module_enabled("variant-furnaces.json");
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, label, material, hardness) in [
        (DEEPSLATE, "Deepslate Furnace", "minecraft:deepslate", 3.0),
        (
            BLACKSTONE,
            "Blackstone Furnace",
            "minecraft:blackstone",
            1.5,
        ),
    ] {
        if !enabled {
            resources.disable_pack_item(reg, id)?;
            let advancement =
                direct_recipe_advancement(id).ok_or(RegistrationError::InvalidDefinition)?;
            resources.disable_pack_resource(reg, advancement)?;
            continue;
        }
        let (_, path) = id
            .split_once(':')
            .ok_or(RegistrationError::InvalidDefinition)?;
        let soul_values: &[bool] = if id == BLACKSTONE {
            &[false, true]
        } else {
            &[false]
        };
        let mut variants = Vec::with_capacity(FACING.len() * 2 * soul_values.len());
        for (facing, rotation) in FACING {
            for lit in [false, true] {
                for &soul in soul_values {
                    let props = format!("facing={facing},lit={lit}");
                    let physical = format!("minecraft:furnace[{props}]");
                    let properties = if id == BLACKSTONE {
                        format!("{props},soul={soul}")
                    } else {
                        props
                    };
                    let model_suffix = match (lit, soul) {
                        (false, _) => "",
                        (true, false) => "_on",
                        (true, true) => "_on_soul",
                    };
                    variants.push((
                        properties,
                        physical,
                        format!("quark:block/{path}{model_suffix}"),
                        rotation,
                    ));
                }
            }
        }
        let states: Vec<_> = variants
            .iter()
            .map(|(properties, physical, model, rotation)| State {
                properties,
                physical,
                model,
                rotating_model: "",
                x: 0,
                y: *rotation,
                orientation: IDENTITY,
                shape: &[],
            })
            .collect();
        content.add_block(
            reg,
            &Block {
                id,
                display_name: label,
                entity: "minecraft:furnace",
                item_model: &format!("quark:item/{path}"),
                states: &states,
            },
            Some(crate::place_block),
        )?;
        content.set_block_material(
            reg,
            id,
            &BlockMaterial {
                template: material,
                hardness: None,
                map_color: None,
            },
        )?;
        physics.set(reg, id, hardness, 6.0, true, material)?;
        for (properties, _, _, _) in &variants {
            if properties.split(',').any(|prop| prop == "lit=true") {
                light.set_emission(reg, &format!("{id}[{properties}]"), 13)?;
            }
        }
    }
    Ok(())
}

fn soul_floor(world: World<'_>, pos: Pos) -> bool {
    let (Some(content), Some(tags)) = (CONTENT.get(), TAGS.get()) else {
        return false;
    };
    let mut state = [UNLOADED_STATE];
    world.read(
        &[Pos {
            y: pos.y - 1,
            ..pos
        }],
        &mut state,
    ) && content.describe_state(state[0]).is_some_and(|desc| {
        let name = desc.split('[').next().unwrap_or(&desc);
        tags.contains("block", SOUL_FIRE_BASE, name)
    })
}

pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    let desc = content.describe_state(args.state)?;
    let id = desc.split_once('[')?.0;
    if !matches!(id, BLACKSTONE | DEEPSLATE) {
        return None;
    }
    let facing = ["north", "east", "south", "west"]
        [((args.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize];
    if id == BLACKSTONE {
        content.state(&format!(
            "{id}[facing={facing},lit=false,soul={}]",
            soul_floor(args.world, args.position)
        ))
    } else {
        content.state(&format!("{id}[facing={facing},lit=false]"))
    }
}

pub(crate) fn neighbor_shape(args: &NeighborShape<'_>) -> Option<u32> {
    if args.direction != 0 {
        return None;
    }
    let content = CONTENT.get()?;
    let state = content.describe_state(args.state)?;
    if !state.starts_with("quark:blackstone_furnace[") {
        return None;
    }
    let next = format!("soul={}", soul_floor(args.world, args.position));
    let current = if next == "soul=true" {
        "soul=false"
    } else {
        "soul=true"
    };
    content.state(&state.replace(current, &next))
}

#[cfg(test)]
mod resource_tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn only_the_two_direct_furnace_advancements_follow_the_variant_module() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/data/quark");
        for (id, path) in [
            (BLACKSTONE, "blackstone_furnace"),
            (DEEPSLATE, "deepslate_furnace"),
        ] {
            let advancement = direct_recipe_advancement(id).unwrap();
            let path = format!("building/crafting/furnaces/{path}");
            assert_eq!(
                advancement,
                format!("quark:advancement/recipes/misc/{path}.json")
            );
            let resource = root.join(advancement.strip_prefix("quark:").unwrap());
            let raw = std::fs::read_to_string(resource).unwrap();
            let data: Value = serde_json::from_str(&raw).unwrap();
            let recipe = format!("quark:{path}");
            let conditions = json!([{"type": "zeta:flag", "flag": "variant_furnaces"}]);
            assert_eq!(data["neoforge:conditions"], conditions);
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

            let raw = std::fs::read_to_string(root.join(format!("recipe/{path}.json"))).unwrap();
            let recipe_data: Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(recipe_data["neoforge:conditions"], conditions);
            assert_eq!(recipe_data["result"]["id"], json!(id));
        }
        for other in [
            "minecraft:furnace",
            "quark:blackstone_minecarft_tweaked",
            "quark:deepslate_minecarft_tweaked",
        ] {
            assert_eq!(direct_recipe_advancement(other), None);
        }
    }
}
