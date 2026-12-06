use moddedmc_api::{
    RegistrationError, Registry,
    abi::{CollisionBox, Pos},
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{
        Content,
        placement::{self, Context},
    },
};

use crate::galena::{Material, Variant, register_block, whole_block};

const MATERIAL: Material = Material {
    template: "minecraft:bone_block",
    hardness: 2.0,
    blast_resistance: 2.0,
    map_color: Some("sand"),
    sound_from: "minecraft:bone_block",
    tool_required: true,
};

const AXES: [&str; 3] = ["y", "x", "z"];
const FACINGS: [(&str, i16); 4] = [("north", 0), ("east", 90), ("south", 180), ("west", 270)];

fn box_pixels(min: [u8; 3], max: [u8; 3]) -> CollisionBox {
    CollisionBox {
        min: min.map(|part| f64::from(part) / 16.0),
        max: max.map(|part| f64::from(part) / 16.0),
    }
}

fn hollow(axis: &str) -> Vec<CollisionBox> {
    let permute = |[x, y, z]: [u8; 3]| match axis {
        "x" => [y, z, x],
        "z" => [x, z, y],
        _ => [x, y, z],
    };
    [
        ([0, 0, 0], [16, 16, 2]),
        ([0, 0, 14], [16, 16, 16]),
        ([0, 0, 2], [2, 16, 14]),
        ([14, 0, 2], [16, 16, 14]),
    ]
    .into_iter()
    .map(|(min, max)| box_pixels(permute(min), permute(max)))
    .collect()
}

fn thin(axis: &str, offset: u8) -> CollisionBox {
    let low = 6 * offset;
    match axis {
        "x" => box_pixels([0, low, 6], [16, low + 4, 10]),
        "z" => box_pixels([6, low, 0], [10, low + 4, 16]),
        _ => box_pixels([6, 0, 6], [10, 16, 10]),
    }
}

fn ribs(facing: &str, under: bool) -> Vec<CollisionBox> {
    let y = if under { 0 } else { 14 };
    let side = match facing {
        "east" => box_pixels([14, 0, 0], [16, 16, 16]),
        "south" => box_pixels([0, 0, 14], [16, 16, 16]),
        "west" => box_pixels([0, 0, 0], [2, 16, 16]),
        _ => box_pixels([0, 0, 0], [16, 16, 2]),
    };
    vec![box_pixels([0, y, 0], [16, y + 2, 16]), side]
}

struct Form {
    properties: String,
    model: &'static str,
    yaw: i16,
    shape: Vec<CollisionBox>,
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let hollow_forms = AXES.map(|axis| Form {
        properties: format!("axis={axis}"),
        model: if axis == "y" {
            "hollow_bone"
        } else {
            "hollow_bone_horizontal"
        },
        yaw: if axis == "x" { 90 } else { 0 },
        shape: hollow(axis),
    });
    let thin_forms: Vec<_> = AXES
        .into_iter()
        .flat_map(|axis| {
            [1, 0, 2].map(move |offset| Form {
                properties: format!("axis={axis},offset={offset}"),
                model: if axis == "y" {
                    "thin_bone_vertical"
                } else {
                    ["thin_bone_lower", "thin_bone", "thin_bone_upper"][usize::from(offset)]
                },
                yaw: if axis == "x" { 90 } else { 0 },
                shape: vec![thin(axis, offset)],
            })
        })
        .collect();
    let ribs_forms: Vec<_> = FACINGS
        .into_iter()
        .flat_map(|(facing, yaw)| {
            [false, true].map(move |under| Form {
                properties: format!("facing={facing},under={under}"),
                model: if under {
                    "bone_ribs_flipped"
                } else {
                    "bone_ribs"
                },
                yaw,
                shape: ribs(facing, under),
            })
        })
        .collect();
    let baleen_forms = [false, true].map(|x| Form {
        properties: format!("x={x}"),
        model: "baleen_bone",
        yaw: if x { 90 } else { 0 },
        shape: vec![if x {
            box_pixels([0, 0, 6], [16, 4, 10])
        } else {
            box_pixels([6, 0, 0], [10, 4, 16])
        }],
    });

    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (path, name, forms) in [
        ("hollow_bone", "Hollow Bone", hollow_forms.as_slice()),
        ("thin_bone", "Thin Bone", thin_forms.as_slice()),
        ("bone_ribs", "Bone Ribs", ribs_forms.as_slice()),
        ("baleen_bone", "Baleen Bone", baleen_forms.as_slice()),
    ] {
        let id = format!("alexscaves:{path}");
        let variants: Vec<_> = forms
            .iter()
            .flat_map(|form| [false, true].map(|wet| variant(form, wet)))
            .collect();
        register_block(
            content,
            physics,
            registry,
            (path, name),
            &variants,
            None,
            MATERIAL,
        )?;
        content.set_block_entityless(registry, &id)?;
        placement.set(
            registry,
            &id,
            crate::native_place,
            crate::cannot_replace,
            true,
        )?;
        for (form, pair) in forms.iter().zip(variants.as_chunks::<2>().0) {
            for state in pair {
                let selector = format!("{id}[{}]", state.properties);
                content.set_state_shapes(registry, &selector, &form.shape, &form.shape, None)?;
                physics.set_state_predicates(
                    registry,
                    &selector,
                    StatePredicates {
                        piston: Some(if path == "hollow_bone" {
                            PistonReaction::Normal
                        } else {
                            PistonReaction::Destroy
                        }),
                        opacity: (path == "bone_ribs").then_some(0),
                        can_occlude: Some(false),
                        ..StatePredicates::default()
                    },
                )?;
            }
        }
    }
    Ok(())
}

