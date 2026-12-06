//! Placement and client carriers for registered ladders.
use pumpkin_core::{
    block::{
        BlockBehaviour, BlockIsReplacing, CanPlaceAtArgs, GetStateForNeighborUpdateArgs,
        OnPlaceArgs,
        blocks::ladder::{LadderBlock, ladder_properties},
    },
    entity::EntityBase,
};
use pumpkin_data::{
    Block, BlockDirection, BlockStateId, HorizontalFacingExt,
    block_properties::{BlockProperties, Half, LadderLikeProperties, OakTrapdoorLikeProperties},
    fluid::Fluid,
    tag::RegistryKey,
    tag_overlay,
};
use pumpkin_world::tick::TickPriority;
use std::io;

use crate::{content::RegisteredState, content_pack::blockstate_orientation};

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

fn floats(block: &Block) -> bool {
    tag_overlay::contains(
        RegistryKey::Block,
        block.id.as_u16(),
        "moddedmc:floating_ladders",
    )
}

pub fn can_place_at(args: CanPlaceAtArgs<'_>) -> bool {
    floats(args.block) || LadderBlock.can_place_at(args)
}

pub fn on_place(args: OnPlaceArgs<'_>) -> BlockStateId {
    if !floats(args.block) {
        return LadderBlock.on_place(args);
    }
    let adjacent = matches!(
        args.replacing,
        BlockIsReplacing::None | BlockIsReplacing::Water(_)
    );
    let face =
        BlockDirection::try_from(args.use_item_on.face.0).unwrap_or(args.direction.opposite());
    if adjacent {
        let behind = args.position.offset(face.opposite().to_offset());
        let (block, state) = args.world.get_block_and_state_id(&behind);
        if block == args.block
            && ladder_properties(block, state)
                .is_some_and(|props| props.facing.to_block_direction() == face)
        {
            return BlockStateId::AIR;
        }
    }
    let mut props = LadderLikeProperties::default(&Block::LADDER);
    props.facing = face
        .to_horizontal_facing()
        .filter(|_| adjacent)
        .unwrap_or_else(|| args.player.get_entity().get_horizontal_facing().opposite());
    props.waterlogged = args.replacing.water_source();
    args.block
        .from_properties(&props.to_props())
        .to_state_id(args.block)
}

pub fn neighbor_update(args: GetStateForNeighborUpdateArgs<'_>) -> BlockStateId {
    if !floats(args.block) {
        return LadderBlock.get_state_for_neighbor_update(args);
    }
    if args.state_id.is_waterlogged() {
        args.world.schedule_fluid_tick(
            &Fluid::WATER,
            *args.position,
            Fluid::WATER.flow.tick_delay,
            TickPriority::Normal,
        );
    }
    args.state_id
}

pub fn allocate(state: &mut RegisteredState, index: usize) -> (BlockStateId, BlockStateId) {
    let slot = index.min(SHARED_SLOT);
    if slot == SHARED_SLOT {
        let visual = &mut state.visual;
        visual.rotating_model = std::mem::take(&mut visual.model);
        visual.bounded = true;
        // Match the blockstate baker's rotations for the static item display.
        visual.orientation = blockstate_orientation(visual.x, visual.y);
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
