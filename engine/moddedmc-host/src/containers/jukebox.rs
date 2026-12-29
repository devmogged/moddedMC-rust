//! Exact native record slot, shared with the paying machine's content cell.
use moddedmc_api::abi::{self, Pos, Sink, Str, WorldRef};
use pumpkin_core::block::entities::jukebox::JukeboxBlockEntity;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::{Block, BlockStateId, block_properties::JukeboxLikeProperties};
use pumpkin_nbt::Nbt;

use crate::{
    content::{block_pos, owns_block_in_tick, world},
    menu_checkpoint::transfer::block::{decode_participant, settle_jukebox_record},
    stacks::read_exact_stack,
};

pub static INTERFACE: abi::JukeboxRecordsV1 = abi::JukeboxRecordsV1 {
    size: size_of::<abi::JukeboxRecordsV1>(),
    inspect,
    compare,
};

fn decode_state(state: u32) -> Option<BlockStateId> {
    BlockStateId::from_runtime_id(state)
        .filter(|state| state.is_vanilla() && state.to_block() == &Block::JUKEBOX)
}

fn decode_record(record: Str) -> Option<ItemStack> {
    if record.len == 0 {
        return Some(ItemStack::EMPTY.clone());
    }
    read_exact_stack(record).filter(JukeboxBlockEntity::accepts_record)
}

unsafe extern "C" fn inspect(
    raw: WorldRef,
    pos: Pos,
    state: u32,
    offered: Str,
    sink: Sink,
) -> bool {
    // SAFETY: the world and output sink are borrowed for this one read.
    let (Some(world), Some(state)) = (unsafe { world(raw) }, decode_state(state)) else {
        return false;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos) != Some(state) {
        return false;
    }
    let Some(record) = world.get_block_entity(&pos).and_then(|entity| {
        entity
            .as_any()
            .downcast_ref::<JukeboxBlockEntity>()
            .map(JukeboxBlockEntity::get_the_item)
    }) else {
        return false;
    };
    if JukeboxLikeProperties::from_state_id(state).has_record == record.is_empty() {
        return false;
    }
    if offered.len != 0 {
        return record.is_empty() && decode_record(offered).is_some();
    }
    if record.is_empty() {
        return true;
    }
    let Some(record) = record.to_nbt() else {
        return false;
    };
    let bytes = Nbt::from(record).write_canonical();
    // SAFETY: the sink copies the exact native saved record during the call.
    unsafe { (sink.put)(sink.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn compare(
    raw: WorldRef,
    pos: Pos,
    state: u32,
    before: Str,
    after: Str,
    participant: *const abi::ContentEntityEdit,
) -> bool {
    // SAFETY: the world and initialized participant are borrowed until return.
    let (Some(world), Some(state), Some(before), Some(after), Some(cell)) = (
        unsafe { world(raw) },
        decode_state(state),
        decode_record(before),
        decode_record(after),
        unsafe { participant.as_ref() }.and_then(decode_participant),
    ) else {
        return false;
    };
    let pos = block_pos(pos);
    if before.is_empty() == after.is_empty()
        || pos == cell.position
        || !owns_block_in_tick(raw, cell.expected.state)
    {
        return false;
    }
    settle_jukebox_record(world, pos, state, &before, &after, cell)
}
