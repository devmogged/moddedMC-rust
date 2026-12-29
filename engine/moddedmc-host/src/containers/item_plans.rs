//! Native container item plan, snapshot and capacity callbacks.

use std::ffi::c_void;

use super::{
    Block, BlockDirection, CONTENT_AUTOMATION, Cell, ContentHandler, ItemStack, NO_FACE, Nbt,
    PlannedEntity, PlannedExtraction, Pos, Sink, Str, WorldRef, abi, block_pos,
    collect_extract_plan, collect_plan, content_handler, dispatch_content, read_stack, world,
};

pub static ITEM_PLANS: abi::ContainerItemPlansV1 = abi::ContainerItemPlansV1 {
    size: size_of::<abi::ContainerItemPlansV1>(),
    insert: plan_item_insert,
    extract: plan_item_extract,
};

pub static ITEM_SNAPSHOTS: abi::ContainerItemPlansV2 = abi::ContainerItemPlansV2 {
    base: abi::ContainerItemPlansV1 {
        size: size_of::<abi::ContainerItemPlansV2>(),
        insert: plan_item_insert,
        extract: plan_item_extract,
    },
    register_snapshot_view: crate::content::add_item_snapshot_view,
    view_snapshot: view_item_snapshot,
    insert_snapshot: insert_item_snapshot,
    extract_snapshot: extract_item_snapshot,
};

pub static ITEM_CAPACITY: abi::ContainerItemPlansV3 = abi::ContainerItemPlansV3 {
    base: abi::ContainerItemPlansV2 {
        base: abi::ContainerItemPlansV1 {
            size: size_of::<abi::ContainerItemPlansV3>(),
            insert: plan_item_insert,
            extract: plan_item_extract,
        },
        register_snapshot_view: crate::content::add_item_snapshot_view,
        view_snapshot: view_item_snapshot,
        insert_snapshot: insert_item_snapshot,
        extract_snapshot: extract_item_snapshot,
    },
    register_capacity: crate::content::add_item_snapshot_capacity,
    capacity: capacity_snapshot,
};

struct SnapshotView {
    rows: std::collections::BTreeMap<u32, Vec<u8>>,
    bytes: usize,
    invalid: bool,
}

unsafe extern "C" fn collect_snapshot_view(ctx: *mut c_void, slot: u64, stack: Str) {
    // SAFETY: the provider borrows this collector for the duration of one pure call.
    let page = unsafe { &mut *ctx.cast::<SnapshotView>() };
    let bytes = page.bytes.saturating_add(stack.len);
    if page.invalid
        || slot >= u64::from(abi::MAX_CONTAINER_PAGE_SLOTS)
        || bytes > abi::MAX_BLOCK_ENTITY_BYTES
        || page.rows.contains_key(&(slot as u32))
        || read_stack(stack).is_none_or(|item| item.is_empty())
    {
        page.invalid = true;
        return;
    }
    // SAFETY: the decoder above checked bounds and the callback lends these bytes.
    page.rows
        .insert(slot as u32, unsafe { stack.bytes() }.to_vec());
    page.bytes = bytes;
}

fn snapshot_provider(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    state: u32,
    incarnation: u64,
    expected: Str,
    access: crate::content::hopper_snapshots::Access,
) -> Option<(&'static Block, BlockDirection, abi::ContainerSnapshotViewFn)> {
    if incarnation == 0
        || CONTENT_AUTOMATION.with(Cell::get)
        || expected.ptr.is_null()
        || !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&expected.len)
    {
        return None;
    }
    // SAFETY: the SDK keeps the target world and exact snapshot live for this call.
    let world = unsafe { world(raw) }?;
    if world.level.cancel_token.is_cancelled() {
        return None;
    }
    let pos = block_pos(pos);
    let native = world.get_block_state_id_if_loaded(&pos)?;
    let block = native.to_block();
    if native.as_u32() != state
        || !(crate::content::cross_mod_snapshot(world, block.id)
            || (face < NO_FACE
                && crate::content::hopper_snapshots::permits(world, block.id, access)))
    {
        return None;
    }
    let callback = crate::content::item_snapshot_view(block)?;
    let side = if face == NO_FACE {
        BlockDirection::Down
    } else {
        *BlockDirection::all().get(usize::from(face))?
    };
    let (live, identity, nbt) = world.content_entity_snapshot(&pos)?;
    // SAFETY: length and pointer were checked and bytes are borrowed by this call.
    let expected = unsafe { expected.bytes() };
    if live != native || identity != incarnation || Nbt::from(nbt).write_canonical() != expected {
        return None;
    }
    Some((block, side, callback))
}

