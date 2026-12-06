//! Full-cube panels and windows from CRPalettes in Steam 'n' Rails 1.7.3.
use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{self, Block, Content, Placement, State},
};

// The first color uses unprefixed block IDs and the netherite model directory.
pub(super) const COLORS: &[(&str, &str, &str)] = &[
    ("netherite", "", "color_black"),
    ("brown", "Brown", "color_brown"),
    ("maroon", "Maroon", "color_red"),
    ("red", "Red", "color_red"),
    ("vermilion", "Vermilion", "color_red"),
    ("orange", "Orange", "color_orange"),
    ("granite", "Granite", "color_orange"),
    ("dripstone", "Dripstone", "color_yellow"),
    ("ochrum", "Ochrum", "color_yellow"),
    ("yellow", "Yellow", "color_yellow"),
    ("chartreuse", "Chartreuse", "color_light_green"),
    ("olive_green", "Olive Green", "color_light_green"),
    ("lime", "Lime", "color_light_green"),
    ("green", "Green", "color_green"),
    ("pine_green", "Pine Green", "color_green"),
    ("cyan", "Cyan", "color_cyan"),
    ("sea_green", "Sea Green", "color_cyan"),
    ("turquoise", "Turquoise", "color_cyan"),
    ("light_blue", "Light Blue", "color_light_blue"),
    ("blue", "Blue", "color_blue"),
    ("royal_blue", "Royal Blue", "color_blue"),
    ("purple", "Purple", "color_purple"),
    ("magenta", "Magenta", "color_magenta"),
    ("pink", "Pink", "color_pink"),
    ("white", "White", "snow"),
    ("diorite", "Diorite", "snow"),
    ("limestone", "Limestone", "color_light_gray"),
    ("light_gray", "Light Gray", "color_light_gray"),
    ("tuff", "Tuff", "color_light_gray"),
    ("gray", "Gray", "color_gray"),
    ("scorchia", "Scorchia", "color_gray"),
    ("black", "Black", "color_black"),
];

#[derive(Clone, Copy)]
enum Orientation {
    Fixed,
    Axis,
    Face,
    Horizontal,
    Window,
}

use Orientation::{Axis, Face, Fixed, Horizontal, Window};

// Split the name around the color, as in the released English translation.
const STYLES: &[(&str, &str, &str, Orientation)] = &[
    ("riveted_locometal", "", "Riveted Locometal", Fixed),
    ("slashed_locometal", "", "Slashed Locometal", Fixed),
    (
        "brass_wrapped_locometal",
        "",
        "Brass Wrapped Locometal",
        Fixed,
    ),
    (
        "copper_wrapped_locometal",
        "",
        "Copper Wrapped Locometal",
        Fixed,
    ),
    (
        "iron_wrapped_locometal",
        "",
        "Iron Wrapped Locometal",
        Fixed,
    ),
    ("locometal_vent", "", "Locometal Vent", Fixed),
    ("flat_riveted_locometal", "Flat", "Riveted Locometal", Fixed),
    ("flat_slashed_locometal", "Flat", "Slashed Locometal", Fixed),
    ("plated_locometal", "Plated", "Locometal", Fixed),
    ("locometal_pillar", "", "Locometal Pillar", Axis),
    ("locometal_smokebox", "", "Locometal Smokebox", Face),
    (
        "wrapped_locometal_smokebox",
        "",
        "Brass Wrapped Locometal Smokebox",
        Face,
    ),
    (
        "copper_wrapped_locometal_smokebox",
        "",
        "Copper Wrapped Locometal Smokebox",
        Face,
    ),
    (
        "iron_wrapped_locometal_smokebox",
        "",
        "Iron Wrapped Locometal Smokebox",
        Face,
    ),
    (
        "hazard_stripes_diagonal_on_black",
        "",
        "on Black Hazard Stripes",
        Horizontal,
    ),
    (
        "hazard_stripes_chevron_on_black",
        "",
        "on Black Chevron",
        Horizontal,
    ),
    (
        "hazard_stripes_diagonal_on_white",
        "",
        "on White Hazard Stripes",
        Horizontal,
    ),
    (
        "hazard_stripes_chevron_on_white",
        "",
        "on White Chevron",
        Horizontal,
    ),
    (
        "round_pane_locometal_window",
        "",
        "Round Pane Locometal Window",
        Window,
    ),
    (
        "single_pane_locometal_window",
        "",
        "Single Pane Locometal Window",
        Window,
    ),
    (
        "two_pane_locometal_window",
        "",
        "Two Pane Locometal Window",
        Window,
    ),
    (
        "four_pane_locometal_window",
        "",
        "Four Pane Locometal Window",
        Window,
    ),
];

const GOLD: &str = "minecraft:gold_block";
const NETHERITE: &str = "minecraft:netherite_block";
const GLASS: &str = "minecraft:glass";
const GLASS_STRENGTH: f32 = 0.3;
const SOFT_METAL_HARDNESS: f32 = 3.0;
const SOFT_METAL_RESISTANCE: f32 = 6.0;
const AXES: [&str; 3] = ["axis=x", "axis=y", "axis=z"];
const FACES: [&str; 6] = [
    "facing=down",
    "facing=up",
    "facing=north",
    "facing=south",
    "facing=west",
    "facing=east",
];

