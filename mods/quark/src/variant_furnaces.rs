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