unsafe extern "C" fn capacity_snapshot(
    witness: *const abi::ItemCapacityWitness,
    offered: Str,
) -> i32 {
    // SAFETY: the SDK lends the exact bounded witness for the duration of this call.
    let Some(witness) = (unsafe { witness.as_ref() }) else {
        return abi::SNAPSHOT_CAPACITY_UNKNOWN;
    };
    let Some(offered) = crate::stacks::read_exact_stack(offered) else {
        return abi::SNAPSHOT_CAPACITY_UNKNOWN;
    };
    item_capacity_probe(witness, &offered).map_or(abi::SNAPSHOT_CAPACITY_UNKNOWN, |probe| probe())
}

/// Prepare a pure input quote against an existing immutable provider opt-in.
/// The settlement reruns it while the exact original cell is pinned.
pub fn item_capacity_probe<'a>(
    witness: &'a abi::ItemCapacityWitness,
    offered: &ItemStack,
) -> Option<impl FnOnce() -> i32 + 'a> {
    if offered.is_empty() || witness.face >= NO_FACE {
        return None;
    }
    let (block, side, _) = snapshot_provider(
        witness.world,
        witness.position,
        witness.face,
        witness.state,
        witness.incarnation,
        witness.expected,
        crate::content::hopper_snapshots::Access::Capacity,
    )?;
    let callback = crate::content::item_snapshot_capacity(block)?;
    let mut unit = offered.clone();
    unit.item_count = 1;
    let unit = Nbt::from(unit.to_nbt()?).write_canonical();
    Some(move || {
        // SAFETY: only exact saved NBT and one bounded unit are borrowed synchronously.
        let result = dispatch_content(|| unsafe {
            callback(
                witness.state,
                side.to_index(),
                witness.expected,
                Str::new(&unit),
            )
        });
        match result {
            abi::SNAPSHOT_CAPACITY_ACCEPTS_ONE | abi::SNAPSHOT_CAPACITY_FULL => result,
            _ => abi::SNAPSHOT_CAPACITY_UNKNOWN,
        }
    })
}

unsafe extern "C" fn view_item_snapshot(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    state: u32,
    incarnation: u64,
    expected: Str,
    out: Sink,
) -> i32 {
    let Some((_, side, callback)) = snapshot_provider(
        raw,
        pos,
        face,
        state,
        incarnation,
        expected,
        crate::content::hopper_snapshots::Access::View,
    ) else {
        return -1;
    };
    let Some((count, rows)) = snapshot_rows(state, side, expected, callback) else {
        return -1;
    };
    for (slot, bytes) in rows {
        // SAFETY: the validated rows are borrowed for each synchronous call.
        unsafe { (out.put)(out.ctx, u64::from(slot), Str::new(&bytes)) };
    }
    count
}

pub(super) fn snapshot_rows(
    state: u32,
    side: BlockDirection,
    expected: Str,
    callback: abi::ContainerSnapshotViewFn,
) -> Option<(i32, std::collections::BTreeMap<u32, Vec<u8>>)> {
    let mut result = SnapshotView {
        rows: std::collections::BTreeMap::new(),
        bytes: 0,
        invalid: false,
    };
    let sink = Sink {
        ctx: (&raw mut result).cast(),
        put: collect_snapshot_view,
    };
    // SAFETY: only the exact NBT image and synchronous bounded sink are supplied.
    let count = dispatch_content(|| unsafe { callback(state, side.to_index(), expected, sink) });
    ((0..=abi::MAX_CONTAINER_PAGE_SLOTS as i32).contains(&count)
        && !result.invalid
        && result
            .rows
            .last_key_value()
            .is_none_or(|(slot, _)| *slot < count as u32))
    .then_some((count, result.rows))
}

