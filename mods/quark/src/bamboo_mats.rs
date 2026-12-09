//! JapanesePaletteModule bamboo mat placement and carpet support behavior.
use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::CollisionBox,
    block_fire,
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Block, BlockMaterial, Content, Placement, State, UNLOADED_STATE, World},
};

use crate::{CONTENT, IDENTITY};

const MATS: [&str; 2] = ["quark:bamboo_mat", "quark:bamboo_mat_carpet"];
const FACINGS: [&str; 5] = ["north", "east", "south", "west", "down"];
const OFFSETS: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
const AIR: [&str; 3] = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"];
const FULL_SHAPE: [CollisionBox; 1] = [CollisionBox {
    min: [0.0; 3],
    max: [1.0; 3],
}];
const CARPET_SHAPE: [CollisionBox; 1] = [CollisionBox {
    min: [0.0; 3],
    max: [1.0, 1.0 / 16.0, 1.0],
}];
static STATES: OnceLock<MatStates> = OnceLock::new();

struct MatStates {
    mats: [[u32; 5]; 2],
    air: [u32; 3],
}

fn states() -> Option<&'static MatStates> {
    if !crate::japanese_palette::bamboo_enabled() {
        return None;
    }
    if let Some(ids) = STATES.get() {
        return Some(ids);
    }
    let content = CONTENT.get()?;
    let mut mats = [[0; 5]; 2];
    for (kind, id) in MATS.iter().enumerate() {
        for (facing, name) in FACINGS.iter().enumerate() {
            mats[kind][facing] = content.state(&format!("{id}[facing={name}]"))?;
        }
    }
    let air = [
        content.state(AIR[0])?,
        content.state(AIR[1])?,
        content.state(AIR[2])?,
    ];
    let _ = STATES.set(MatStates { mats, air });
    STATES.get()
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if !crate::japanese_palette::bamboo_enabled() {
        return crate::japanese_palette::disable_items(reg, &MATS);
    }
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (kind, id) in MATS.iter().enumerate() {
        let path = id.strip_prefix("quark:").unwrap_or(id);
        let model = format!("quark:block/{path}");
        let full = format!("{model}_full");
        let item_model = format!("quark:item/{path}");
        let properties = FACINGS.map(|facing| format!("facing={facing}"));
        // The full mat is an opaque cube, the carpet a 1/16-height box. Both inherit
        // forceSolidOn, destroy on piston movement, and explicitly do not conduct redstone.
        let physical = if kind == 0 {
            "minecraft:bamboo_planks"
        } else {
            "minecraft:moss_carpet"
        };
        let variants: Vec<_> = properties
            .iter()
            .enumerate()
            .map(|(i, properties)| State {
                properties,
                physical,
                model: if i == 4 { &full } else { &model },
                rotating_model: "",
                x: 0,
                y: if i == 4 { 0 } else { i as i16 * 90 },
                orientation: IDENTITY,
                shape: &[],
            })
            .collect();
        content.add_block(
            reg,
            &Block {
                id,
                display_name: if kind == 0 {
                    "Bamboo Mat Block"
                } else {
                    "Bamboo Mat"
                },
                entity: "",
                item_model: &item_model,
                states: &variants,
            },
            Some(crate::place_block),
        )?;
        content.set_block_material(
            reg,
            id,
            &BlockMaterial {
                template: "minecraft:moss_carpet",
                hardness: Some(0.5),
                map_color: Some("color_yellow"),
            },
        )?;
        physics.set(reg, id, 0.5, 0.5, false, "minecraft:bamboo")?;
        for properties in &properties {
            let selector = format!("{id}[{properties}]");
            let shape = if kind == 0 {
                &FULL_SHAPE
            } else {
                &CARPET_SHAPE
            };
            // Publish exact collision and outline geometry to the companion. In
            // particular, a full mat must not inherit a leaf carrier's opacity.
            content.set_state_shapes(reg, &selector, shape, shape, None)?;
            physics.set_state_predicates(
                reg,
                &selector,
                StatePredicates {
                    piston: Some(PistonReaction::Destroy),
                    opacity: Some(if kind == 0 { 15 } else { 0 }),
                    solid: Some(true),
                    conductor: Some(false),
                    solid_render: Some(kind == 0),
                    can_occlude: Some(true),
                },
            )?;
        }
        // Both source variants inherit IZetaBlock's lava-ignitable 5/20 defaults.
        fire.set(reg, id, 5, 20, true, false)?;
    }
    Ok(())
}

fn offset(pos: Pos, dx: i32, dy: i32, dz: i32) -> Pos {
    Pos {
        x: pos.x + dx,
        y: pos.y + dy,
        z: pos.z + dz,
    }
}

fn at(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut value = [UNLOADED_STATE];
    (world.read(&[pos], &mut value) && value[0] != UNLOADED_STATE).then_some(value[0])
}

fn initial_facing(yaw: f32, pitch: f32) -> usize {
    if pitch > 70.0 {
        4
    } else {
        ((yaw / 90.0 + 0.5).floor() as i32 + 2).rem_euclid(4) as usize
    }
}

fn match_neighbor(
    direction: usize,
    behind_faces_opposite: bool,
    ahead_faces_direction: bool,
) -> usize {
    if direction < 4 && !behind_faces_opposite && ahead_faces_direction {
        (direction + 2) % 4
    } else {
        direction
    }
}

pub(crate) fn place(p: &Placement<'_>) -> Option<u32> {
    let ids = states()?;
    let mat = ids.mats.iter().find(|mat| mat[0] == p.state)?;
    let direction = initial_facing(p.yaw, p.pitch);
    if direction == 4 {
        return Some(mat[4]);
    }
    let opposite = (direction + 2) % 4;
    let (x, z) = OFFSETS[direction];
    let behind = at(p.world, offset(p.position, -x, 0, -z)) == Some(mat[opposite]);
    let ahead = at(p.world, offset(p.position, x, 0, z)) == Some(mat[direction]);
    Some(mat[match_neighbor(direction, behind, ahead)])
}

pub(crate) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> bool {
    let Some(ids) = states() else {
        return true;
    };
    if !ids.mats[1].contains(&state) {
        return true;
    }
    // BambooMatCarpetBlock.canSurvive only requires a non-air block beneath it.
    at(world, offset(pos, 0, -1, 0)).is_some_and(|below| !ids.air.contains(&below))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_yaw_and_strict_downward_threshold() {
        assert_eq!(initial_facing(180.0, 70.0), 0);
        assert_eq!(initial_facing(-90.0, 0.0), 1);
        assert_eq!(initial_facing(0.0, 0.0), 2);
        assert_eq!(initial_facing(90.0, 0.0), 3);
        assert_eq!(initial_facing(180.0, 70.01), 4);
    }

    #[test]
    fn behind_neighbor_has_priority_over_matching_ahead() {
        for d in 0..4 {
            assert_eq!(match_neighbor(d, false, false), d);
            assert_eq!(match_neighbor(d, true, true), d);
            assert_eq!(match_neighbor(d, true, false), d);
            assert_eq!(match_neighbor(d, false, true), (d + 2) % 4);
        }
        assert_eq!(match_neighbor(4, false, true), 4);
    }
}
