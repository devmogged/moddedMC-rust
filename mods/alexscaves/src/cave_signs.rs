use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    block_entity_presentation::{self, Presentation},
    block_physics::BlockPhysics,
    content::{Block, Content, ContentEvent, World},
};

use crate::{
    CONTENT,
    galena::{Variant, whole_block},
};

const WOODS: [(&str, &str, &str, &str); 2] = [
    ("pewen", "Pewen", "wood", "minecraft:cherry_planks"),
    (
        "thornwood",
        "Thornwood",
        "color_gray",
        "minecraft:oak_planks",
    ),
];
const FORMS: [&str; 4] = ["sign", "wall_sign", "hanging_sign", "wall_hanging_sign"];
static PRESENTATION: OnceLock<Presentation> = OnceLock::new();
static APPEARANCES: OnceLock<HashMap<u32, String>> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_sign_pairs()?;
    let _ = PRESENTATION.set(block_entity_presentation::require()?);
    Ok(())
}

fn properties(form: usize) -> Vec<String> {
    let shapes: Vec<_> = match form {
        0 => (0..16)
            .map(|rotation| format!("rotation={rotation}"))
            .collect(),
        2 => (0..16)
            .flat_map(|rotation| {
                [false, true]
                    .map(move |attached| format!("attached={attached},rotation={rotation}"))
            })
            .collect(),
        _ => ["north", "east", "south", "west"]
            .map(|face| format!("facing={face}"))
            .into(),
    };
    shapes
        .into_iter()
        .flat_map(|shape| [false, true].map(move |wet| format!("{shape},waterlogged={wet}")))
        .collect()
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (wood, name, color, sound) in WOODS {
        for (index, form) in FORMS.into_iter().enumerate() {
            let id = format!("alexscaves:{wood}_{form}");
            let base = FORMS[index & !1];
            let wall = index % 2 != 0;
            let hanging = index >= 2;
            let primary = format!("alexscaves:{wood}_{base}");
            let template = format!("minecraft:spruce_{form}");
            let label = if hanging { "Hanging Sign" } else { "Sign" };
            let label = if wall {
                format!("{name} Wall {label}")
            } else {
                format!("{name} {label}")
            };
            let states = properties(index)
                .into_iter()
                .map(|props| {
                    Variant {
                        model: "minecraft:block/spruce_sign_rot_0".to_owned(),
                        ..whole_block(form, &format!("{template}[{props}]"))
                    }
                    .with_properties(props)
                })
                .collect::<Vec<_>>();
            let states = states.iter().map(Variant::state).collect::<Vec<_>>();
            content.add_block(
                registry,
                &Block {
                    id: &id,
                    display_name: &label,
                    entity: if hanging {
                        "minecraft:hanging_sign"
                    } else {
                        "minecraft:sign"
                    },
                    item_model: &format!("alexscaves:item/{wood}_{base}"),
                    states: &states,
                },
                None,
            )?;
            content.set_block_material(
                registry,
                &id,
                &moddedmc_api::content::BlockMaterial {
                    template: &template,
                    hardness: None,
                    map_color: Some(color),
                },
            )?;
            physics.set(registry, &id, 1.0, 1.0, false, sound)?;
            if wall {
                content.set_block_itemless(registry, &id, Some(&primary))?;
                content.set_sign_pair(registry, &primary, &id)?;
            }
        }
    }
    Ok(())
}

fn appearances(content: Content) -> HashMap<u32, String> {
    let mut result = HashMap::new();
    for (wood, ..) in WOODS {
        for (index, form) in FORMS.into_iter().enumerate() {
            let hanging = index >= 2;
            let folder = if hanging { "hanging" } else { "standing" };
            let editor = if hanging {
                format!("alexscaves:textures/gui/hanging_signs/{wood}.png")
            } else {
                format!("alexscaves:textures/entity/signs/{wood}.png")
            };
            let appearance = serde_json::json!({
                "sign": {
                    "sprite": format!("alexscaves:block/sign/{folder}/{wood}"),
                    "editor": editor,
                    "text_brightness": 0.4,
                }
            })
            .to_string();
            for props in properties(index) {
                if let Some(state) = content.state(&format!("alexscaves:{wood}_{form}[{props}]")) {
                    result.insert(state, appearance.clone());
                }
            }
        }
    }
    result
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
        if !matches!(
            event.reason,
            abi::LOADED | abi::STATE_CHANGED | abi::MOVED_STATE_CHANGED
        ) {
            continue;
        }
        let Some(appearance) = appearances.get(&event.state) else {
            continue;
        };
        let mut live = [abi::UNLOADED_STATE];
        world.read(&[event.position], &mut live);
        if live[0] == event.state {
            presentation.publish(world, event.position, 64, appearance);
        }
    }
}