impl Orientation {
    fn variants(self) -> &'static [(&'static str, bool, i16, i16)] {
        match self {
            Fixed => &[("", false, 0, 0)],
            Axis | Window => &[
                (AXES[1], false, 0, 0),
                (AXES[0], true, 90, 90),
                (AXES[2], true, 90, 0),
            ],
            Face => &[
                (FACES[2], true, 90, 0),
                (FACES[0], false, 180, 0),
                (FACES[1], false, 0, 0),
                (FACES[3], true, 90, 180),
                (FACES[4], true, 90, 270),
                (FACES[5], true, 90, 90),
            ],
            Horizontal => &[
                (FACES[2], false, 0, 180),
                (FACES[3], false, 0, 0),
                (FACES[4], false, 0, 90),
                (FACES[5], false, 0, 270),
            ],
        }
    }
}

pub fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for &(color, color_name, map_color) in COLORS {
        for &(style, name_prefix, name_suffix, orientation) in STYLES {
            let path = if color_name.is_empty() {
                style.to_owned()
            } else {
                format!("{color}_{style}")
            };
            let color_name = if color_name.is_empty() && matches!(orientation, Horizontal) {
                "Locometal"
            } else {
                color_name
            };
            let display_name = [name_prefix, color_name, name_suffix]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let id = format!("railways:{path}");
            let model = format!("railways:block/palettes/{color}/{style}");
            let horizontal = format!("{model}_horizontal");
            let window = matches!(orientation, Window);
            let physical = if window { GLASS } else { GOLD };
            let mut visuals = Vec::new();
            let vertical = matches!(orientation, Axis | Face);
            for (tile, suffix) in super::vertical_connections::CONNECTIONS
                .into_iter()
                .enumerate()
            {
                if tile > 0 && !vertical {
                    break;
                }
                for &(properties, sideways, x, y) in orientation.variants() {
                    let model = if sideways { &horizontal } else { &model };
                    let path = if tile > 0 || matches!(orientation, Axis) {
                        format!("{model}_ct_{tile}")
                    } else {
                        model.clone()
                    };
                    visuals.push((format!("{properties}{suffix}"), path, x, y, tile > 0));
                }
            }
            let states: Vec<_> = visuals
                .iter()
                .map(|(properties, model, x, y, joined)| {
                    let (model, rotating_model, orientation) = if *joined {
                        (
                            "",
                            model.as_str(),
                            super::vertical_connections::display_orientation(*x, *y),
                        )
                    } else {
                        (model.as_str(), "", [0.0, 0.0, 0.0, 1.0])
                    };
                    State {
                        properties,
                        physical,
                        model,
                        rotating_model,
                        x: *x,
                        y: *y,
                        orientation,
                        shape: &[],
                    }
                })
                .collect();
            content
                .add_block(
                    registry,
                    &Block {
                        id: &id,
                        display_name: &display_name,
                        entity: "",
                        item_model: &format!("railways:item/{path}"),
                        states: &states,
                    },
                    (!matches!(orientation, Fixed)).then_some(place),
                )
                .inspect_err(|error| {
                    moddedmc_api::warn(&format!("Could not register {id}: {error:?}"))
                })?;
            content
                .set_block_material(
                    registry,
                    &id,
                    &content::BlockMaterial {
                        template: physical,
                        hardness: None,
                        map_color: Some(map_color),
                    },
                )
                .inspect_err(|error| {
                    moddedmc_api::warn(&format!("Could not set {id} block material: {error:?}"));
                })?;
            if window {
                content.set_glass_render(registry, &id, false)?;
            }
            let (hardness, resistance, sound) = if window {
                (GLASS_STRENGTH, GLASS_STRENGTH, GLASS)
            } else {
                (SOFT_METAL_HARDNESS, SOFT_METAL_RESISTANCE, NETHERITE)
            };
            physics
                .set(registry, &id, hardness, resistance, true, sound)
                .inspect_err(|error| {
                    moddedmc_api::warn(&format!("Could not set {id} block physics: {error:?}"));
                })?;
        }
    }
    Ok(())
}

pub(super) fn place(args: Placement<'_>) -> Option<u32> {
    let content = content::require().ok()?;
    let current = content.describe_state(args.state)?;
    let Some((block, state)) = current.split_once('[') else {
        return super::hardware::place(&args, content, &current);
    };
    if let Some(state) = super::hardware::place(&args, content, block) {
        return Some(state);
    }
    if super::track_hardware::owns(block) {
        return super::track_hardware::placed(args, content, block);
    }
    if block.ends_with("_ladder") {
        return super::ladders::assisted_state(args.position);
    }
    if super::boilers::boiler_id(block) {
        return super::boilers::place(&args, content, block);
    }
    let face = usize::from(args.face);
    let properties = if state.starts_with("axis=") {
        AXES[*[1, 1, 2, 2, 0, 0].get(face)?]
    } else if block.ends_with("_smokebox") {
        // The placement context points back to the clicked block.
        FACES.get(face ^ 1)?
    } else {
        let direction = ((args.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize;
        FACES[[2, 5, 3, 4][direction]]
    };
    content.state(&format!("{block}[{properties}]"))
}
