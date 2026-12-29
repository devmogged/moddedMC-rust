use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{CollisionBox, UNLOADED_STATE},
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Content, NeighborShape, VanillaConnectionSelectors, World, placement},
    items, tags,
};

use crate::{
    CONTENT,
    catalog::Food,
    galena::{Material, register_passive_block, whole_block},
    neodymium::relative,
};

const HORIZONTAL: [usize; 4] = [2, 5, 3, 4];
const GLASS: &str = "alexscaves:depth_glass";
const GLASS_SIDES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const FENCE: Material = Material {
    template: "minecraft:oak_fence",
    hardness: 2.0,
    blast_resistance: 3.0,
    map_color: Some("wood"),
    sound_from: "minecraft:oak_planks",
    tool_required: false,
};
const POLE: Material = Material {
    template: "minecraft:short_grass",
    hardness: 0.0,
    blast_resistance: 0.0,
    map_color: Some("color_red"),
    sound_from: "minecraft:calcite",
    tool_required: false,
};
const REBAR: Material = Material {
    template: "minecraft:amethyst_cluster",
    hardness: 2.0,
    blast_resistance: 2.0,
    map_color: Some("metal"),
    sound_from: "minecraft:iron_block",
    tool_required: false,
};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Fence,
    Pole,
    Rebar,
}

struct Block {
    path: &'static str,
    name: &'static str,
    kind: Kind,
    material: Material,
}

const BLOCKS: &[Block] = &[
    Block {
        path: "pewen_fence",
        name: "Pewen Fence",
        kind: Kind::Fence,
        material: Material {
            sound_from: "minecraft:cherry_planks",
            ..FENCE
        },
    },
    Block {
        path: "thornwood_fence",
        name: "Thornwood Fence",
        kind: Kind::Fence,
        material: FENCE,
    },
    Block {
        path: "candy_cane_pole",
        name: "Candy Cane Pole",
        kind: Kind::Pole,
        material: POLE,
    },
    Block {
        path: "stripped_candy_cane_pole",
        name: "Stripped Candy Cane Pole",
        kind: Kind::Pole,
        material: POLE,
    },
    Block {
        path: "metal_rebar",
        name: "Metal Rebar",
        kind: Kind::Rebar,
        material: REBAR,
    },
    Block {
        path: "rusty_rebar",
        name: "Rusty Rebar",
        kind: Kind::Rebar,
        material: REBAR,
    },
];

impl Kind {
    fn properties(self, mask: u8, liquid: u8) -> String {
        if self == Self::Rebar {
            format!(
                "connect_x={},connect_y={},connect_z={},liquid_logged={liquid}",
                mask & 1 != 0,
                mask & 2 != 0,
                mask & 4 != 0
            )
        } else {
            VanillaConnectionSelectors::for_mask(
                usize::from(mask & 15) | (usize::from(liquid == 1) << 4),
            )
            .canonical_properties
            .to_owned()
        }
    }

