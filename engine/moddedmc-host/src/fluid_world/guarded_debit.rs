//! A deliberate full source debit guarded by exact, unchanged policy cells.
use crate::{
    content,
    menu_checkpoint::transfer::block::{decode_guard, settle_guarded_source_debit},
};
use moddedmc_api::abi::{self, Pos, Str, WorldRef};
use pumpkin_data::{Block, BlockStateId};

pub static TABLE: abi::GuardedFluidSourceDebitV1 = abi::GuardedFluidSourceDebitV1 {
    size: size_of::<abi::GuardedFluidSourceDebitV1>(),
    drain,
};

/// Only the complete standalone source block may become air. Never a flowing cell,
/// waterlogged block, cauldron, container, or a mod's custom pickup callback.
fn literal_source(id: &str) -> Option<BlockStateId> {
    match id {
        super::WATER => Some(Block::WATER.default_state.id),
        super::LAVA => Some(Block::LAVA.default_state.id),
        _ => Some(
            content::plain_registered_bucket_source(id)?
                .default_state()
                .block_state_id,
        ),
    }
}

unsafe extern "C" fn drain(
    raw: WorldRef,
    position: Pos,
    state: u32,
    fluid: Str,
    guards: *const abi::OutputCellGuard,
    count: usize,
) -> bool {
    if raw.is_null()
        || guards.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || !(1..=1024).contains(&fluid.len)
        || fluid.ptr.is_null()
    {
        return false;
    }
    // SAFETY: the caller lends a live world, bounded id and this many descriptors synchronously.
    let (Some(world), id, guards) = (unsafe {
        (
            content::world(raw),
            fluid.str(),
            std::slice::from_raw_parts(guards, count),
        )
    }) else {
        return false;
    };
    let position = content::block_pos(position);
    let Some(source) = literal_source(id) else {
        return false;
    };
    if source.as_u32() != state || world.get_block_state_id_if_loaded(&position) != Some(source) {
        return false;
    }
    let Some(cells) = guards.iter().map(decode_guard).collect::<Option<Vec<_>>>() else {
        return false;
    };
    let Ok(changes) = settle_guarded_source_debit(world, &cells, position, source) else {
        return false;
    };
    for change in changes {
        change.publish(world);
    }
    true
}
