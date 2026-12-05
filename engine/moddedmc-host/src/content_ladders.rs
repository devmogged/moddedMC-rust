//! Open trapdoor carriers have the same collision plane as a ladder.
use pumpkin_data::{
    Block, BlockStateId,
    block_properties::{BlockProperties, Half, LadderLikeProperties, OakTrapdoorLikeProperties},
};
use std::io;

use crate::content::RegisteredState;

pub const CARRIERS: [(&Block, &Block); 3] = [
    (&Block::WAXED_COPPER_TRAPDOOR, &Block::COPPER_TRAPDOOR),
    (
        &Block::WAXED_EXPOSED_COPPER_TRAPDOOR,
        &Block::EXPOSED_COPPER_TRAPDOOR,
    ),
    (
        &Block::WAXED_WEATHERED_COPPER_TRAPDOOR,
        &Block::WEATHERED_COPPER_TRAPDOOR,
    ),
];

// Open trapdoors have the same collision plane for both halves and powered
// values. Leave closed states to scaffolding and the oxidized pair to trapdoors.
// Preserve the first three allocations; the final slot is a shared empty model.
const SHARED_SLOT: usize = CARRIERS.len() * 4 - 1;

pub fn has_ladder_shape(states: &[RegisteredState]) -> bool {
    states.len() == Block::LADDER.states.len()
        && states.iter().all(|state| {
            state.physical.id.to_block() == &Block::LADDER
                && state.shape.is_empty()
                && state.properties.len() == 2
                && LadderLikeProperties::from_state_id(state.physical.id)
                    .to_props()
                    .iter()
                    .all(|prop| {
                        state
                            .properties
                            .get(prop.key_str())
                            .is_some_and(|value| value == prop.value_str())
                    })
        })
}

pub fn allocate(state: &mut RegisteredState, index: usize) -> (BlockStateId, BlockStateId) {
    let slot = index.min(SHARED_SLOT);
    if slot == SHARED_SLOT {
        let visual = &mut state.visual;
        visual.rotating_model = std::mem::take(&mut visual.model);
        visual.bounded = true;
        // Match the blockstate baker's rotations for the static item display.
        let (sx, cx) = (-f32::from(visual.x).to_radians() * 0.5).sin_cos();
        let (sy, cy) = (-f32::from(visual.y).to_radians() * 0.5).sin_cos();
        visual.orientation = [cy * sx, sy * cx, -sy * sx, cy * cx];
    }
    carrier_state(state.physical.id, slot)
}

fn carrier_state(physical: BlockStateId, slot: usize) -> (BlockStateId, BlockStateId) {
    let (carrier, replacement) = CARRIERS[slot % CARRIERS.len()];
    let ladder = LadderLikeProperties::from_state_id(physical);
    let mut props = OakTrapdoorLikeProperties::default(carrier);
    props.facing = ladder.facing;
    props.open = true;
    props.waterlogged = ladder.waterlogged;
    let variant = slot / CARRIERS.len();
    if variant & 1 != 0 {
        props.half = match props.half {
            Half::Top => Half::Bottom,
            Half::Bottom => Half::Top,
        };
    }
    if variant & 2 != 0 {
        props.powered = !props.powered;
    }
    (props.to_state_id(carrier), props.to_state_id(replacement))
}

pub fn reserve_carriers(
    registry: &mut pumpkin_data::content::Registry,
    definitions: &[pumpkin_data::content::BlockDefinition],
) -> io::Result<()> {
    for (carrier, replacement) in CARRIERS {
        if definitions.iter().any(|block| {
            block
                .states
                .iter()
                .any(|state| state.carrier.to_block() == carrier)
        }) {
            registry.reserve_climbable_carrier(carrier, replacement)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_ladder_carrier_keeps_the_ladder_plane_and_water() {
        let mut used = std::collections::HashSet::new();
        for slot in 0..=SHARED_SLOT {
            for state in Block::LADDER.states {
                let (carrier, replacement) = carrier_state(state.id, slot);
                assert!(used.insert(carrier), "duplicate ladder carrier");
                let state_bounds = |id: BlockStateId| {
                    id.to_state()
                        .get_block_collision_shapes()
                        .map(|bounds| (bounds.min, bounds.max))
                        .collect::<Vec<_>>()
                };
                assert_eq!(state_bounds(state.id), state_bounds(carrier));
                assert_eq!(state_bounds(state.id), state_bounds(replacement));
                assert_eq!(state.id.is_waterlogged(), carrier.is_waterlogged());
                assert_eq!(state.id.is_waterlogged(), replacement.is_waterlogged());
                assert!(OakTrapdoorLikeProperties::from_state_id(carrier).open);
            }
        }
    }
}
