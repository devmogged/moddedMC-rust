//! Released WoodSetHandler controls and the two metal-button material variants.
use std::collections::BTreeMap;

use moddedmc_api::{
    RegistrationError, Registry, block_fire,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, Placement, State},
    resources,
};
use serde_json::Value;

use crate::{CONTENT, IDENTITY, module_enabled};

const WOODS: &[(&str, &str, &str, &str)] = &[
    ("ancient", "Ashen", "ancient-wood.json", "terracotta_white"),
    ("azalea", "Azalea", "azalea-wood.json", "color_light_green"),
    ("blossom", "Trumpet", "blossom-trees.json", "color_red"),
];

struct Control {
    path: String,
    name: String,
    template: &'static str,
    sound: &'static str,
    color: &'static str,
    enabled: bool,
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let models: BTreeMap<String, BTreeMap<String, Value>> =
        serde_json::from_str(include_str!("wood-controls.json"))
            .map_err(|_| RegistrationError::InvalidDefinition)?;
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let mut controls = Vec::with_capacity(9);
    for &(wood, label, module, color) in WOODS {
        let enabled = module_enabled(module);
        controls.push(Control {
            path: format!("{wood}_button"),
            name: format!("{label} Button"),
            template: "minecraft:oak_button",
            sound: "minecraft:oak_button",
            color: "none",
            enabled,
        });
        controls.push(Control {
            path: format!("{wood}_pressure_plate"),
            name: format!("{label} Pressure Plate"),
            template: "minecraft:oak_pressure_plate",
            sound: "minecraft:oak_pressure_plate",
            color,
            enabled,
        });
    }
    let metal = module_enabled("metal-buttons.json");
    let metal_options: Option<Value> =
        std::fs::read_to_string(moddedmc_api::data_dir().join("metal-buttons.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
    for (name, label, field) in [
        ("iron", "Iron", "enableIron"),
        ("gold", "Gold", "enableGold"),
    ] {
        let enabled = metal
            && metal_options
                .as_ref()
                .and_then(|config| config.get(field)?.as_bool())
                .unwrap_or(true);
        controls.push(Control {
            path: format!("{name}_button"),
            name: format!("{label} Button"),
            template: "minecraft:stone_button",
            sound: "minecraft:iron_block",
            color: "none",
            enabled,
        });
    }
    controls.push(Control {
        path: "obsidian_pressure_plate".into(),
        name: "Obsidian Pressure Plate".into(),
        template: "minecraft:stone_pressure_plate",
        sound: "minecraft:stone",
        color: "color_black",
        enabled: module_enabled("obsidian-plate.json"),
    });

    for control in controls {
        let Control {
            path,
            name,
            template,
            sound,
            color,
            enabled,
        } = control;
        let id = format!("quark:{path}");
        if !enabled {
            resources.disable_pack_item(reg, &id)?;
            continue;
        }
        let options = models
            .get(&path)
            .ok_or(RegistrationError::InvalidDefinition)?;
        let button = path.ends_with("_button");
        let prefer = if button {
            "face=wall,facing=north,powered=false"
        } else {
            "powered=false"
        };
        let mut selectors: Vec<_> = options.iter().collect();
        selectors.sort_by_key(|&(selector, _)| (selector != prefer, selector));
        let physics_states: Vec<_> = selectors
            .iter()
            .map(|(props, _)| format!("{template}[{props}]"))
            .collect();
        let states = selectors
            .iter()
            .zip(&physics_states)
            .map(|((properties, model), physical)| {
                let angle = |key: &str| {
                    model
                        .get(key)
                        .and_then(Value::as_i64)
                        .and_then(|angle| i16::try_from(angle).ok())
                        .unwrap_or_default()
                };
                Ok(State {
                    properties,
                    physical,
                    model: model["model"]
                        .as_str()
                        .ok_or(RegistrationError::InvalidDefinition)?,
                    rotating_model: "",
                    x: angle("x"),
                    y: angle("y"),
                    orientation: IDENTITY,
                    shape: &[],
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        content.add_block(
            reg,
            &Block {
                id: &id,
                display_name: &name,
                entity: "",
                item_model: &format!("quark:item/{path}"),
                states: &states,
            },
            button.then_some(crate::place_block),
        )?;
        content.set_block_entityless(reg, &id)?;
        content.set_block_material(
            reg,
            &id,
            &BlockMaterial {
                template,
                hardness: None,
                map_color: Some(color),
            },
        )?;
        let (hardness, resistance) = if path == "obsidian_pressure_plate" {
            (2.0, 1200.0)
        } else {
            (0.5, 0.5)
        };
        physics.set(reg, &id, hardness, resistance, false, sound)?;
        crate::metal_buttons::register(reg, &id)?;
        if template.starts_with("minecraft:oak_") {
            fire.set(reg, &id, 0, 0, true, false)?;
            crate::vertical_planks::wood_fuel(reg, &id, if button { 100 } else { 300 })?;
        }
    }
    Ok(())
}

pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    let description = content.describe_state(args.state)?;
    let (block, _) = description.split_once('[')?;
    if !block.ends_with("_button") {
        return None;
    }
    let (face, facing) = button_orientation(args.face, args.yaw)?;
    content.state(&format!(
        "{block}[face={face},facing={facing},powered=false]"
    ))
}

/// Placement.face points from the new block towards its supporting block,
/// whereas a button's facing points away from its support.
fn button_orientation(support: u8, yaw: f32) -> Option<(&'static str, &'static str)> {
    let look = ["south", "west", "north", "east"]
        [((yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize];
    Some(match support {
        0 => ("floor", look),
        1 => ("ceiling", look),
        2 => ("wall", "south"),
        3 => ("wall", "north"),
        4 => ("wall", "east"),
        5 => ("wall", "west"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::button_orientation;

    #[test]
    fn button_attachment_faces_away_from_support() {
        assert_eq!(button_orientation(0, 0.0), Some(("floor", "south")));
        assert_eq!(button_orientation(1, -45.0), Some(("ceiling", "south")));
        assert_eq!(button_orientation(2, 0.0), Some(("wall", "south")));
        assert_eq!(button_orientation(3, 0.0), Some(("wall", "north")));
        assert_eq!(button_orientation(4, 0.0), Some(("wall", "east")));
        assert_eq!(button_orientation(5, 0.0), Some(("wall", "west")));
        assert_eq!(button_orientation(6, 0.0), None);
    }
}