    fn shape(self, mask: u8, outline: bool) -> Vec<CollisionBox> {
        let bounds = |min: [u8; 3], max: [u8; 3]| CollisionBox {
            min: min.map(|value| f64::from(value) / 16.0),
            max: max.map(|value| f64::from(value) / 16.0),
        };
        if self == Self::Rebar {
            let mut boxes = vec![bounds([7, 7, 7], [9, 9, 9])];
            for axis in 0..3 {
                if mask & (1 << axis) != 0 {
                    let mut min = [7; 3];
                    let mut max = [9; 3];
                    min[axis] = 0;
                    max[axis] = 16;
                    boxes.push(bounds(min, max));
                }
            }
            return boxes;
        }
        let pole = self == Self::Pole;
        if pole && !outline {
            return Vec::new();
        }
        let height = if outline { 16 } else { 24 };
        let floor = if pole { 12 } else { 0 };
        let half_width = 2;
        let min = 8 - half_width;
        let max = 8 + half_width;
        let mut boxes = vec![bounds([6, 0, 6], [10, height, 10])];
        let arms = [
            bounds([min, floor, 0], [max, height, 8]),
            bounds([8, floor, min], [16, height, max]),
            bounds([min, floor, 8], [max, height, 16]),
            bounds([0, floor, min], [8, height, max]),
        ];
        boxes.extend(
            arms.into_iter()
                .enumerate()
                .filter_map(|(side, arm)| (mask & (1 << side) != 0).then_some(arm)),
        );
        boxes
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let place = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for block in BLOCKS {
        let id = format!("alexscaves:{}", block.path);
        let kind = block.kind;
        let masks: Vec<u8> = if kind == Kind::Rebar {
            vec![2, 0, 1, 3, 4, 5, 6, 7]
        } else {
            (0..16).collect()
        };
        let mut variants = Vec::new();
        let mut keys = Vec::new();
        for mask in masks {
            for liquid in 0..=if kind == Kind::Rebar { 2 } else { 1 } {
                let props = kind.properties(mask, liquid);
                let physical = if kind == Kind::Fence {
                    VanillaConnectionSelectors::for_mask(
                        usize::from(mask & 15) | (usize::from(liquid == 1) << 4),
                    )
                    .oak_fence_physical
                    .to_owned()
                } else if kind == Kind::Pole && liquid == 0 {
                    "minecraft:short_grass".to_owned()
                } else {
                    format!(
                        "minecraft:amethyst_cluster[facing=up,waterlogged={}]",
                        liquid == 1
                    )
                };
                // Poles use the release's multipart blockstate. The canonical
                // straight model is the shared renderer's fallback when the
                // operator has not supplied the original release assets.
                let model = if kind == Kind::Pole {
                    block.path.to_owned()
                } else {
                    format!("moddedmc/connected/{}_{mask:x}", block.path)
                };
                variants.push(whole_block(&model, &physical).with_properties(props));
                keys.push(mask);
            }
        }
        register_passive_block(
            content,
            physics,
            registry,
            (block.path, block.name),
            &variants,
            None,
            block.material,
        )?;
        content.set_block_entityless(registry, &id)?;
        if kind == Kind::Pole {
            content.set_multipart_model(registry, &id)?;
        }
        place.set(registry, &id, crate::native_place, crate::can_replace, true)?;
        for (variant, mask) in variants.iter().zip(keys) {
            let key = format!("{id}[{}]", variant.properties);
            content.set_state_shapes(
                registry,
                &key,
                &kind.shape(mask, false),
                &kind.shape(mask, true),
                None,
            )?;
            place.set_water_fill(registry, &key, true)?;
            if kind == Kind::Pole {
                physics.set_state_predicates(
                    registry,
                    &key,
                    StatePredicates {
                        piston: Some(PistonReaction::Destroy),
                        ..StatePredicates::default()
                    },
                )?;
            }
        }
        if kind == Kind::Pole {
            defaults.set(registry, &id, &Food(1, 0.1).defaults()?)?;
        }
    }
    content.set_axe_stripped(
        registry,
        "alexscaves:candy_cane_pole",
        "alexscaves:stripped_candy_cane_pole",
    )?;
    let variants = (0..64u8)
        .map(|mask| {
            whole_block(
                &format!("moddedmc/connected/depth_glass_{mask:x}"),
                "minecraft:glass",
            )
            .with_properties(glass_properties(mask))
        })
        .collect::<Vec<_>>();
    register_passive_block(
        content,
        physics,
        registry,
        ("depth_glass", "Depth Glass"),
        &variants,
        None,
        Material {
            template: "minecraft:glass",
            hardness: 0.2,
            blast_resistance: 0.2,
            map_color: Some("metal"),
            sound_from: "minecraft:glass",
            tool_required: false,
        },
    )?;
    content.set_block_entityless(registry, GLASS)?;
    content.set_glass_render(registry, GLASS, false)?;
    place.set(
        registry,
        GLASS,
        crate::native_place,
        crate::can_replace,
        false,
    )
}

fn glass_properties(mask: u8) -> String {
    GLASS_SIDES
        .iter()
        .enumerate()
        .map(|(bit, face)| format!("{face}={}", mask & (1 << bit) != 0))
        .collect::<Vec<_>>()
        .join(",")
}

fn glass_state(world: World<'_>, pos: Pos) -> Option<u32> {
    let mask = (0..6)
        .filter(|&side| is_glass_at(world, relative(pos, side)))
        .fold(0, |mask, side| mask | (1 << side));
    CONTENT
        .get()?
        .state(&format!("{GLASS}[{}]", glass_properties(mask)))
}

fn is_glass_at(world: World<'_>, pos: Pos) -> bool {
    read(world, pos).is_some_and(|state| match state.split_once('[') {
        Some((id, _)) => id == GLASS,
        None => false,
    })
}

fn block(state: u32) -> Option<(&'static Block, String)> {
    let description = CONTENT.get()?.describe_state(state)?;
    let (id, props) = description.strip_suffix(']')?.split_once('[')?;
    let path = id.strip_prefix("alexscaves:")?;
    Some((
        BLOCKS.iter().find(|block| block.path == path)?,
        props.to_owned(),
    ))
}

fn read(world: World<'_>, position: Pos) -> Option<String> {
    let mut index = [UNLOADED_STATE];
    world.read(&[position], &mut index);
    CONTENT.get()?.describe_state(index[0])
}

fn is_pole(world: World<'_>, pos: Pos) -> bool {
    read(world, pos).is_some_and(|desc| {
        desc.starts_with("alexscaves:candy_cane_pole[")
            || desc.starts_with("alexscaves:stripped_candy_cane_pole[")
    })
}

fn fence_connects(world: World<'_>, other: Pos, side: usize) -> bool {
    let Some(state) = read(world, other) else {
        return false;
    };
    let Ok(tags) = tags::require() else {
        return false;
    };
    let id = state.split('[').next().unwrap_or(&state);
    let tag = |tag| tags.contains("block", tag, id);
    if tag("minecraft:wooden_fences") {
        return true;
    }
    if tag("minecraft:fence_gates") {
        let north_south = state.contains("facing=north") || state.contains("facing=south");
        if north_south == matches!(side, 4 | 5) {
            return true;
        }
    }
    !matches!(
        id,
        "minecraft:barrier"
            | "minecraft:carved_pumpkin"
            | "minecraft:jack_o_lantern"
            | "minecraft:melon"
            | "minecraft:pumpkin"
    ) && !tag("minecraft:leaves")
        && !tag("minecraft:shulker_boxes")
        && world.face_sturdy(other, (side ^ 1) as u8)
}

fn connections(world: World<'_>, pos: Pos, kind: Kind) -> u8 {
    let mut mask = 0;
    if kind == Kind::Pole && is_pole(world, relative(pos, 1)) {
        return mask;
    }
    for (index, side) in HORIZONTAL.into_iter().enumerate() {
        let other = relative(pos, side);
        let connects = if kind == Kind::Pole {
            is_pole(world, other) && !is_pole(world, relative(other, 1))
        } else {
            fence_connects(world, other, side)
        };
        if connects {
            mask |= 1 << index;
        }
    }
    mask
}

fn horizontal_mask(props: &str) -> u8 {
    ["north=true", "east=true", "south=true", "west=true"]
        .into_iter()
        .enumerate()
        .filter(|(_, property)| props.split(',').any(|entry| entry == *property))
        .fold(0, |mask, (bit, _)| mask | (1 << bit))
}

fn pole_neighbor_mask(query: &NeighborShape<'_>, saved_mask: u8) -> Option<u8> {
    let changed = HORIZONTAL
        .iter()
        .position(|&side| side == usize::from(query.direction))?;
    let above_self = relative(query.position, 1);
    let above_neighbor = relative(query.neighbor_position, 1);
    let content = *CONTENT.get()?;
    let connect = if block(query.neighbor_state).is_some_and(|(b, _)| b.kind == Kind::Pole) {
        // Both overhead cells must be known to decide whether these are tips.
        let overhead = [
            query.world.block_state(above_self)?,
            query.world.block_state(above_neighbor)?,
        ];
        !overhead
            .into_iter()
            .any(|state| block(state).is_some_and(|(b, _)| b.kind == Kind::Pole))
    } else {
        content.describe_state(query.neighbor_state)?;
        false
    };
    let bit = 1 << changed;
    Some((saved_mask & !bit) | if connect { bit } else { 0 })
}

fn rebar_axes(props: &str) -> u8 {
    ["connect_x=true", "connect_y=true", "connect_z=true"]
        .into_iter()
        .enumerate()
        .filter(|&(_, axis)| props.contains(axis))
        .fold(0, |mask, (axis, _)| mask | (1 << axis))
}

fn rebar_axis(face: u8) -> Option<u8> {
    [2, 2, 4, 4, 1, 1].get(usize::from(face)).copied()
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    if CONTENT
        .get()?
        .describe_state(context.hit.default_state)?
        .starts_with("alexscaves:depth_glass[")
    {
        return glass_state(context.world, context.hit.position);
    }
    let (placed, _) = block(context.hit.default_state)?;
    let liquid = u8::from(context.hit.water_source);
    let mask = if placed.kind == Kind::Rebar {
        let axes = block(context.hit.existing_state)
            .filter(|(other, _)| other.path == placed.path)
            .map_or(0, |(_, props)| rebar_axes(&props));
        axes | rebar_axis(context.hit.clicked_face)?
    } else {
        connections(context.world, context.hit.position, placed.kind)
    };
    CONTENT.get()?.state(&format!(
        "alexscaves:{}[{}]",
        placed.path,
        placed.kind.properties(mask, liquid)
    ))
}

pub(crate) fn can_replace(context: &placement::Context<'_>) -> bool {
    let Some((block, props)) = block(context.hit.existing_state) else {
        return false;
    };
    context.hit.replacing_same
        && !context.hit.sneak
        && block.kind == Kind::Rebar
        && rebar_axis(context.hit.clicked_face).is_some_and(|axis| rebar_axes(&props) & axis == 0)
}

pub(crate) fn update_shape(query: &NeighborShape<'_>) -> Option<u32> {
    if CONTENT
        .get()?
        .describe_state(query.state)?
        .starts_with("alexscaves:depth_glass[")
    {
        return glass_state(query.world, query.position).filter(|&next| next != query.state);
    }
    let (block, props) = block(query.state)?;
    if block.kind == Kind::Rebar || (block.kind == Kind::Fence && query.direction < 2) {
        return None;
    }
    let mask = if block.kind == Kind::Pole {
        pole_neighbor_mask(query, horizontal_mask(&props))?
    } else {
        connections(query.world, query.position, block.kind)
    };
    let liquid = u8::from(props.contains("waterlogged=true"));
    let key = format!(
        "alexscaves:{}[{}]",
        block.path,
        block.kind.properties(mask, liquid)
    );
    CONTENT
        .get()?
        .state(&key)
        .filter(|&state| state != query.state)
}
