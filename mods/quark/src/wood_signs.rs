//! The four native sign forms from each released Quark WoodSetHandler set.
use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    block_entity_presentation::{self, Presentation},
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, ContentEvent, State, World},
    items, resources,
};

use crate::{CONTENT, IDENTITY, module_enabled};

const WOODS: [(&str, &str, &str, &str); 3] = [
    ("ancient", "Ashen", "ancient-wood.json", "terracotta_white"),
    ("azalea", "Azalea", "azalea-wood.json", "color_light_green"),
    ("blossom", "Trumpet", "blossom-trees.json", "color_red"),
];

const FORMS: [&str; 4] = ["sign", "wall_sign", "hanging_sign", "wall_hanging_sign"];

static PRESENTATION: OnceLock<Presentation> = OnceLock::new();
static APPEARANCES: OnceLock<HashMap<u32, String>> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_sign_pairs()?;
    let _ = PRESENTATION.set(block_entity_presentation::require()?);
    Ok(())
}

fn properties(form: &str) -> Vec<String> {
    let base: Vec<String> = match form {
        "sign" => (0..16)
            .map(|rotation| format!("rotation={rotation}"))
            .collect(),
        "hanging_sign" => (0..16)
            .flat_map(|rotation| {
                [false, true]
                    .map(move |attached| format!("rotation={rotation},attached={attached}"))
            })
            .collect(),
        _ => ["north", "east", "south", "west"]
            .map(|facing| format!("facing={facing}"))
            .into(),
    };
    base.into_iter()
        .flat_map(|base| [false, true].map(move |wet| format!("{base},waterlogged={wet}")))
        .collect()
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (wood, label, module, color) in WOODS {
        let enabled = module_enabled(module);
        for form in FORMS {
            let wall = form.starts_with("wall_");
            let primary_form = form.strip_prefix("wall_").unwrap_or(form);
            let hanging = primary_form == "hanging_sign";
            let id = format!("quark:{wood}_{form}");
            if !enabled {
                if !wall {
                    resources.disable_pack_item(reg, &id)?;
                }
                continue;
            }
            let primary = format!("quark:{wood}_{primary_form}");
            let item_model = format!("quark:item/{wood}_{primary_form}");
            let template = format!("minecraft:spruce_{form}");
            let props = properties(form);
            let physical: Vec<_> = props
                .iter()
                .map(|prop| format!("{template}[{prop}]"))
                .collect();
            let states: Vec<_> = props
                .iter()
                .zip(&physical)
                .map(|(properties, physical)| State {
                    properties,
                    physical,
                    model: "minecraft:block/spruce_sign_rot_0",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: IDENTITY,
                    shape: &[],
                })
                .collect();
            let title = if hanging { "Hanging Sign" } else { "Sign" };
            content.add_block(
                reg,
                &Block {
                    id: &id,
                    display_name: &format!("{label} {title}"),
                    entity: if hanging {
                        "minecraft:hanging_sign"
                    } else {
                        "minecraft:sign"
                    },
                    item_model: &item_model,
                    states: &states,
                },
                None,
            )?;
            content.set_block_material(
                reg,
                &id,
                &BlockMaterial {
                    template: &template,
                    hardness: None,
                    map_color: Some(color),
                },
            )?;
            physics.set(reg, &id, 1.0, 1.0, false, "minecraft:oak_planks")?;
            if wall {
                content.set_block_itemless(reg, &id, Some(&primary))?;
                content.set_sign_pair(reg, &primary, &id)?;
            } else {
                let burn_time: i32 = if hanging { 800 } else { 200 };
                let stack = fastnbt::to_bytes(&fastnbt::nbt!({
                    "id": "minecraft:paper",
                    "components": {
                        "minecraft:max_stack_size": 16i32,
                        "minecraft:cooking_fuel": {"burn_time": burn_time}
                    }
                }))
                .map_err(|_| RegistrationError::InvalidDefinition)?;
                defaults.set(reg, &id, &stack)?;
            }
        }
    }
    Ok(())
}

fn appearances(content: Content) -> HashMap<u32, String> {
    let mut values = HashMap::new();
    for (wood, _, module, _) in WOODS {
        if !module_enabled(module) {
            continue;
        }
        for form in FORMS {
            let hanging = form.contains("hanging");
            let texture = if hanging { "hanging" } else { "standing" };
            let editor = if hanging {
                format!("quark:textures/gui/hanging_signs/{wood}.png")
            } else {
                format!("quark:textures/entity/signs/{wood}.png")
            };
            let appearance = serde_json::json!({"sign": {
                "sprite": format!("quark:block/moddedmc/signs/{texture}/{wood}"),
                "editor": editor,
                "text_brightness": 0.4,
            }})
            .to_string();
            for props in properties(form) {
                if let Some(state) = content.state(&format!("quark:{wood}_{form}[{props}]")) {
                    values.insert(state, appearance.clone());
                }
            }
        }
    }
    values
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let (Some(&content), Some(&presentation)) = (CONTENT.get(), PRESENTATION.get()) else {
        return;
    };
    let appearances = APPEARANCES.get_or_init(|| appearances(content));
    for event in events {
        if matches!(
            event.reason,
            abi::LOADED | abi::STATE_CHANGED | abi::MOVED_STATE_CHANGED
        ) && let Some(appearance) = appearances.get(&event.state)
        {
            let mut current = [0];
            if world.read(&[event.position], &mut current) && current[0] == event.state {
                presentation.publish(world, event.position, 64, appearance);
            }
        }
    }
}
