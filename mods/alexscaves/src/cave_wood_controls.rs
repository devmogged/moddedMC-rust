use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{CollisionBox, UNLOADED_STATE},
    block_physics::BlockPhysics,
    content::{Content, NeighborShape, World, placement},
    items,
};

use crate::{
    CONTENT,
    catalog::Food,
    galena::{Material, register_block, whole_block},
    neodymium::relative,
};

const FACINGS: [(&str, usize); 4] = [("north", 2), ("east", 5), ("south", 3), ("west", 4)];
const DOORS: [(&str, &str); 2] = [
    ("gingerbread_door", "Gingerbread Door"),
    ("frosted_gingerbread_door", "Frosted Gingerbread Door"),
];
const WOODS: [(&str, &str, &str); 2] = [
    ("pewen", "Pewen", "minecraft:cherry_planks"),
    ("thornwood", "Thornwood", "minecraft:oak_planks"),
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (wood, label, sound) in WOODS {
        for (suffix, name, template) in [
            ("button", "Button", "minecraft:oak_button"),
            (
                "pressure_plate",
                "Pressure Plate",
                "minecraft:oak_pressure_plate",
            ),
        ] {
            let path = format!("{wood}_{suffix}");
            let id = format!("alexscaves:{path}");
            let mut variants = Vec::new();
            if suffix == "button" {
                for (surface, x) in [("floor", 0), ("wall", 90), ("ceiling", 180)] {
                    for (index, (facing, _)) in FACINGS.into_iter().enumerate() {
                        let y =
                            (index as i16 * 90 + if surface == "ceiling" { 180 } else { 0 }) % 360;
                        for powered in [false, true] {
                            let props = format!("face={surface},facing={facing},powered={powered}");
                            let model = if powered {
                                format!("{path}_pressed")
                            } else {
                                path.clone()
                            };
                            let mut variant = whole_block(&model, &format!("{template}[{props}]"))
                                .with_properties(props);
                            (variant.x, variant.y) = (x, y);
                            variants.push(variant);
                        }
                    }
                }
            } else {
                for powered in [false, true] {
                    let props = format!("powered={powered}");
                    let model = if powered {
                        format!("{path}_down")
                    } else {
                        path.clone()
                    };
                    variants.push(
                        whole_block(&model, &format!("{template}[{props}]")).with_properties(props),
                    );
                }
            }
            register_block(
                content,
                physics,
                registry,
                (&path, &format!("{label} {name}")),
                &variants,
                None,
                Material {
                    template,
                    hardness: 0.5,
                    blast_resistance: 0.5,
                    map_color: Some("wood"),
                    sound_from: sound,
                    tool_required: false,
                },
            )?;
            content.set_block_entityless(registry, &id)?;
            if suffix == "button" {
                placement.set(
                    registry,
                    &id,
                    crate::native_place,
                    crate::can_replace,
                    false,
                )?;
            }
        }
    }
    let food = Food(2, 0.1).defaults()?;
    for (path, name) in DOORS {
        let id = format!("alexscaves:{path}");
        let mut variants = Vec::with_capacity(32);
        let mut outlines = Vec::with_capacity(32);
        for (index, (facing, _)) in FACINGS.into_iter().enumerate() {
            let y = ((index as i16 + 2) * 90) % 360;
            for hinge in ["left", "right"] {
                for open in [false, true] {
                    let model = format!("{path}_{hinge}_{}", if open { "open" } else { "closed" });
                    let thin_side = if open {
                        (index + if hinge == "left" { 1 } else { 3 }) % 4
                    } else {
                        index
                    };
                    for powered in [false, true] {
                        let props =
                            format!("facing={facing},hinge={hinge},open={open},powered={powered}");
                        let mut variant =
                            whole_block(&model, &format!("minecraft:oak_door[{props},half=lower]"))
                                .with_properties(props);
                        variant.y = y;
                        variants.push(variant);
                        outlines.push(door_shape(thin_side));
                    }
                }
            }
        }
        register_block(
            content,
            physics,
            registry,
            (path, name),
            &variants,
            None,
            Material {
                template: "minecraft:oak_door",
                hardness: 1.0,
                blast_resistance: 1.5,
                map_color: Some("dirt"),
                sound_from: "minecraft:cherry_planks",
                tool_required: false,
            },
        )?;
        content.set_block_entityless(registry, &id)?;
        defaults.set(registry, &id, &food)?;
        placement.set(
            registry,
            &id,
            crate::native_place,
            crate::can_replace,
            false,
        )?;
        for (variant, outline) in variants.iter().zip(outlines) {
            let selector = format!("{id}[{}]", variant.properties);
            content.set_state_shapes(registry, &selector, &[outline], &[outline], None)?;
        }
    }
    Ok(())
}

fn door_shape(facing: usize) -> CollisionBox {
    let (min, max) = match facing {
        0 => ([0.0, 0.0, 0.875], [1.0, 1.0, 1.0]),
        1 => ([0.0, 0.0, 0.0], [0.125, 1.0, 1.0]),
        2 => ([0.0, 0.0, 0.0], [1.0, 1.0, 0.125]),
        _ => ([0.875, 0.0, 0.0], [1.0, 1.0, 1.0]),
    };
    CollisionBox { min, max }
}