fn variant(form: &Form, wet: bool) -> Variant {
    let physical = format!("minecraft:iron_chain[axis=y,waterlogged={wet}]");
    let mut variant = whole_block(form.model, &physical)
        .with_properties(format!("{},waterlogged={wet}", form.properties));
    variant.y = form.yaw;
    variant
}

pub(crate) fn select(context: &Context<'_>) -> Option<u32> {
    let content = *crate::CONTENT.get()?;
    let hit = context.hit;
    let default = content.describe_state(hit.default_state)?;
    let (id, _) = default.split_once('[')?;
    let axis = ["y", "y", "z", "z", "x", "x"].get(usize::from(hit.clicked_face))?;
    let wet = hit.water_source;
    let local_y = hit.hit[1] - (hit.position.y - hit.clicked_position.y) as f32;

    let properties = match id {
        "alexscaves:hollow_bone" => format!("axis={axis},waterlogged={wet}"),
        "alexscaves:thin_bone" => {
            let offset = if *axis == "y" || local_y < 0.33 {
                0
            } else if local_y < 0.66 {
                1
            } else {
                2
            };
            format!("axis={axis},offset={offset},waterlogged={wet}")
        }
        "alexscaves:bone_ribs" => {
            let opposite = ["north", "east", "south", "west"][yaw_index(hit.yaw)];
            let facing = match hit.clicked_face {
                2 => "north",
                3 => "south",
                4 => "west",
                5 => "east",
                _ => opposite,
            };
            let under = hit.clicked_face == 0 || local_y < 0.5;
            let (facing, under) = if *axis == "y" {
                adjacent_rib(context.world, hit.position, hit.clicked_face)
                    .map_or((facing, under), |(side, bottom)| (side, !bottom))
            } else {
                (facing, under)
            };
            format!("facing={facing},under={under},waterlogged={wet}")
        }
        "alexscaves:baleen_bone" => {
            let x = *axis == "x" || (*axis == "y" && yaw_index(hit.yaw) % 2 == 1);
            format!("x={x},waterlogged={wet}")
        }
        _ => return None,
    };
    content.state(&format!("{id}[{properties}]"))
}

fn yaw_index(yaw: f32) -> usize {
    ((yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize
}

fn adjacent_rib(
    world: moddedmc_api::content::World<'_>,
    pos: Pos,
    face: u8,
) -> Option<(&'static str, bool)> {
    let content = *crate::CONTENT.get()?;
    let neighbor = Pos {
        y: pos.y + if face == 0 { 1 } else { -1 },
        ..pos
    };
    let mut state = [moddedmc_api::abi::UNLOADED_STATE];
    if !world.read(&[neighbor], &mut state) {
        return None;
    }
    let description = content.describe_state(state[0])?;
    let properties = description.strip_prefix("alexscaves:bone_ribs[")?;
    let (facing, _) = FACINGS
        .into_iter()
        .find(|(side, _)| properties.contains(&format!("facing={side},")))?;
    Some((facing, properties.contains("under=true")))
}
