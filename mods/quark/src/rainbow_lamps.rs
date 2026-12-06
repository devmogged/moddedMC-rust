//! RainbowLampsModule's nine redstone-controlled glass lamps.
use std::fs;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_light,
    block_physics::{BlockPhysics, StatePredicates},
    content::{Block, BlockMaterial, Content, State},
    resources,
};

use crate::{IDENTITY, corundum, module_enabled};

pub(crate) fn require(content: Content, physics: BlockPhysics) -> Result<(), InterfaceUnavailable> {
    content.require_beacon_color()?;
    content.require_glass_render()?;
    physics.require_state_predicates()?;
    resources::require()?.require_pack_resource_filter()
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let file = moddedmc_api::data_dir().join("rainbow-lamps.json");
    let config = fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let flag = |key: &str| config.as_ref().and_then(|value| value.get(key));
    let enabled = flag("enabled")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    let level = flag("lightLevel")
        .and_then(serde_json::Value::as_u64)
        .and_then(|value| u8::try_from(value).ok())
        .filter(|&value| value <= 15)
        .unwrap_or(15);
    let corundum_name = module_enabled("corundum.json")
        && flag("useCorundum")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
    let material_name = if corundum_name { "Corundum" } else { "Crystal" };
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (color, name, rgb, map_color) in corundum::COLORS {
        // The 4.1-489 fallback recipe and its advancement use the same misspelled ID.
        for (theme, available) in [("corundum", corundum_name), ("crsytal", !corundum_name)] {
            if !enabled || !available {
                let file = format!("building/crafting/lamps/{color}_{theme}_lamp.json");
                resources.disable_pack_resource(reg, &format!("quark:recipe/{file}"))?;
                resources.disable_pack_resource(
                    reg,
                    &format!("quark:advancement/recipes/redstone/{file}"),
                )?;
            }
        }
        if !enabled {
            continue;
        }
        let path = format!("{color}_crystal_lamp");
        let id = format!("quark:{path}");
        let model = format!("quark:block/{path}");
        let model_on = format!("{model}_on");
        let item_model = format!("quark:item/{path}");
        let states = [false, true].map(|lit| {
            let (properties, physical, model) = if lit {
                ("lit=true", "minecraft:redstone_lamp[lit=true]", &model_on)
            } else {
                ("lit=false", "minecraft:redstone_lamp[lit=false]", &model)
            };
            State {
                properties,
                physical,
                model,
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: IDENTITY,
                shape: &[],
            }
        });
        content.add_block(
            reg,
            &Block {
                id: &id,
                display_name: &format!("{name} {material_name} Lamp"),
                entity: "",
                item_model: &item_model,
                states: &states,
            },
            None,
        )?;
        content.set_block_entityless(reg, &id)?;
        content.set_block_material(
            reg,
            &id,
            &BlockMaterial {
                template: "minecraft:glass",
                hardness: Some(0.3),
                map_color: Some(map_color),
            },
        )?;
        physics.set(reg, &id, 0.3, 0.0, false, "minecraft:amethyst_block")?;
        for (lit, emission) in [(false, 0), (true, level)] {
            let state = format!("{id}[lit={lit}]");
            physics.set_state_predicates(
                reg,
                &state,
                StatePredicates {
                    opacity: Some(0),
                    solid: Some(false),
                    conductor: Some(false),
                    solid_render: Some(false),
                    can_occlude: Some(false),
                    ..StatePredicates::default()
                },
            )?;
            light.set_emission(reg, &state, emission)?;
        }
        content.set_beacon_color(reg, &format!("{id}[lit=true]"), rgb)?;
        content.set_glass_render(reg, &id, true)?;
    }
    Ok(())
}
