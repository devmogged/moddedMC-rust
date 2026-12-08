use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    block_entity_presentation::{self, Presentation},
    content::{Block, Content, ContentEvent, State, World},
};

const COLORS: [(&str, &str); 17] = [
    ("", ""),
    ("white", "White "),
    ("orange", "Orange "),
    ("magenta", "Magenta "),
    ("light_blue", "Light Blue "),
    ("yellow", "Yellow "),
    ("lime", "Lime "),
    ("pink", "Pink "),
    ("gray", "Gray "),
    ("light_gray", "Light Gray "),
    ("cyan", "Cyan "),
    ("purple", "Purple "),
    ("blue", "Blue "),
    ("brown", "Brown "),
    ("green", "Green "),
    ("red", "Red "),
    ("black", "Black "),
];

const FORMS: [(&str, &str); 4] = [
    ("canvas_sign", "spruce_sign"),
    ("canvas_wall_sign", "spruce_wall_sign"),
    ("hanging_canvas_sign", "spruce_hanging_sign"),
    ("wall_hanging_canvas_sign", "spruce_wall_hanging_sign"),
];

static HOST: OnceLock<(Content, Presentation)> = OnceLock::new();
static APPEARANCES: OnceLock<HashMap<u32, String>> = OnceLock::new();

pub(super) fn start(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_sign_pairs()?;
    content.require_sign_text_color()?;
    let _ = HOST.set((content, block_entity_presentation::require()?));
    Ok(())
}

fn sign_id(color: &str, form: &str) -> String {
    if color.is_empty() {
        format!("farmersdelight:{form}")
    } else {
        format!("farmersdelight:{color}_{form}")
    }
}

fn properties(form: usize) -> Vec<String> {
    let shapes: Vec<String> = match form {
        0 => (0..16)
            .map(|rotation| format!("rotation={rotation}"))
            .collect(),
        2 => (0..16)
            .flat_map(|rotation| {
                [false, true]
                    .map(move |attached| format!("rotation={rotation},attached={attached}"))
            })
            .collect(),
        _ => ["north", "east", "south", "west"]
            .map(|facing| format!("facing={facing}"))
            .into(),
    };
    shapes
        .into_iter()
        .flat_map(|shape| [false, true].map(move |wet| format!("{shape},waterlogged={wet}")))
        .collect()
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let (content, _) = *HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    let dark = &crate::config::get()
        .settings
        .canvas_sign_dark_background_list;
    for (color, label) in COLORS {
        let white_text = !color.is_empty() && dark.iter().any(|name| name == color);
        for (form, (path, carrier)) in FORMS.into_iter().enumerate() {
            let hanging = form >= 2;
            let is_wall = form % 2 != 0;
            let id = sign_id(color, path);
            let primary = sign_id(color, FORMS[form & !1].0);
            let model = primary.replacen(':', ":item/", 1);
            let name = if hanging {
                "Hanging Canvas Sign"
            } else {
                "Canvas Sign"
            };
            let props = properties(form);
            let physical: Vec<_> = props
                .iter()
                .map(|p| format!("minecraft:{carrier}[{p}]"))
                .collect();
            let states: Vec<_> = props
                .iter()
                .zip(&physical)
                .map(|(props, physical)| State {
                    properties: props,
                    physical,
                    model: "minecraft:block/spruce_sign_rot_0",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                })
                .collect();
            content.add_block(
                registry,
                &Block {
                    id: &id,
                    display_name: &format!("{label}{name}"),
                    entity: if hanging {
                        "minecraft:hanging_sign"
                    } else {
                        "minecraft:sign"
                    },
                    item_model: &model,
                    states: &states,
                },
                None,
            )?;
            if white_text {
                content.set_sign_text_color(registry, &id, true, "white")?;
                if hanging {
                    content.set_sign_text_color(registry, &id, false, "white")?;
                }
            }
            if is_wall {
                content.set_block_itemless(registry, &id, Some(&primary))?;
                content.set_sign_pair(registry, &primary, &id)?;
            }
        }
    }
    Ok(())
}

fn appearances(content: Content) -> HashMap<u32, String> {
    let mut states = HashMap::new();
    for (color, _) in COLORS {
        let canvas = if color.is_empty() {
            "canvas".into()
        } else {
            format!("canvas_{color}")
        };
        for (form, (path, _)) in FORMS.into_iter().enumerate() {
            let block = sign_id(color, path);
            let texture = if form >= 2 { "hanging" } else { "standing" };
            let editor = if form >= 2 {
                format!("farmersdelight:textures/gui/hanging_signs/{canvas}.png")
            } else {
                format!("farmersdelight:textures/gui/canvas_signs/{canvas}.png")
            };
            let appearance = serde_json::json!({"sign": {
                "sprite": format!("farmersdelight:block/canvas_sign/{texture}/{canvas}"),
                "editor": editor,
                "text_brightness": 0.6,
            }})
            .to_string();
            for properties in properties(form) {
                if let Some(state) = content.state(&format!("{block}[{properties}]")) {
                    states.insert(state, appearance.clone());
                }
            }
        }
    }
    states
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    let Some(&(content, presentation)) = HOST.get() else {
        return;
    };
    let appearances = APPEARANCES.get_or_init(|| appearances(content));
    for event in events {
        if matches!(
            event.reason,
            abi::LOADED | abi::STATE_CHANGED | abi::MOVED_STATE_CHANGED
        ) && let Some(appearance) = appearances.get(&event.state)
            && crate::crops::at(world, event.position) == Some(event.state)
        {
            presentation.publish(world, event.position, 64, appearance);
        }
    }
}