fn hinge_right(world: World<'_>, pos: Pos, id: &str, facing: usize, x: f64, z: f64) -> bool {
    let left = relative(pos, FACINGS[(facing + 3) % 4].1);
    let right = relative(pos, FACINGS[(facing + 1) % 4].1);
    let mut neighbors = [UNLOADED_STATE; 2];
    world.read(&[left, right], &mut neighbors);
    let left_door = id_and_props(neighbors[0]).is_some_and(|(neighbor, _)| neighbor == id);
    let right_door = id_and_props(neighbors[1]).is_some_and(|(neighbor, _)| neighbor == id);
    let covered = |pos| {
        [pos, relative(pos, 1)]
            .into_iter()
            .filter(|&at| {
                world.collision_shape(at).is_some_and(|shape| {
                    shape
                        == [CollisionBox {
                            min: [0.0; 3],
                            max: [1.0; 3],
                        }]
                })
            })
            .count()
    };
    let left_coverage = covered(left);
    let right_coverage = covered(right);
    if (left_door && !right_door) || right_coverage > left_coverage {
        return true;
    }
    if (right_door && !left_door) || right_coverage < left_coverage {
        return false;
    }
    [x > 0.5, z > 0.5, x < 0.5, z < 0.5][facing]
}

fn is_door(id: &str) -> bool {
    matches!(
        id,
        "alexscaves:gingerbread_door" | "alexscaves:frosted_gingerbread_door"
    )
}

fn button_face(props: &str) -> Option<usize> {
    let surface = props
        .split(',')
        .find_map(|prop| prop.strip_prefix("face="))?;
    match surface {
        "floor" => Some(1),
        "ceiling" => Some(0),
        _ => {
            let facing = props
                .split(',')
                .find_map(|prop| prop.strip_prefix("facing="))?;
            FACINGS
                .iter()
                .find(|&&(name, _)| name == facing)
                .map(|&(_, face)| face)
        }
    }
}

fn id_and_props(state: u32) -> Option<(String, String)> {
    let description = CONTENT.get()?.describe_state(state)?;
    let (id, props) = description.strip_suffix(']')?.split_once('[')?;
    Some((id.to_owned(), props.to_owned()))
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let (id, _) = id_and_props(context.hit.default_state)?;
    let opposite = ((context.hit.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize;
    let content = CONTENT.get()?;
    let place = context.hit.position;
    let world = context.world;
    let click = usize::from(context.hit.clicked_face);
    let properties = if id.ends_with("_button")
        && matches!(
            id.as_str(),
            "alexscaves:pewen_button" | "alexscaves:thornwood_button"
        ) {
        if world.center_support(relative(place, click ^ 1), click as u8) != Some(true) {
            return Some(UNLOADED_STATE);
        }
        let facing = FACINGS
            .iter()
            .find(|&&(_, face)| face == click)
            .map_or(FACINGS[opposite].0, |&(facing, _)| facing);
        let surface = ["ceiling", "floor", "wall", "wall", "wall", "wall"].get(click)?;
        format!("face={surface},facing={facing},powered=false")
    } else if is_door(&id) {
        if !world.face_sturdy(relative(place, 0), 1) {
            return Some(UNLOADED_STATE);
        }
        let facing = (opposite + 2) % 4;
        let xf =
            f64::from(context.hit.hit[0]) + f64::from(context.hit.clicked_position.x - place.x);
        let zf =
            f64::from(context.hit.hit[2]) + f64::from(context.hit.clicked_position.z - place.z);
        let right = hinge_right(world, place, &id, facing, xf, zf);
        let hinge = if right { "right" } else { "left" };
        let powered = world.has_neighbor_signal(place);
        format!(
            "facing={},hinge={hinge},open={powered},powered={powered}",
            FACINGS[facing].0
        )
    } else {
        return None;
    };
    content.state(&format!("{id}[{properties}]"))
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let (id, props) = id_and_props(state)?;
    let is_button = matches!(
        id.as_str(),
        "alexscaves:pewen_button" | "alexscaves:thornwood_button"
    );
    if is_button {
        let face = button_face(&props)?;
        return world.center_support(relative(pos, face ^ 1), face as u8);
    }
    matches!(
        id.as_str(),
        "alexscaves:pewen_pressure_plate" | "alexscaves:thornwood_pressure_plate"
    )
    .then(|| world.center_support(relative(pos, 0), 1) == Some(true))
    .or_else(|| is_door(&id).then(|| world.face_sturdy(relative(pos, 0), 1)))
}

pub(crate) fn update_shape(query: &NeighborShape<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    if survives(query.world, query.position, query.state) == Some(false) {
        return content.state("minecraft:air");
    }
    let (id, props) = id_and_props(query.state)?;
    if !is_door(&id) {
        return None;
    }
    let was_powered = props.contains("powered=true");
    let powered = query.world.has_neighbor_signal(query.position);
    if was_powered == powered {
        return None;
    }
    let props = props
        .replace(
            &format!("powered={was_powered}"),
            &format!("powered={powered}"),
        )
        .replace(
            if props.contains("open=true") {
                "open=true"
            } else {
                "open=false"
            },
            &format!("open={powered}"),
        );
    content.state(&format!("{id}[{props}]"))
}
