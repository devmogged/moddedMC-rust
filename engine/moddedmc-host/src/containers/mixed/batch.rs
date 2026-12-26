//! All-or-nothing sided credits into a passive vanilla machine inventory.
use super::{
    Handler, MixedDestination, NativeDelta, ResolvedSlot, archive_insert, block_pos,
    commit_item_edits, decode_participant, items, resolve, settle_native, transfer_stacks,
    with_mixed_destination, world,
};
use moddedmc_api::abi::{self, Pos, WorldRef};
use pumpkin_core::world::World;
use pumpkin_data::{Block, BlockDirection, item_stack::ItemStack};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::position::BlockPos;

pub static TABLE: abi::MixedItemBatchV1 = abi::MixedItemBatchV1 {
    size: size_of::<abi::MixedItemBatchV1>(),
    compare: compare::<false>,
};

pub static TABLE_V2: abi::MixedItemBatchV2 = abi::MixedItemBatchV2 {
    size: size_of::<abi::MixedItemBatchV2>(),
    compare: compare::<true>,
};

pub static ADJACENT_TABLE: abi::AdjacentMixedItemBatchV1 = abi::AdjacentMixedItemBatchV1 {
    size: size_of::<abi::AdjacentMixedItemBatchV1>(),
    compare: compare_faces::<false>,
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
unsafe extern "C" fn compare<const PAIRED: bool>(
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
    // SAFETY: the original v1/v2 contract lends the same bounded arrays;
    // the old receiver and contact directions must still be identical.
    unsafe {
        compare_faces::<PAIRED>(
            raw,
            pos,
            face,
            face,
            state,
            require_empty,
            credits,
            count,
            participants,
            cells,
        )
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn compare_faces<const PAIRED: bool>(
    raw: WorldRef,
    pos: Pos,
    contact_face: u8,
    face: u8,
    state: u32,
    require_empty: bool,
    credits: *const abi::MixedItemCredit,
    count: usize,
    participants: *const abi::ContentEntityEdit,
    cells: usize,
) -> bool {
    if face >= 6
        || raw.is_null()
        || !crate::content::in_world_tick(raw)
        || credits.is_null()
        || participants.is_null()
        || !(1..=if PAIRED { 54 } else { 27 }).contains(&count)
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells)
    {
        return false;
    }
    let Some(offset) = BlockDirection::all()
        .get(usize::from(contact_face))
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
    let pos = block_pos(pos);
    let destination = MixedDestination::Entities(&cells);
    if PAIRED {
        let Some(port) = resolve(world, pos, state, face, 0, 1) else {
            return false;
        };
        if port.cells.len() == 2 {
            return compare_pair(world, pos, port, credits, require_empty, destination);
        }
        if credits.len() > 27 {
            return false;
        }
    }
    // The resolved first slot pins the one eligible block; the remaining logical
    // indices are mapped on that same real handler inside the existing checkpoint.
    settle_native::<1>(
        world,
        pos,
        state,
        face,
        credits[0].slot,
        &credits[0].expected,
        NativeDelta::Batch(&credits, require_empty),
        destination,
        None,
    )
}

fn compare_pair(
    world: &World,
    position: BlockPos,
    port: ResolvedSlot,
    credits: Vec<Credit>,
    require_empty: bool,
    destination: MixedDestination<'_>,
) -> bool {
    let positions = port.positions();
    if !positions.contains(&position)
        || !port.cells.iter().all(|cell| {
            matches!(cell.state.to_block().id, id if id == Block::CHEST.id || id == Block::TRAPPED_CHEST.id)
                && matches!(cell.entity.resource_location(), "minecraft:chest" | "minecraft:trapped_chest")
        })
    {
        return false;
    }
    let Some([right, left]) = split_pair(port, credits) else {
        return false;
    };
    let applied = with_mixed_destination(
        world,
        &positions,
        destination,
        |server, dimension, _, checkpoints, mut edits, content| {
            let [right_checkpoint, left_checkpoint] = checkpoints else {
                return false;
            };
            // Both physical inventory locks remain held through retirement of the existing
            // native+content decision. The slot namespace remains a single chest, not two offers.
            right.0.with_edit(
                world,
                server,
                dimension,
                std::slice::from_ref(right_checkpoint),
                ItemStack::EMPTY,
                NativeDelta::Batch(&right.1, require_empty),
                content,
                |first, first_storage| {
                    left.0.with_edit(
                        world,
                        server,
                        dimension,
                        std::slice::from_ref(left_checkpoint),
                        ItemStack::EMPTY,
                        NativeDelta::Batch(&left.1, require_empty),
                        first_storage,
                        |second, storage| {
                            for edit in [first, second] {
                                if edit.before != edit.after {
                                    edits.push(edit);
                                }
                            }
                            commit_item_edits(world, edits, storage)
                        },
                    )
                },
            )
        },
    );
    if applied {
        right.0.handler.container.mark_dirty();
        left.0.handler.container.mark_dirty();
    }
    applied
}

fn split_pair(
    port: ResolvedSlot,
    credits: Vec<Credit>,
) -> Option<[(ResolvedSlot, Vec<Credit>); 2]> {
    let mut credits_by_half = [Vec::new(), Vec::new()];
    for mut credit in credits {
        let half = usize::try_from(credit.slot / 27).ok()?;
        credit.slot %= 27;
        credits_by_half.get_mut(half)?.push(credit);
    }
    let mut cells = port.cells.into_iter();
    let [right, left] = credits_by_half;
    let one_half = |cell: super::NativeCell, credits| {
        let handler = Handler {
            container: cell.entity.clone().get_container()?,
            side: port.handler.side,
        };
        (handler.slots() == 27).then_some((
            ResolvedSlot {
                cells: vec![cell],
                index: 0,
                handler,
                physical: 0,
            },
            credits,
        ))
    };
    Some([
        one_half(cells.next()?, right)?,
        one_half(cells.next()?, left)?,
    ])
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
    let mut slots = 0u32;
    for credit in credits {
        let physical = handler.slot(credit.slot)?;
        let bit = 1u32.checked_shl(u32::try_from(physical).ok()?)?;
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
