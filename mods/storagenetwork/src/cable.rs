//! Cable state and collision from 1.13.2 BlockCable/ShapeBuilder.
//! All seven cable blocks share the connection geometry, but keep distinct
//! inventory roles and models.

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, BlockUpdate, Content, ContentEvent, NeighborShape, Placement,
        ShapeBox, State, World,
    },
};
use std::{collections::HashMap, sync::OnceLock};

use crate::{Runtime, blocks, topology};

pub const ID: &str = "storagenetwork:kabel";

pub fn texture_kind(id: &str) -> Option<&'static str> {
    Some(match id {
        ID => "item",
        "storagenetwork:storage_kabel" => "storage",
        "storagenetwork:filter_kabel" => "filter",
        "storagenetwork:import_kabel" => "import",
        "storagenetwork:import_filter_kabel" => "importfilter",
        "storagenetwork:export_kabel" => "export",
        "storagenetwork:process_kabel" => "process",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CableState {
    cables: u8,
    inventory: Option<u8>,
    wet: bool,
}

impl CableState {
    fn all() -> impl Iterator<Item = Self> {
        (0..64).flat_map(|cables| {
            std::iter::once(None)
                .chain(
                    (0..6)
                        .filter(move |face| cables & (1 << face) == 0)
                        .map(Some),
                )
                .flat_map(move |inventory| {
                    [false, true].map(move |wet| Self {
                        cables,
                        inventory,
                        wet,
                    })
                })
        })
    }

    fn properties(self) -> String {
        let mut parts: Vec<_> = blocks::FACING
            .iter()
            .enumerate()
            .map(|(face, name)| {
                let connection = if self.inventory == Some(face as u8) {
                    "inventory"
                } else if self.cables & (1 << face) != 0 {
                    "cable"
                } else {
                    "none"
                };
                format!("{name}={connection}")
            })
            .collect();
        parts.push(format!("waterlogged={}", self.wet));
        parts.join(",")
    }

    fn arms(self) -> u8 {
        self.cables | self.inventory.map_or(0, |face| 1 << face)
    }

    fn state(self, content: Content, id: &str) -> Option<u32> {
        content.state(&format!("{id}[{}]", self.properties()))
    }
}

fn shape(arms: u8) -> Vec<ShapeBox> {
    let mut boxes = vec![ShapeBox {
        min: [6; 3],
        max: [10; 3],
    }];
    for (face, &(x, y, z)) in topology::FACES.iter().enumerate() {
        if arms & (1 << face) == 0 {
            continue;
        }
        let mut arm = ShapeBox {
            min: [6; 3],
            max: [10; 3],
        };
        for (axis, direction) in [x, y, z].into_iter().enumerate() {
            if direction < 0 {
                arm.min[axis] = 0;
                arm.max[axis] = 6;
            } else if direction > 0 {
                arm.min[axis] = 10;
                arm.max[axis] = 16;
            }
        }
        boxes.push(arm);
    }
    boxes
}

pub fn register(
    content: Content,
    registry: &mut Registry<'_>,
    def: blocks::Definition,
) -> Result<(), RegistrationError> {
    let texture = texture_kind(def.id).ok_or(RegistrationError::InvalidDefinition)?;
    let model_kind = if texture == "item" { "cable" } else { texture };
    let rows: Vec<_> = CableState::all()
        .map(|state| {
            (
                state.properties(),
                format!("minecraft:iron_chain[axis=y,waterlogged={}]", state.wet),
                format!("storagenetwork:block/native_{model_kind}_{}", state.arms()),
                shape(state.arms()),
            )
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(properties, physical, model, shape)| State {
            properties,
            physical,
            model,
            shape,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
        })
        .collect();
    let item_model = format!(
        "storagenetwork:item/{}",
        def.id.strip_prefix("storagenetwork:").unwrap()
    );
    content.add_block(
        registry,
        &Block {
            id: def.id,
            display_name: def.label,
            entity: def.id,
            item_model: &item_model,
            states: &states,
        },
        Some(blocks::placed),
    )?;
    content.set_block_material(
        registry,
        def.id,
        &BlockMaterial {
            template: "minecraft:iron_chain",
            hardness: Some(0.2),
            map_color: None,
        },
    )
}

fn decode(content: Content, state: u32) -> Option<(blocks::Definition, CableState)> {
    static STATES: OnceLock<HashMap<u32, (blocks::Definition, CableState)>> = OnceLock::new();
    STATES
        .get_or_init(|| {
            blocks::BLOCKS
                .iter()
                .copied()
                .filter(|def| texture_kind(def.id).is_some())
                .flat_map(|def| {
                    CableState::all()
                        .filter_map(move |s| Some((s.state(content, def.id)?, (def, s))))
                })
                .collect()
        })
        .get(&state)
        .copied()
}

pub fn kind(content: Content, state: u32) -> Option<(blocks::Definition, u8)> {
    let (def, state) = decode(content, state)?;
    // Six is deliberately not a direction. A detached endpoint has no
    // selected inventory, and callers must not treat it as a down-facing one.
    Some((def, state.inventory.unwrap_or(6)))
}

fn connections(api: Runtime, world: World<'_>, position: Pos, previous: CableState) -> CableState {
    let mut cable_mask = 0;
    let mut inventory_mask = 0;
    for face in 0..6 {
        let Some(at) = topology::neighbor(position, face) else {
            continue;
        };
        let mut state = [content::UNLOADED_STATE];
        if !world.read(&[at], &mut state) || state[0] == content::UNLOADED_STATE {
            // Unloaded neighbors are unknown, not air. Retain the persisted arm.
            cable_mask |= previous.cables & (1 << face);
            if previous.inventory == Some(face) {
                inventory_mask |= 1 << face;
            }
            continue;
        }
        if blocks::kind(api.content, state[0]).is_some() {
            cable_mask |= 1 << face;
        } else if api.containers.at(world, at, face ^ 1).is_some() {
            inventory_mask |= 1 << face;
        }
    }
    CableState {
        cables: cable_mask,
        inventory: previous
            .inventory
            .filter(|face| inventory_mask & (1 << face) != 0)
            .or_else(|| (0..6).find(|face| inventory_mask & (1 << face) != 0)),
        wet: previous.wet,
    }
}

pub(crate) fn place(ctx: Placement<'_>) -> Option<u32> {
    let api = *crate::RUNTIME.get()?;
    let (def, _) = decode(api.content, ctx.state)?;
    let state = CableState {
        wet: ctx.world.fluid_id(ctx.position).as_deref() == Some("minecraft:water"),
        ..CableState::default()
    };
    connections(api, ctx.world, ctx.position, state).state(api.content, def.id)
}

pub fn neighbor_shape(query: NeighborShape<'_>) -> Option<u32> {
    let api = *crate::RUNTIME.get()?;
    let (def, previous) = decode(api.content, query.state)?;
    let next = connections(api, query.world, query.position, previous);
    (next != previous)
        .then(|| next.state(api.content, def.id))
        .flatten()
}

/// Chunk loading and command placement can bypass player placement. Refresh each
/// affected cable once, preserving its water and selected inventory arm.
pub fn refresh(api: Runtime, world: World<'_>, events: &[ContentEvent]) {
    let mut positions = std::collections::HashSet::new();
    for event in events {
        if event.reason == content::UNLOADED {
            continue;
        }
        positions.insert(event.position);
        for face in 0..6 {
            positions.extend(topology::neighbor(event.position, face));
        }
    }
    for position in positions {
        let mut raw = [content::UNLOADED_STATE];
        if !world.read(&[position], &mut raw) {
            continue;
        }
        let Some((def, previous)) = decode(api.content, raw[0]) else {
            continue;
        };
        let next = connections(api, world, position, previous);
        if next != previous
            && let Some(state) = next.state(api.content, def.id)
        {
            world.write(&[BlockUpdate {
                position,
                state,
                flags: content::UPDATE_ALL,
            }]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_reachable_unblocked_states_are_unique_and_keep_one_inventory() {
        let states: Vec<_> = CableState::all().collect();
        assert_eq!(states.len(), 512);
        let selectors: std::collections::HashSet<_> =
            states.iter().map(|s| s.properties()).collect();
        assert_eq!(selectors.len(), states.len());
        assert_eq!(states[0], CableState::default());
        for state in states {
            if let Some(face) = state.inventory {
                assert_eq!(state.cables & (1 << face), 0);
                assert_eq!(state.properties().matches("inventory").count(), 1);
            }
            assert_eq!(
                shape(state.arms()).len(),
                1 + state.arms().count_ones() as usize
            );
        }
    }

    #[test]
    fn each_released_cable_uses_its_own_model_family_and_shared_geometry() {
        let cable_kinds: Vec<_> = blocks::BLOCKS
            .iter()
            .filter_map(|def| texture_kind(def.id).map(|kind| (def, kind)))
            .collect();
        assert_eq!(cable_kinds.len(), 7);
        let textures: std::collections::HashSet<_> =
            cable_kinds.iter().map(|(_, texture)| texture).collect();
        assert_eq!(textures.len(), 7);
        assert_eq!(
            cable_kinds
                .iter()
                .filter(|(def, _)| def.role.endpoint())
                .count(),
            6
        );
    }

    #[test]
    fn arms_match_original_center_and_reach_the_correct_faces() {
        let boxes = shape(0b11_1111);
        assert_eq!(boxes[0].min, [6; 3]);
        assert_eq!(boxes[0].max, [10; 3]);
        for (face, &(x, y, z)) in topology::FACES.iter().enumerate() {
            let arm = boxes[face + 1];
            for (axis, direction) in [x, y, z].into_iter().enumerate() {
                assert_eq!(
                    (arm.min[axis], arm.max[axis]),
                    match direction {
                        -1 => (0, 6),
                        1 => (10, 16),
                        _ => (6, 10),
                    }
                );
            }
        }
    }
}
