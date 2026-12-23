//! Real native Campfire recipe admission; never a generic writable inventory.
use moddedmc_api::abi::{self, Pos, Str, WorldRef};
use pumpkin_core::block::entities::campfire::CampfireBlockEntity;
use pumpkin_data::BlockStateId;

use crate::{
    content::{block_pos, owns_block_in_tick, world},
    menu_checkpoint::transfer::block::{decode_participant, settle_campfire_input},
    stacks::read_exact_stack,
};

pub static INTERFACE: abi::CampfireInputsV1 = abi::CampfireInputsV1 {
    size: size_of::<abi::CampfireInputsV1>(),
    matches,
    accepts,
    insert,
};

fn decode_state(state: u32) -> Option<BlockStateId> {
    BlockStateId::from_runtime_id(state).filter(|&state| CampfireBlockEntity::is_campfire(state))
}

unsafe extern "C" fn matches(state: u32) -> bool {
    decode_state(state).is_some()
}

unsafe extern "C" fn accepts(raw: WorldRef, pos: Pos, state: u32, offered: Str) -> bool {
    // SAFETY: the world and exact stack are borrowed for this read.
    let (Some(world), Some(state), Some(stack)) = (
        unsafe { world(raw) },
        decode_state(state),
        read_exact_stack(offered),
    ) else {
        return false;
    };
    let pos = block_pos(pos);
    world.get_block_state_id_if_loaded(&pos) == Some(state)
        && world.get_block_entity(&pos).is_some_and(|entity| {
            entity
                .as_any()
                .downcast_ref::<CampfireBlockEntity>()
                .is_some_and(|campfire| campfire.accepts_cooking_input(world, &stack))
        })
}

unsafe extern "C" fn insert(
    raw: WorldRef,
    pos: Pos,
    state: u32,
    offered: Str,
    participant: *const abi::ContentEntityEdit,
) -> bool {
    // SAFETY: the world and initialized participant are borrowed until return.
    let (Some(world), Some(state), Some(stack), Some(cell)) = (
        unsafe { world(raw) },
        decode_state(state),
        read_exact_stack(offered),
        unsafe { participant.as_ref() }.and_then(decode_participant),
    ) else {
        return false;
    };
    let pos = block_pos(pos);
    pos != cell.position
        && owns_block_in_tick(raw, cell.expected.state)
        && settle_campfire_input(world, pos, state, &stack, cell)
}
