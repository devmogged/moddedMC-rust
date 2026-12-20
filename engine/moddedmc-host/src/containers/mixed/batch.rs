//! All-or-nothing sided credits into a single passive vanilla machine inventory.
use super::{
    Handler, MixedDestination, NativeDelta, archive_insert, block_pos, decode_participant, items,
    settle_native, transfer_stacks, world,
};
use moddedmc_api::abi::{self, Pos, WorldRef};
use pumpkin_data::{BlockDirection, item_stack::ItemStack};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};

pub static TABLE: abi::MixedItemBatchV1 = abi::MixedItemBatchV1 {
    size: size_of::<abi::MixedItemBatchV1>(),
    compare,
};

pub(super) fn admitted(port: &super::ResolvedSlot) -> bool {
    let cell = port.cell();
    let id = cell.state.to_block().id;
    port.cells.len() == 1
        && [
            pumpkin_data::Block::BARREL.id,
            pumpkin_data::Block::CHEST.id,
            pumpkin_data::Block::TRAPPED_CHEST.id,
        ]
        .contains(&id)
        && matches!(
            cell.entity.resource_location(),
            "minecraft:barrel" | "minecraft:chest" | "minecraft:trapped_chest"
        )
}

pub(super) struct Credit {
    slot: u32,
    expected: ItemStack,
    offered: ItemStack,
}

impl Credit {
    fn decode(value: &abi::MixedItemCredit) -> Option<Self> {
        let (expected, offered) = transfer_stacks(value.expected, value.offered)?;
        Some(Self {
            slot: value.slot,
            expected,
            offered,
        })
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn compare(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    state: u32,
    require_empty: bool,
    credits: *const abi::MixedItemCredit,
    count: usize,
    participants: *const abi::ContentEntityEdit,
    cells: usize,
) -> bool {
    if raw.is_null()
        || !crate::content::in_world_tick(raw)
        || credits.is_null()
        || participants.is_null()
        || !(1..=27).contains(&count)
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells)
    {
        return false;
    }
    let Some(offset) = BlockDirection::all()
        .get(usize::from(face))
        .map(BlockDirection::to_offset)
    else {
        return false;
    };
    let (Some(world), Some(credits), Some(cells)) = (
        // SAFETY: the active serial caller lends this world for this call.
        unsafe { world(raw) },
        // SAFETY: the caller lends count descriptors; pointer and count were checked.
        unsafe { std::slice::from_raw_parts(credits, count) }
            .iter()
            .map(Credit::decode)
            .collect::<Option<Vec<_>>>(),
        // SAFETY: the caller lends cells descriptors; pointer and count were checked.
        unsafe { std::slice::from_raw_parts(participants, cells) }
            .iter()
            .map(decode_participant)
            .collect::<Option<Vec<_>>>(),
    ) else {
        return false;
    };
    if cells
        .iter()
        .any(|cell| !crate::content::owns_block_in_tick(raw, cell.expected.state))
    {
        return false;
    }
    if !cells.iter().any(|cell| {
        let p = cell.position.0;
        p.x.checked_sub(pos.x) == Some(offset.x)
            && p.y.checked_sub(pos.y) == Some(offset.y)
            && p.z.checked_sub(pos.z) == Some(offset.z)
    }) {
        return false;
    }
    // The resolved first slot pins the one eligible block; the remaining logical
    // indices are mapped on that same real handler inside the existing checkpoint.
    settle_native::<1>(
        world,
        block_pos(pos),
        state,
        face,
        credits[0].slot,
        &credits[0].expected,
        NativeDelta::Batch(&credits, require_empty),
        MixedDestination::Entities(&cells),
        None,
    )
}

pub(super) fn trial(
    handler: &Handler,
    credits: &[Credit],
    require_empty: bool,
    before: &NbtCompound,
    current: &[ItemStack],
    trial: &mut [ItemStack],
) -> Option<NbtCompound> {
    if current.len() != 27
        || (require_empty && current.iter().any(|stack| !stack.is_empty()))
        || !archive_insert::supported(before)
        || before.get_list("Items") != Some(items(current).as_slice())
    {
        return None;
    }
    let mut slots = 0_u32;
    for credit in credits {
        let physical = handler.slot(credit.slot)?;
        let bit = 1_u32.checked_shl(u32::try_from(physical).ok()?)?;
        if slots & bit != 0
            || !archive_insert::insert_delta(
                handler,
                physical,
                &credit.expected,
                &credit.offered,
                current,
                trial,
                true,
            )
        {
            return None;
        }
        slots |= bit;
    }
    let mut after = before.clone();
    after.put("Items", NbtTag::List(items(trial)));
    Some(after)
}