unsafe extern "C" fn insert_item_snapshot(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    state: u32,
    incarnation: u64,
    expected: Str,
    offered: Str,
    out: Sink,
) -> bool {
    let Some((block, side, _)) = snapshot_provider(
        raw,
        pos,
        face,
        state,
        incarnation,
        expected,
        crate::content::hopper_snapshots::Access::Insert(offered),
    ) else {
        return false;
    };
    crate::content::item_insert_plan(block)
        .is_some_and(|callback| quote_item_insert(state, side, expected, offered, callback, &out))
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn extract_item_snapshot(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    state: u32,
    incarnation: u64,
    slot: u32,
    count: u8,
    expected: Str,
    out: Sink,
) -> bool {
    if slot >= abi::MAX_CONTAINER_PAGE_SLOTS || count == 0 {
        return false;
    }
    let Some((block, side, _)) = snapshot_provider(
        raw,
        pos,
        face,
        state,
        incarnation,
        expected,
        crate::content::hopper_snapshots::Access::Extract(count),
    ) else {
        return false;
    };
    crate::content::item_extract_plan(block).is_some_and(|callback| {
        quote_item_extract(state, side, slot, count, expected, callback, &out)
    })
}

fn item_plan_handler(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    state: u32,
    expected: Str,
) -> Option<ContentHandler> {
    if expected.len == 0 || expected.len > abi::MAX_BLOCK_ENTITY_BYTES || expected.ptr.is_null() {
        return None;
    }
    let handler = content_handler(raw, pos, face)?;
    (handler.state.as_u32() == state).then_some(handler)
}

unsafe extern "C" fn plan_item_insert(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    state: u32,
    expected: Str,
    stack: Str,
    out: Sink,
) -> bool {
    let Some(handler) = item_plan_handler(raw, pos, face, state, expected) else {
        return false;
    };
    if !handler.input {
        return false;
    }
    crate::content::item_insert_plan(Block::from_state_id(handler.state)).is_some_and(|callback| {
        quote_item_insert(state, handler.face, expected, stack, callback, &out)
    })
}

fn quote_item_insert(
    state: u32,
    face: BlockDirection,
    expected: Str,
    stack: Str,
    callback: abi::ContainerInsertPlanFn,
    out: &Sink,
) -> bool {
    let Some(offered) = read_stack(stack)
        .filter(|stack| !stack.is_empty() && stack.item_count <= stack.get_max_stack_size())
    else {
        return false;
    };
    let Some(one) = offered.copy_with_count(1).to_nbt() else {
        return false;
    };
    let one = Nbt::from(one).write_canonical();
    // SAFETY: both quote entrypoints checked the exact input borrow.
    let mut bytes = unsafe { expected.bytes() }.to_vec();
    for _ in 0..offered.item_count {
        let mut plan = PlannedEntity::default();
        let sink = Sink {
            ctx: (&raw mut plan).cast(),
            put: collect_plan,
        };
        // SAFETY: the bounded inputs and synchronous sink are borrowed.
        let accepted = dispatch_content(|| unsafe {
            callback(
                state,
                face.to_index(),
                Str::new(&bytes),
                Str::new(&one),
                sink,
            )
        });
        let Some(next) = plan
            .bytes
            .filter(|bytes| accepted && !plan.invalid && crate::content::read_nbt(bytes).is_some())
        else {
            return false;
        };
        bytes = next;
    }
    // SAFETY: the result bytes remain live through the synchronous sink.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn plan_item_extract(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    state: u32,
    slot: u32,
    amount: u8,
    expected: Str,
    out: Sink,
) -> bool {
    let Some(handler) = item_plan_handler(raw, pos, face, state, expected) else {
        return false;
    };
    if slot >= handler.outputs || amount == 0 {
        return false;
    }
    crate::content::item_extract_plan(Block::from_state_id(handler.state)).is_some_and(|callback| {
        quote_item_extract(state, handler.face, slot, amount, expected, callback, &out)
    })
}

pub(super) fn quote_item_extract(
    state: u32,
    face: BlockDirection,
    slot: u32,
    amount: u8,
    expected: Str,
    callback: abi::ContainerExtractPlanFn,
    out: &Sink,
) -> bool {
    // SAFETY: both quote entrypoints checked the exact input borrow.
    let mut entity = unsafe { expected.bytes() }.to_vec();
    let mut total: Option<ItemStack> = None;
    for _ in 0..amount {
        let mut plan = PlannedExtraction::default();
        let sink = Sink {
            ctx: (&raw mut plan).cast(),
            put: collect_extract_plan,
        };
        // SAFETY: the bounded input and synchronous sink are borrowed.
        let accepted = dispatch_content(|| unsafe {
            callback(state, face.to_index(), slot, Str::new(&entity), sink)
        });
        if !accepted {
            break;
        }
        let (Some(next), Some(stack)) = (plan.entity.bytes, plan.stack) else {
            return false;
        };
        let Some(stack) =
            read_stack(Str::new(&stack)).filter(|stack| !stack.is_empty() && stack.item_count == 1)
        else {
            return false;
        };
        if plan.entity.invalid || crate::content::read_nbt(&next).is_none() {
            return false;
        }
        if let Some(total) = &mut total {
            if !total.are_items_and_components_equal(&stack)
                || total.item_count >= total.get_max_stack_size()
            {
                break;
            }
            total.increment(1);
        } else {
            total = Some(stack);
        }
        entity = next;
    }
    let Some(stack) = total.and_then(|stack| stack.to_nbt()) else {
        return false;
    };
    let stack = Nbt::from(stack).write_canonical();
    // SAFETY: the entity buffer remains live through the synchronous sink.
    unsafe { (out.put)(out.ctx, 0, Str::new(&entity)) };
    // SAFETY: the stack buffer remains live through the synchronous sink.
    unsafe { (out.put)(out.ctx, 1, Str::new(&stack)) };
    true
}
