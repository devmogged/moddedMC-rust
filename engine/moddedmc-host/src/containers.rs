//! `moddedmc:containers` v1: vanilla block containers with `NeoForge` `IItemHandler` semantics,
//! from `InvWrapper`, `SidedInvWrapper` and `VanillaHopperItemHandler` (`NeoForge` 21.1).

use std::{
    cell::Cell,
    ffi::c_void,
    path::Path,
    sync::{Arc, Mutex},
};

use moddedmc_api::abi::{self, NO_FACE, Pos, Sink, Str, WorldRef};
use pumpkin_core::block::entities::{
    blasting_furnace::BlastingFurnaceBlockEntity, brewing_stand::BrewingStandBlockEntity,
    furnace::FurnaceBlockEntity, furnace_like_block_entity::CookingBlockEntityBase,
    hopper::HopperBlockEntity, smoker::SmokerBlockEntity,
};
use pumpkin_core::{
    block::{BlockBehaviour, ItemInputArgs, ItemOutputArgs},
    world::World,
};
use pumpkin_data::{
    Block, BlockDirection, BlockStateId,
    block_properties::{ChestLikeProperties, ChestType, FurnaceLikeProperties},
    item::Item,
    item_stack::ItemStack,
    tag::{self, Taggable},
};
use pumpkin_inventory::{double::DoubleInventory, inventory::Inventory};
use pumpkin_nbt::Nbt;
use pumpkin_util::math::position::BlockPos;

use crate::{
    content::{block_pos, in_world_tick, shared, world},
    menu_checkpoint::{
        self,
        transfer::{
            Edit, ReplayError, Storage, Target, Transfer,
            block::{BlockStorage, LiveCellStorage},
        },
    },
    saved_data::{self, TransferOutcome},
    stacks::read_stack,
};

pub mod actor_hopper;
mod archive_insert;
pub mod campfire;
mod ground_insert;
pub mod jukebox;
pub mod mixed;
pub use archive_insert::JOURNALED_TRANSFER;
pub use archive_insert::{ARCHIVE_INSERT, ARCHIVE_STACKED_INSERT};
pub use archive_insert::{ARCHIVE_SLOT_TRANSFER, ARCHIVE_SLOT_TRANSFER_V3};
pub use archive_insert::{dispense_from, extract_to, insert_from};
pub use ground_insert::GROUND_INSERT;
pub use mixed::replace_dispenser_slot;
pub use mixed::{
    CONTENT_INVENTORY_TRANSFER, LINKED_INVENTORY_TRANSFER, MenuTarget, NATIVE_CONTAINER_DEPOSIT,
    NativeMenuTransfer, PlayerEnd, settle_menu_transfer,
};
pub use mixed::{
    GUARDED_ITEM_DEBIT, MIXED_ITEM_TRANSFER, MIXED_ITEM_TRANSFER_V2, MIXED_ITEM_TRANSFER_V3,
};
pub use mixed::{
    NATIVE_CONTAINER_WITHDRAW, NATIVE_CONTAINER_WITHDRAW_V2, NATIVE_CONTAINER_WITHDRAW_V3,
    NATIVE_CONTAINER_WITHDRAW_V4,
};

/// The container behind `NeoForge`'s `Capabilities.ItemHandler.BLOCK` and the side it was asked for.
struct Handler {
    container: Arc<dyn Inventory>,
    side: Option<BlockDirection>,
}

/// `SidedInvWrapper` covers a `WorldlyContainer`, `InvWrapper` everything else.
fn handler(raw: WorldRef, position: Pos, face: u8) -> Option<Handler> {
    let side = if face == NO_FACE {
        None
    } else {
        Some(*BlockDirection::all().get(usize::from(face))?)
    };
    // SAFETY: the world is live for the call.
    let world = shared(unsafe { world(raw) }?)?;
    let position = block_pos(position);
    world.get_block_state_id_if_loaded(&position)?;
    let container = HopperBlockEntity::get_block_container(&world, &position)?;
    Some(Handler { container, side })
}

// Output callbacks expose one-item peeks/CAS, not full inventories. Expose their
// logical slots and append a single virtual ingress when an input callback exists.
struct ContentHandler {
    raw: WorldRef,
    abi_position: Pos,
    world: Arc<World>,
    position: BlockPos,
    state: BlockStateId,
    face: BlockDirection,
    behaviour: Arc<dyn BlockBehaviour>,
    outputs: u32,
    input: bool,
    view: Option<(abi::ItemOutputPageFn, abi::ItemOutputLimitFn)>,
    stack_access: Option<(abi::ContentStackInsertFn, abi::ContentStackExtractFn)>,
}

thread_local! {
    static CONTENT_AUTOMATION: Cell<bool> = const { Cell::new(false) };
}

fn content_handler(raw: WorldRef, position: Pos, face: u8) -> Option<ContentHandler> {
    // SAFETY: the ABI caller keeps the world alive until this synchronous operation returns.
    let world = shared(unsafe { world(raw) }?)?;
    let abi_position = position;
    let position = block_pos(position);
    let state = world.get_block_state_id_if_loaded(&position)?;
    let block = Block::from_state_id(state);
    if !crate::content::cross_mod_automation(raw, block.id) || CONTENT_AUTOMATION.with(Cell::get) {
        return None;
    }
    let behaviour = world.block_registry.get_pumpkin_block(block.id)?.clone();
    let outputs = behaviour.item_output_slots(block);
    let input = behaviour.has_item_input(block);
    let face = if face == NO_FACE {
        BlockDirection::Down
    } else {
        *BlockDirection::all().get(usize::from(face))?
    };
    let view = crate::content::item_output_view(block);
    let mut handler = ContentHandler {
        raw,
        abi_position,
        world,
        position,
        state,
        face,
        behaviour,
        outputs,
        input,
        view,
        stack_access: crate::content::item_stack_access(block),
    };
    if view.is_some() {
        handler.outputs = handler.read_view(0, 0)?.0;
    }
    (input || outputs != 0 || view.is_some()).then_some(handler)
}

fn dispatch_content<T>(call: impl FnOnce() -> T) -> T {
    CONTENT_AUTOMATION.with(|active| {
        struct Reset<'a>(&'a Cell<bool>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        active.set(true);
        let _reset = Reset(active);
        call()
    })
}

/// A pure journaled receiver is safe to inspect from an entity tick without
/// entering the serial content tick or invoking a legacy inventory callback.
pub fn planned_receiver(
    world: &World,
    position: Pos,
    face: u8,
    owner: &str,
) -> Option<(BlockStateId, BlockDirection, abi::ContainerInsertPlanFn)> {
    let direction = if face == NO_FACE {
        BlockDirection::Down
    } else {
        *BlockDirection::all().get(usize::from(face))?
    };
    if CONTENT_AUTOMATION.with(Cell::get) {
        return None;
    }
    let state = world.get_block_state_id_if_loaded(&block_pos(position))?;
    let block = Block::from_state_id(state);
    let receiver_owner = crate::content::block_owner(block)?;
    if receiver_owner == owner {
        return None;
    }
    Some((state, direction, crate::content::item_insert_plan(block)?))
}

pub struct PlannedMobInsertion {
    pub block_change: Option<pumpkin_core::world::BlockCellChange>,
}

/// Use the existing block and entity journal in one decision, never invoking
/// the receiver's ordinary item-input callback from a mob's AI tick.
#[allow(clippy::too_many_arguments)]
pub fn insert_planned_from_mob(
    world: &World,
    server: &pumpkin_core::server::Server,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    position: Pos,
    face: u8,
    owner: &str,
    offered: &ItemStack,
    source: Edit,
    other: &mut dyn Storage,
) -> Option<PlannedMobInsertion> {
    if offered.item_count != 1 || offered.is_empty() {
        return None;
    }
    let (state, direction, callback) = planned_receiver(world, position, face, owner)?;
    let pos = block_pos(position);
    let dimension = menu_checkpoint::dimension_key(world)?;
    let offered = Nbt::from(offered.to_nbt()?).write_canonical();
    let ((), change) = world.with_block_checkpoint(gate, pos, |checkpoint| {
        let before = checkpoint.snapshot()?;
        if before.state != state || before.incarnation == 0 {
            return None;
        }
        let image = Nbt::from(before.entity.clone()?).write_canonical();
        if image.len() > abi::MAX_BLOCK_ENTITY_BYTES || offered.len() > abi::MAX_STACK_BYTES {
            return None;
        }
        let mut plan = PlannedEntity::default();
        let sink = Sink {
            ctx: (&raw mut plan).cast(),
            put: collect_plan,
        };
        // SAFETY: the plan may only compute replacement NBT from the borrowed images.
        let accepted = dispatch_content(|| unsafe {
            callback(
                state.as_u32(),
                direction.to_index(),
                Str::new(&image),
                Str::new(&offered),
                sink,
            )
        });
        if !accepted || plan.invalid {
            return None;
        }
        let after = crate::content::read_nbt(&plan.bytes?)?;
        let (mut storage, edit) = LiveCellStorage::prepare(
            server,
            checkpoint,
            dimension,
            [position.x, position.y, position.z],
            before,
            state,
            Some(after),
            other,
        )?;
        let decision = Transfer {
            id: uuid::Uuid::new_v4(),
            edits: vec![source, edit?],
        };
        match saved_data::commit_transfer(
            &saved_data::world_save_path(world),
            &decision,
            &mut storage,
        ) {
            TransferOutcome::Rejected(_) => None,
            TransferOutcome::Applied => Some(()),
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("mob planned insertion requires recovery")
            }
        }
    })?;
    Some(PlannedMobInsertion {
        block_change: change,
    })
}

impl ContentHandler {
    fn slots(&self) -> u32 {
        self.outputs + u32::from(self.input && self.stack_access.is_none())
    }

    fn read_view(&self, start: u32, max: u32) -> Option<(u32, Vec<(u32, ItemStack)>)> {
        let (page, _) = self.view?;
        let mut result = ViewPage {
            range: start..start.saturating_add(max),
            entries: Vec::new(),
            invalid: false,
        };
        let out = Sink {
            ctx: (&raw mut result).cast(),
            put: collect_view,
        };
        // SAFETY: the live world and result are borrowed for this synchronous read.
        let count = dispatch_content(|| unsafe {
            page(
                self.raw,
                self.abi_position,
                self.state.as_u32(),
                self.face.to_index(),
                start,
                max,
                out,
            )
        });
        let count = u32::try_from(count).ok()?;
        if count > abi::MAX_SPARSE_ITEM_OUTPUT_SLOTS
            || result.invalid
            || result.entries.iter().any(|(slot, _)| *slot >= count)
        {
            return None;
        }
        result.entries.sort_unstable_by_key(|(slot, _)| *slot);
        Some((count, result.entries))
    }

    fn stack(&self, slot: u32) -> Option<ItemStack> {
        if self.view.is_some() {
            if slot >= self.outputs {
                return None;
            }
            return self.read_view(slot, 1)?.1.pop().map(|(_, stack)| stack);
        }
        self.extract(slot, 1, true)
    }

    fn slot_limit(&self, slot: u32) -> u32 {
        if slot >= self.slots() {
            return 0;
        }
        if let Some((_, limit)) = self.view.filter(|_| slot < self.outputs) {
            // SAFETY: the world is borrowed for this synchronous read.
            dispatch_content(|| unsafe {
                limit(
                    self.raw,
                    self.abi_position,
                    self.state.as_u32(),
                    self.face.to_index(),
                    slot,
                )
            })
        } else {
            1
        }
    }

    fn page(&self, start: u32, max: u32, out: &Sink) -> Option<u32> {
        let range = page_range(self.slots(), start, max);
        if self.view.is_some() {
            let end = range.end.min(self.outputs);
            if range.start < end {
                let (count, entries) = self.read_view(range.start, end - range.start)?;
                if count != self.outputs {
                    return None;
                }
                for (slot, stack) in entries {
                    put_at(&stack, slot, out);
                }
            }
        } else {
            for slot in range.clone() {
                if let Some(stack) = self.extract(slot, 1, true) {
                    put_at(&stack, slot, out);
                }
            }
        }
        Some(range.end)
    }

    fn extract(&self, slot: u32, amount: u32, simulate: bool) -> Option<ItemStack> {
        if slot >= self.outputs {
            return None;
        }
        if let Some((_, extract)) = self.stack_access {
            let mut result: Option<ItemStack> = None;
            let out = Sink {
                ctx: (&raw mut result).cast(),
                put: crate::content::collect_item_output,
            };
            // SAFETY: the world and output sink are borrowed for this synchronous call.
            let accepted = dispatch_content(|| unsafe {
                extract(
                    self.raw,
                    self.abi_position,
                    self.state.as_u32(),
                    self.face.to_index(),
                    slot,
                    amount,
                    simulate,
                    out,
                )
            });
            return result.filter(|stack| {
                accepted && !stack.is_empty() && u32::from(stack.item_count) <= amount
            });
        }
        dispatch_content(|| {
            let args = |expected| ItemOutputArgs {
                world: &self.world,
                position: self.position,
                state: self.state,
                face: self.face,
                slot,
                expected,
            };
            let item = self.behaviour.extract_item(args(None))?;
            if simulate {
                Some(item)
            } else {
                self.behaviour.extract_item(args(Some(&item)))
            }
        })
    }

    fn insert(&self, slot: u32, mut stack: ItemStack, simulate: bool) -> ItemStack {
        if let Some((insert, _)) = self.stack_access {
            if !stack.is_empty() && (slot == u32::MAX || slot < self.outputs) {
                let Some(saved) = stack.to_nbt() else {
                    return stack;
                };
                let bytes = Nbt::from(saved).write_canonical();
                if bytes.len() > abi::MAX_STACK_BYTES {
                    return stack;
                }
                // SAFETY: the world and saved stack are borrowed for this synchronous call.
                let accepted = dispatch_content(|| unsafe {
                    insert(
                        self.raw,
                        self.abi_position,
                        self.state.as_u32(),
                        self.face.to_index(),
                        slot,
                        Str::new(&bytes),
                        simulate,
                    )
                });
                stack.decrement(accepted.min(u32::from(stack.item_count)) as u8);
            }
            return stack;
        }
        if self.input && (slot == u32::MAX || slot == self.outputs) && !stack.is_empty() {
            let offered = stack.copy_with_count(1);
            let accepted = dispatch_content(|| {
                self.behaviour.insert_item(ItemInputArgs {
                    world: &self.world,
                    position: self.position,
                    state: self.state,
                    face: self.face,
                    stack: &offered,
                    simulate,
                })
            });
            stack.decrement(accepted.min(1));
        }
        stack
    }
}

struct ViewPage {
    range: std::ops::Range<u32>,
    entries: Vec<(u32, ItemStack)>,
    invalid: bool,
}

unsafe extern "C" fn collect_view(ctx: *mut c_void, key: u64, stack: Str) {
    // SAFETY: the callback borrows the live page collector synchronously.
    let result = unsafe { &mut *ctx.cast::<ViewPage>() };
    let Ok(slot) = u32::try_from(key) else {
        result.invalid = true;
        return;
    };
    if !result.range.contains(&slot)
        || result.entries.iter().any(|(seen, _)| *seen == slot)
        || stack.ptr.is_null()
        || stack.len == 0
    {
        result.invalid = true;
        return;
    }
    if let Some(stack) = read_stack(stack).filter(|stack| !stack.is_empty()) {
        result.entries.push((slot, stack));
    } else {
        result.invalid = true;
    }
}

fn page_range(total: u32, start: u32, max: u32) -> std::ops::Range<u32> {
    let start = start.min(total);
    start
        ..start
            .saturating_add(max.min(abi::MAX_CONTAINER_PAGE_SLOTS))
            .min(total)
}

impl Handler {
    fn page(&self, start: u32, max: u32, out: &Sink) -> u32 {
        let total = u32::try_from(self.slots())
            .unwrap_or(u32::MAX)
            .min(i32::MAX as u32);
        let range = page_range(total, start, max);
        for slot in range.clone() {
            if let Some(physical) = self.slot(slot) {
                put_at(&self.container.get_stack(physical), slot, out);
            }
        }
        range.end
    }

    fn is<T: 'static>(&self) -> bool {
        self.container.as_any().is::<T>()
    }

    /// The side a `SidedInvWrapper` filters by.
    fn face(&self) -> Option<BlockDirection> {
        self.side.filter(|_| self.container.is_sided())
    }

    fn slots(&self) -> usize {
        self.face().map_or_else(
            || self.container.size(),
            |side| self.container.get_slots_for_face(side).len(),
        )
    }

    /// `SidedInvWrapper.getSlot`: the container slot for a handler slot.
    fn slot(&self, slot: u32) -> Option<usize> {
        let slot = usize::try_from(slot).ok()?;
        self.face().map_or_else(
            || (slot < self.container.size()).then_some(slot),
            |side| self.container.get_slots_for_face(side).get(slot).copied(),
        )
    }

    /// `getSlotLimit` for a container slot; `NeoForge` caps brewing stand bottles at one.
    fn slot_limit(&self, slot: usize) -> u8 {
        if self.container.is_sided() && self.is::<BrewingStandBlockEntity>() && slot < 3 {
            1
        } else {
            self.container.get_max_count_per_stack()
        }
    }

    /// `canPlaceItem`, plus `canPlaceItemThroughFace` for a `WorldlyContainer`.
    fn can_place(&self, slot: usize, stack: &ItemStack) -> bool {
        (!self.container.is_sided()
            || self
                .container
                .can_place_item_through_face(slot, stack, self.side))
            && self.container.is_valid_slot_for(slot, stack)
    }

    /// How many of `stack` fit in `current`: the shared arithmetic of `insertItem`.
    fn fits(&self, slot: usize, current: &ItemStack, stack: &ItemStack) -> u8 {
        let room = self.room(slot, current, stack);
        if room > 0 && self.can_place(slot, stack) {
            room
        } else {
            0
        }
    }

    fn room(&self, slot: usize, current: &ItemStack, stack: &ItemStack) -> u8 {
        let limit = self.slot_limit(slot);
        let room = if current.is_empty() {
            let furnace = self.is::<FurnaceBlockEntity>()
                || self.is::<BlastingFurnaceBlockEntity>()
                || self.is::<SmokerBlockEntity>();
            // `NeoForge`'s `newStackInsertLimit`: one bucket in a furnace's fuel slot.
            if self.container.is_sided() && furnace && slot == 1 && stack.item.id == Item::BUCKET.id
            {
                1
            } else {
                stack.get_max_stack_size().min(limit)
            }
        } else if current.item_count >= current.get_max_stack_size().min(limit)
            || !stack.are_items_and_components_equal(current)
        {
            return 0;
        } else {
            stack
                .get_max_stack_size()
                .min(limit)
                .saturating_sub(current.item_count)
        };
        room.min(stack.item_count)
    }

    /// `insertItem`, returning the remainder.
    fn insert(&self, slot: u32, mut stack: ItemStack, simulate: bool) -> ItemStack {
        let Some(slot) = self.slot(slot).filter(|_| !stack.is_empty()) else {
            return stack;
        };
        if simulate {
            let moved = self.fits(slot, &self.container.get_stack(slot), &stack);
            stack.decrement(moved);
            return stack;
        }
        let hopper = self.container.as_any().downcast_ref::<HopperBlockEntity>();
        let was_empty = hopper.is_some_and(Inventory::is_empty);
        let mut moved = 0;
        self.container.update_stack(slot, &mut |current| {
            moved = self.fits(slot, current, &stack);
            if moved == 0 {
                return false;
            }
            if current.is_empty() {
                *current = stack.copy_with_count(moved);
            } else {
                current.increment(moved);
            }
            true
        });
        if moved > 0 {
            self.container.mark_dirty();
            // `VanillaHopperItemHandler`: filling an empty hopper starts its transfer cooldown.
            if let (Some(hopper), true) = (hopper, was_empty) {
                hopper.set_cooldown_after_outside_insert();
            }
        }
        stack.decrement(moved);
        stack
    }

    /// `ItemHandlerHelper.insertItemStacked`.
    fn insert_stacked(&self, mut stack: ItemStack, simulate: bool) -> ItemStack {
        if stack.is_empty() {
            return stack;
        }
        let slots = u32::try_from(self.slots()).unwrap_or(u32::MAX);
        let stack_in = |slot: u32| {
            self.slot(slot).map_or_else(
                || ItemStack::EMPTY.clone(),
                |slot| self.container.get_stack(slot),
            )
        };
        if stack.is_stackable() {
            for slot in 0..slots {
                if stack_in(slot).are_items_and_components_equal(&stack) {
                    stack = self.insert(slot, stack, simulate);
                    if stack.is_empty() {
                        return stack;
                    }
                }
            }
        }
        // A stack that doesn't stack goes straight to `insertItem` over every slot, which only an
        // empty slot accepts.
        for slot in 0..slots {
            if !stack.is_stackable() || stack_in(slot).is_empty() {
                stack = self.insert(slot, stack, simulate);
                if stack.is_empty() {
                    break;
                }
            }
        }
        stack
    }

    /// `extractItem`.
    fn extract(&self, slot: u32, amount: u32, simulate: bool) -> ItemStack {
        let (Some(slot), true) = (self.slot(slot), amount > 0) else {
            return ItemStack::EMPTY.clone();
        };
        let current = self.container.get_stack(slot);
        let blocked = self.face().is_some_and(|side| {
            !self
                .container
                .can_take_item_through_face(slot, &current, side)
        });
        if current.is_empty() || blocked {
            return ItemStack::EMPTY.clone();
        }
        let amount = u8::try_from(amount)
            .unwrap_or(u8::MAX)
            .min(current.item_count);
        if simulate {
            return current.copy_with_count(amount);
        }
        let taken = self.container.remove_stack_specific(slot, amount);
        self.container.mark_dirty();
        taken
    }
}

fn same_stack(a: &ItemStack, b: &ItemStack) -> bool {
    (a.is_empty() && b.is_empty())
        || (a.item_count == b.item_count && a.are_items_and_components_equal(b))
}

#[expect(
    clippy::too_many_lines,
    reason = "one checked two-inventory transaction"
)]
fn transfer_exact(
    source: &Handler,
    source_slot: u32,
    expected: &ItemStack,
    destination: &Handler,
    destination_slot: u32,
    amount: u32,
) -> u32 {
    let (Some(src), Some(dst)) = (source.slot(source_slot), destination.slot(destination_slot))
    else {
        return 0;
    };
    // Hopper discovery can return independent wrappers over identical chest
    // halves. Resolve both slots before acquiring any physical inventory lock.
    let resolve = |handler: &Handler, slot: usize| {
        handler
            .container
            .as_any()
            .downcast_ref::<DoubleInventory>()
            .map_or_else(
                || {
                    let container = handler.container.clone();
                    Some((
                        Handler {
                            container,
                            side: handler.side,
                        },
                        slot,
                    ))
                },
                |double| {
                    double.physical_slot(slot).map(|(container, slot)| {
                        (
                            Handler {
                                container,
                                side: None,
                            },
                            slot,
                        )
                    })
                },
            )
    };
    let (Some((source, src)), Some((destination, dst))) =
        (resolve(source, src), resolve(destination, dst))
    else {
        return 0;
    };
    let alias = Arc::ptr_eq(&source.container, &destination.container);
    if expected.is_empty() || amount == 0 || (alias && src == dst) {
        return 0;
    }
    let amount = u8::try_from(amount)
        .unwrap_or(u8::MAX)
        .min(expected.item_count);
    let candidate = expected.copy_with_count(amount);
    let hopper = destination
        .container
        .as_any()
        .downcast_ref::<HopperBlockEntity>();
    let mut was_empty = false;
    let moved = std::cell::Cell::new(0u8);
    let can_take = |current: &ItemStack| {
        same_stack(current, expected)
            && source.face().is_none_or(|side| {
                source
                    .container
                    .can_take_item_through_face(src, current, side)
            })
    };
    let mut insert = |before: &[ItemStack], trial: &mut [ItemStack]| {
        // canPlaceItemThroughFace is canPlaceItem for every inventory with transactions; the
        // composter, the only override, has none and fails closed.
        if !destination
            .container
            .is_valid_slot_for_inventory(dst, &candidate, before)
        {
            return false;
        }
        let Some(target) = trial.get_mut(dst) else {
            return false;
        };
        let count = destination.room(dst, target, &candidate);
        if count == 0 {
            return false;
        }
        if target.is_empty() {
            *target = candidate.copy_with_count(count);
        } else {
            target.increment(count);
        }
        moved.set(count);
        was_empty = hopper.is_some() && before.iter().all(ItemStack::is_empty);
        true
    };
    let changed = if alias {
        source.container.try_update_inventory(&mut |before, trial| {
            if !before.get(src).is_some_and(can_take) || !insert(before, trial) {
                return false;
            }
            // The insertion closure records the amount; compute it from the
            // target delta to avoid borrowing its captured state here.
            let count = trial[dst].item_count
                - if before[dst].is_empty() {
                    0
                } else {
                    before[dst].item_count
                };
            trial[src].decrement(count);
            true
        })
    } else if Arc::as_ptr(&source.container).cast::<()>()
        < Arc::as_ptr(&destination.container).cast::<()>()
    {
        source.container.try_update_inventory(&mut |before, trial| {
            if !before.get(src).is_some_and(can_take) {
                return false;
            }
            if !destination.container.try_update_inventory(&mut insert) {
                return false;
            }
            let count = moved.get();
            trial[src].decrement(count);
            true
        })
    } else {
        destination
            .container
            .try_update_inventory(&mut |before, trial| {
                if !insert(before, trial) {
                    return false;
                }
                source
                    .container
                    .try_update_inventory(&mut |source_before, source_trial| {
                        if !source_before.get(src).is_some_and(can_take) {
                            return false;
                        }
                        source_trial[src].decrement(moved.get());
                        true
                    })
            })
    };
    if !changed {
        return 0;
    }
    source.container.mark_dirty();
    destination.container.mark_dirty();
    if let (Some(hopper), true) = (hopper, was_empty) {
        hopper.set_cooldown_after_outside_insert();
    }
    u32::from(moved.get())
}
unsafe extern "C" fn transfer(
    raw: WorldRef,
    source: Pos,
    source_face: u8,
    source_slot: u32,
    expected: Str,
    destination: Pos,
    destination_face: u8,
    destination_slot: u32,
    amount: u32,
) -> u32 {
    let Some(expected) = read_stack(expected).filter(|stack| !stack.is_empty() && amount > 0)
    else {
        return 0;
    };
    let (Some(source), Some(destination)) = (
        handler(raw, source, source_face),
        handler(raw, destination, destination_face),
    ) else {
        return 0;
    };
    transfer_exact(
        &source,
        source_slot,
        &expected,
        &destination,
        destination_slot,
        amount,
    )
}
pub static TRANSFER: abi::ContainerTransferV1 = abi::ContainerTransferV1 {
    size: std::mem::size_of::<abi::ContainerTransferV1>(),
    transfer,
};

/// Sends a stack to the sink as saved NBT; an empty stack sends nothing.
fn put(stack: &ItemStack, out: &Sink) {
    put_at(stack, 0, out);
}

fn put_at(stack: &ItemStack, slot: u32, out: &Sink) {
    if let Some(saved) = stack.to_nbt() {
        let bytes = Nbt::from(saved).write_canonical();
        // SAFETY: the bytes are live until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, u64::from(slot), Str::new(&bytes)) };
    }
}

unsafe extern "C" fn slots(raw: WorldRef, position: Pos, face: u8) -> i32 {
    handler(raw, position, face).map_or_else(
        || content_handler(raw, position, face).map_or(-1, |handler| handler.slots() as i32),
        |handler| i32::try_from(handler.slots()).unwrap_or(i32::MAX),
    )
}

unsafe extern "C" fn stack(raw: WorldRef, position: Pos, face: u8, slot: u32, out: Sink) -> bool {
    let Some(handler) = handler(raw, position, face) else {
        let Some(stack) =
            content_handler(raw, position, face).and_then(|handler| handler.stack(slot))
        else {
            return false;
        };
        put(&stack, &out);
        return true;
    };
    let Some(stack) = handler
        .slot(slot)
        .map(|slot| handler.container.get_stack(slot))
        .filter(|stack| !stack.is_empty())
    else {
        return false;
    };
    put(&stack, &out);
    true
}

unsafe extern "C" fn slot_limit(raw: WorldRef, position: Pos, face: u8, slot: u32) -> u32 {
    handler(raw, position, face)
        .and_then(|handler| Some(u32::from(handler.slot_limit(handler.slot(slot)?))))
        .unwrap_or_else(|| {
            content_handler(raw, position, face).map_or(0, |handler| handler.slot_limit(slot))
        })
}

unsafe extern "C" fn page(
    raw: WorldRef,
    position: Pos,
    face: u8,
    start: u32,
    max: u32,
    out: Sink,
) -> i32 {
    let next = handler(raw, position, face).map_or_else(
        || content_handler(raw, position, face).and_then(|handler| handler.page(start, max, &out)),
        |handler| Some(handler.page(start, max, &out)),
    );
    next.and_then(|next| i32::try_from(next).ok()).unwrap_or(-1)
}

unsafe extern "C" fn insert(
    raw: WorldRef,
    position: Pos,
    face: u8,
    slot: u32,
    stack: Str,
    simulate: bool,
    out: Sink,
) -> bool {
    let Some(stack) = read_stack(stack) else {
        return false;
    };
    if let Some(handler) = handler(raw, position, face) {
        put(&handler.insert(slot, stack, simulate), &out);
    } else if let Some(handler) = content_handler(raw, position, face) {
        put(&handler.insert(slot, stack, simulate), &out);
    } else {
        return false;
    }
    true
}

unsafe extern "C" fn insert_stacked(
    raw: WorldRef,
    position: Pos,
    face: u8,
    stack: Str,
    simulate: bool,
    out: Sink,
) -> bool {
    let Some(stack) = read_stack(stack) else {
        return false;
    };
    if let Some(handler) = handler(raw, position, face) {
        put(&handler.insert_stacked(stack, simulate), &out);
    } else if let Some(handler) = content_handler(raw, position, face) {
        put(&handler.insert(u32::MAX, stack, simulate), &out);
    } else {
        return false;
    }
    true
}

unsafe extern "C" fn extract(
    raw: WorldRef,
    position: Pos,
    face: u8,
    slot: u32,
    amount: u32,
    simulate: bool,
    out: Sink,
) -> bool {
    let Some(handler) = handler(raw, position, face) else {
        if amount == 0 {
            return false;
        }
        let Some(taken) = content_handler(raw, position, face)
            .and_then(|handler| handler.extract(slot, amount, simulate))
        else {
            return false;
        };
        put(&taken, &out);
        return true;
    };
    let taken = handler.extract(slot, amount, simulate);
    if taken.is_empty() {
        return false;
    }
    put(&taken, &out);
    true
}

fn heat_counters(furnace: &dyn CookingBlockEntityBase, boost: u16, min_lit: u16) -> (bool, bool) {
    let total = furnace.get_cooking_total_time();
    if total == 0 {
        return (false, false);
    }
    let previous = furnace.get_cooking_time_spent();
    let progress = previous.saturating_add(boost).min(total - 1);
    let advanced = progress > previous;
    if advanced {
        furnace.set_cooking_time_spent(progress);
    }
    let heated = furnace.get_lit_time_remaining() < min_lit;
    if heated {
        furnace.set_lit_time_remaining(min_lit);
        furnace.set_lit_total_time(min_lit);
    }
    (advanced || heated, advanced && progress == total - 1)
}

unsafe extern "C" fn furnace_heat(
    raw: WorldRef,
    position: Pos,
    boost: u16,
    min_lit: u16,
    out: *mut abi::FurnaceHeat,
) -> bool {
    if out.is_null() || ((boost > 0 || min_lit > 0) && !in_world_tick(raw)) {
        return false;
    }
    // SAFETY: the borrowed world is live during the synchronous world callback.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(position);
    let Some(state) = world.get_block_state_id_if_loaded(&pos) else {
        return false;
    };
    let block = Block::from_state_id(state);
    let kind = if block == &Block::FURNACE {
        1
    } else if block == &Block::SMOKER {
        2
    } else if block == &Block::BLAST_FURNACE {
        3
    } else {
        return false;
    };
    let Some(world) = shared(world) else {
        return false;
    };
    let Some(entity) = world.get_block_entity(&pos) else {
        return false;
    };
    let any = entity.as_any();
    let furnace: &dyn CookingBlockEntityBase = match kind {
        1 => match any.downcast_ref::<FurnaceBlockEntity>() {
            Some(f) => f,
            None => return false,
        },
        2 => match any.downcast_ref::<SmokerBlockEntity>() {
            Some(f) => f,
            None => return false,
        },
        _ => match any.downcast_ref::<BlastingFurnaceBlockEntity>() {
            Some(f) => f,
            None => return false,
        },
    };
    let total = furnace.get_cooking_total_time();
    let mut reached_end = false;
    if total > 0 && (boost > 0 || min_lit > 0) {
        let (mut changed, ended) = heat_counters(furnace, boost, min_lit);
        reached_end = ended;
        let mut properties = FurnaceLikeProperties::from_state_id(state);
        if min_lit > 0 && !properties.lit {
            properties.lit = true;
            world.set_block_state(
                &pos,
                properties.to_state_id(block),
                pumpkin_core::world::BlockFlags::NOTIFY_ALL,
            );
            changed = true;
        }
        if changed {
            furnace.mark_dirty();
        }
    }
    // SAFETY: the caller provides a writable result for this call.
    unsafe {
        out.write(abi::FurnaceHeat {
            kind,
            reached_end,
            progress: furnace.get_cooking_time_spent(),
            total,
            lit: furnace.get_lit_time_remaining(),
            lit_duration: furnace.get_lit_total_time(),
        });
    };
    true
}

// Own exactly one native viewer per inventory while any host lease is active.
// The retained inventory is the original block entity, not a position that
// might now refer to another chest.
static CHEST_VIEWERS: Mutex<Vec<(Arc<dyn Inventory>, u16)>> = Mutex::new(Vec::new());
static HAS_CHEST_VIEWERS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

// Resolve only loaded, reciprocal native chest halves, in vanilla RIGHT/LEFT order.
fn chest_positions(world: &World, pos: BlockPos) -> Option<Vec<BlockPos>> {
    chest_positions_with(pos, |pos| world.get_block_state_id_if_loaded(&pos))
}

fn chest_positions_with(
    pos: BlockPos,
    read: impl FnMut(BlockPos) -> Option<BlockStateId>,
) -> Option<Vec<BlockPos>> {
    chest_members(pos, read, false)
}

// Transactional vanilla cells still support only their original chest types.
// Read-only catalogue inspection must also cover every eligible copper partner.
fn chest_members(
    pos: BlockPos,
    mut read: impl FnMut(BlockPos) -> Option<BlockStateId>,
    inspect_copper: bool,
) -> Option<Vec<BlockPos>> {
    let state = read(pos)?;
    let block = Block::from_state_id(state);
    let copper = inspect_copper && block.has_tag(&tag::Block::MINECRAFT_COPPER_CHESTS);
    if !copper && block.id != Block::CHEST.id && block.id != Block::TRAPPED_CHEST.id {
        return None;
    }
    let props = ChestLikeProperties::from_state_id(state);
    let (direction, opposite) = match props.r#type {
        ChestType::Single => return Some(vec![pos]),
        ChestType::Left => (props.facing.rotate_clockwise(), ChestType::Right),
        ChestType::Right => (props.facing.rotate_counter_clockwise(), ChestType::Left),
    };
    let other = pos.offset(direction.to_offset());
    let other_state = read(other)?;
    let other_block = Block::from_state_id(other_state);
    if block.id != other_block.id
        && !(copper && other_block.has_tag(&tag::Block::MINECRAFT_COPPER_CHESTS))
    {
        return None;
    }
    let other_props = ChestLikeProperties::from_state_id(other_state);
    if other_props.facing != props.facing || other_props.r#type != opposite {
        return None;
    }
    Some(if props.r#type == ChestType::Right {
        vec![pos, other]
    } else {
        vec![other, pos]
    })
}

unsafe extern "C" fn open_chest_for(raw: WorldRef, position: Pos, ticks: u16) -> bool {
    if ticks == 0 || ticks > 200 {
        return false;
    }
    // SAFETY: the caller supplies a live world for this synchronous call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let Some(positions) = chest_positions(world, block_pos(position)) else {
        return false;
    };
    let Some(inventories) = positions
        .iter()
        .map(|pos| world.get_block_entity(pos)?.get_container())
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let mut viewers = crate::lock(&CHEST_VIEWERS);
    HAS_CHEST_VIEWERS.store(true, std::sync::atomic::Ordering::Release);
    let new_count = inventories
        .iter()
        .filter(|inventory| {
            !viewers
                .iter()
                .any(|(existing, _)| Arc::ptr_eq(existing, inventory))
        })
        .count();
    if viewers.len() + new_count > 4096 {
        return false;
    }
    for inventory in inventories {
        if let Some((_, remaining)) = viewers
            .iter_mut()
            .find(|(existing, _)| Arc::ptr_eq(existing, &inventory))
        {
            *remaining = (*remaining).max(ticks);
        } else {
            inventory.on_open();
            viewers.push((inventory, ticks));
        }
    }
    true
}

pub fn tick_chest_viewers() {
    if !HAS_CHEST_VIEWERS.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let mut viewers = crate::lock(&CHEST_VIEWERS);
    viewers.retain_mut(|(inventory, remaining)| {
        *remaining = remaining.saturating_sub(1);
        if *remaining == 0 {
            inventory.on_close();
            false
        } else {
            true
        }
    });
    if viewers.is_empty() {
        HAS_CHEST_VIEWERS.store(false, std::sync::atomic::Ordering::Release);
    }
}

pub static CONTAINERS: abi::ContainersV1 = abi::ContainersV1 {
    size: size_of::<abi::ContainersV1>(),
    slots,
    stack,
    slot_limit,
    insert,
    insert_stacked,
    extract,
    furnace_heat,
    page,
    open_chest_for,
    player_may_access,
    has_handler,
};

unsafe extern "C" fn has_handler(raw: WorldRef, position: Pos, face: u8) -> bool {
    if face != NO_FACE && usize::from(face) >= BlockDirection::all().len() {
        return false;
    }
    // SAFETY: the caller lends this world for the duration of the probe.
    let Some(state) = unsafe { world(raw) }
        .and_then(|world| world.get_block_state_id_if_loaded(&block_pos(position)))
    else {
        return false;
    };
    crate::content::declares_item_handler(Block::from_state_id(state))
        || handler(raw, position, face).is_some()
}

unsafe extern "C" fn player_may_access(raw: WorldRef, actor: abi::EntityRef, pos: Pos) -> bool {
    // SAFETY: the world and entity are borrowed during this synchronous query.
    let (Some(world), Some(player)) = (
        unsafe { world(raw) },
        unsafe { crate::content::entity(actor) }
            .and_then(pumpkin_core::entity::EntityBase::get_player),
    ) else {
        return false;
    };
    player_may_access_at(world, player, block_pos(pos))
}

pub fn player_may_access_at(
    world: &World,
    player: &pumpkin_core::entity::player::Player,
    pos: BlockPos,
) -> bool {
    let Some(state) = world.get_block_state_id_if_loaded(&pos) else {
        return false;
    };
    std::ptr::eq(world, player.world().as_ref())
        && !player.is_spectator()
        && player.living_entity.is_alive()
        && player.can_interact_with_block_at(&pos, 0.0)
        && !world.is_in_spawn_protection(player, &pos)
        && world.worldborder.lock().is_ok_and(|border| {
            let center = pos.to_centered_f64();
            border.is_within_bounds(center.x, center.z, 0.0)
        })
        && crate::interaction::dispatch_global_block_permission(world, player, pos, state, false)
        && crate::content::player_block_permission(world, player, pos, state, false)
}

pub fn commit_journal_insert(
    path: &Path,
    owner: String,
    stack: &[u8],
    edit: Edit,
    storage: &mut impl Storage,
) -> TransferOutcome {
    let Some(mut remainder) = read_stack(Str::new(stack)) else {
        return TransferOutcome::Rejected(ReplayError::Stale);
    };
    if remainder.is_empty() || remainder.item_count > remainder.get_max_stack_size() {
        return TransferOutcome::Rejected(ReplayError::Stale);
    }
    remainder.decrement(1);
    let after = remainder.to_nbt().map_or_else(Vec::new, |saved| {
        Nbt::from(saved).write_canonical().to_vec()
    });
    let transfer = Transfer {
        id: uuid::Uuid::new_v4(),
        edits: vec![
            Edit {
                target: Target::Archive(owner),
                before: Some(stack.to_vec()),
                after: Some(after),
            },
            edit,
        ],
    };
    saved_data::commit_persisted_archive_transfer(path, &transfer, storage)
}

#[derive(Default)]
pub struct PlannedEntity {
    pub bytes: Option<Vec<u8>>,
    pub invalid: bool,
}

pub unsafe extern "C" fn collect_plan(ctx: *mut c_void, key: u64, bytes: Str) {
    // SAFETY: the caller supplies a live PlannedEntity for this synchronous sink.
    let plan = unsafe { &mut *ctx.cast::<PlannedEntity>() };
    if key != 0
        || plan.bytes.is_some()
        || bytes.len == 0
        || bytes.ptr.is_null()
        || bytes.len > abi::MAX_BLOCK_ENTITY_BYTES
    {
        plan.invalid = true;
        return;
    }
    // SAFETY: the bounded payload is borrowed until the sink returns.
    plan.bytes = Some(unsafe { bytes.bytes() }.to_vec());
}

fn journal_insert(
    raw: WorldRef,
    position: Pos,
    face: u8,
    slot: u32,
    key: u64,
    stack: Str,
) -> Option<()> {
    if stack.len == 0 || stack.ptr.is_null() || stack.len > abi::MAX_STACK_BYTES {
        return None;
    }
    // SAFETY: the bounded source preimage is borrowed for the ABI call.
    let source = unsafe { stack.bytes() };
    let offered = read_stack(stack)?;
    if offered.is_empty() || offered.item_count > offered.get_max_stack_size() {
        return None;
    }
    let offered = Nbt::from(offered.copy_with_count(1).to_nbt()?).write_canonical();
    let owner = saved_data::output_archive_key(key)?;
    let handler = content_handler(raw, position, face)?;
    if !handler.input || (slot != u32::MAX && slot != handler.outputs) {
        return None;
    }
    let callback = crate::content::item_insert_plan(Block::from_state_id(handler.state))?;
    let world = &handler.world;
    let server = world.server.upgrade()?;
    let root = &world.level.level_folder.root_folder;
    let dimension = menu_checkpoint::dimension_key(world)?;
    let gate = world.try_entity_checkpoint()?;
    let (before, _) =
        world.with_block_checkpoint(&gate, handler.position, |checkpoint| checkpoint.snapshot())?;
    drop(gate);
    if before.state != handler.state || before.incarnation == 0 {
        return None;
    }
    let image = Nbt::from(before.entity.clone()?).write_canonical();
    if image.len() > abi::MAX_BLOCK_ENTITY_BYTES || offered.len() > abi::MAX_STACK_BYTES {
        return None;
    }
    let mut plan = PlannedEntity::default();
    let sink = Sink {
        ctx: (&raw mut plan).cast(),
        put: collect_plan,
    };
    // SAFETY: the pure callback borrows only these images and synchronous sink.
    let accepted = dispatch_content(|| unsafe {
        callback(
            handler.state.as_u32(),
            handler.face.to_index(),
            Str::new(&image),
            Str::new(&offered),
            sink,
        )
    });
    if !accepted || plan.invalid {
        return None;
    }
    let after = crate::content::read_nbt(&plan.bytes?)?;
    let pos = [position.x, position.y, position.z];
    let gate = world.try_entity_checkpoint()?;
    let ((), change) = world.with_block_checkpoint(&gate, handler.position, |checkpoint| {
        let (mut storage, edit) = LiveCellStorage::prepare(
            &server,
            checkpoint,
            dimension,
            pos,
            before,
            handler.state,
            Some(after),
            BlockStorage {
                server: &server,
                root,
            },
        )?;
        match commit_journal_insert(
            &saved_data::world_save_path(world),
            owner,
            source,
            edit?,
            &mut storage,
        ) {
            TransferOutcome::Rejected(_) => None,
            TransferOutcome::Applied => Some(()),
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("mod container insertion requires recovery")
            }
        }
    })?;
    drop(gate);
    if let Some(change) = change {
        change.publish(world);
    }
    Some(())
}

unsafe extern "C" fn insert_journaled(
    raw: WorldRef,
    position: Pos,
    face: u8,
    slot: u32,
    key: u64,
    stack: Str,
) -> bool {
    journal_insert(raw, position, face, slot, key, stack).is_some()
}

pub static JOURNALED_INSERT: abi::JournaledContainerInsertV1 = abi::JournaledContainerInsertV1 {
    size: size_of::<abi::JournaledContainerInsertV1>(),
    register: crate::content::add_item_insert_plan,
    insert: insert_journaled,
};

pub fn commit_journal_extract(
    path: &Path,
    owner: String,
    expected: &[u8],
    item: &[u8],
    edit: Edit,
    storage: &mut impl Storage,
) -> TransferOutcome {
    let Some(offered) = read_stack(Str::new(item)) else {
        return TransferOutcome::Rejected(ReplayError::Stale);
    };
    if offered.is_empty() || offered.item_count != 1 {
        return TransferOutcome::Rejected(ReplayError::Stale);
    }
    let credited = if expected.is_empty() {
        offered
    } else {
        let Some(mut current) = read_stack(Str::new(expected)) else {
            return TransferOutcome::Rejected(ReplayError::Stale);
        };
        if current.is_empty()
            || !current.are_items_and_components_equal(&offered)
            || current.item_count >= current.get_max_stack_size()
        {
            return TransferOutcome::Rejected(ReplayError::Stale);
        }
        current.increment(1);
        current
    };
    let Some(saved) = credited.to_nbt() else {
        return TransferOutcome::Rejected(ReplayError::Stale);
    };
    let after = Nbt::from(saved).write_canonical().to_vec();
    if after.len() > abi::MAX_STACK_BYTES {
        return TransferOutcome::Rejected(ReplayError::Stale);
    }
    let transfer = Transfer {
        id: uuid::Uuid::new_v4(),
        edits: vec![
            Edit {
                target: Target::Archive(owner),
                before: Some(expected.to_vec()),
                after: Some(after),
            },
            edit,
        ],
    };
    saved_data::commit_persisted_archive_transfer(path, &transfer, storage)
}

#[derive(Default)]
struct PlannedExtraction {
    entity: PlannedEntity,
    stack: Option<Vec<u8>>,
}

unsafe extern "C" fn collect_extract_plan(ctx: *mut c_void, key: u64, bytes: Str) {
    // SAFETY: the caller supplies a live PlannedExtraction for this synchronous sink.
    let plan = unsafe { &mut *ctx.cast::<PlannedExtraction>() };
    if key == 0 {
        // SAFETY: the entity collector borrows the live nested plan.
        unsafe { collect_plan((&raw mut plan.entity).cast(), key, bytes) };
    } else if key != 1
        || plan.stack.is_some()
        || bytes.len == 0
        || bytes.ptr.is_null()
        || bytes.len > abi::MAX_STACK_BYTES
    {
        plan.entity.invalid = true;
    } else {
        // SAFETY: the bounded payload is borrowed until the sink returns.
        plan.stack = Some(unsafe { bytes.bytes() }.to_vec());
    }
}

fn journal_extract(
    raw: WorldRef,
    position: Pos,
    face: u8,
    slot: u32,
    key: u64,
    stack: Str,
) -> Option<()> {
    if stack.len > abi::MAX_STACK_BYTES || (stack.len != 0 && stack.ptr.is_null()) {
        return None;
    }
    // SAFETY: the bounded destination preimage is borrowed for the ABI call.
    let expected = unsafe { stack.bytes() };
    let owner = saved_data::output_archive_key(key)?;
    let handler = content_handler(raw, position, face)?;
    if slot >= handler.outputs {
        return None;
    }
    let callback = crate::content::item_extract_plan(Block::from_state_id(handler.state))?;
    let world = &handler.world;
    let server = world.server.upgrade()?;
    let root = &world.level.level_folder.root_folder;
    let dimension = menu_checkpoint::dimension_key(world)?;
    let gate = world.try_entity_checkpoint()?;
    let (before, _) =
        world.with_block_checkpoint(&gate, handler.position, |checkpoint| checkpoint.snapshot())?;
    drop(gate);
    if before.state != handler.state || before.incarnation == 0 {
        return None;
    }
    let image = Nbt::from(before.entity.clone()?).write_canonical();
    if image.len() > abi::MAX_BLOCK_ENTITY_BYTES {
        return None;
    }
    let mut plan = PlannedExtraction::default();
    let sink = Sink {
        ctx: (&raw mut plan).cast(),
        put: collect_extract_plan,
    };
    // SAFETY: the pure callback borrows only these images and synchronous sink.
    let accepted = dispatch_content(|| unsafe {
        callback(
            handler.state.as_u32(),
            handler.face.to_index(),
            slot,
            Str::new(&image),
            sink,
        )
    });
    if !accepted || plan.entity.invalid {
        return None;
    }
    let after = crate::content::read_nbt(&plan.entity.bytes?)?;
    let item = plan.stack?;
    let pos = [position.x, position.y, position.z];
    let gate = world.try_entity_checkpoint()?;
    let ((), change) = world.with_block_checkpoint(&gate, handler.position, |checkpoint| {
        let (mut storage, edit) = LiveCellStorage::prepare(
            &server,
            checkpoint,
            dimension,
            pos,
            before,
            handler.state,
            Some(after),
            BlockStorage {
                server: &server,
                root,
            },
        )?;
        match commit_journal_extract(
            &saved_data::world_save_path(world),
            owner,
            expected,
            &item,
            edit?,
            &mut storage,
        ) {
            TransferOutcome::Rejected(_) => None,
            TransferOutcome::Applied => Some(()),
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("mod container extraction requires recovery")
            }
        }
    })?;
    drop(gate);
    if let Some(change) = change {
        change.publish(world);
    }
    Some(())
}

unsafe extern "C" fn extract_journaled(
    raw: WorldRef,
    position: Pos,
    face: u8,
    slot: u32,
    key: u64,
    stack: Str,
) -> bool {
    journal_extract(raw, position, face, slot, key, stack).is_some()
}

pub static JOURNALED_EXTRACT: abi::JournaledContainerExtractV1 = abi::JournaledContainerExtractV1 {
    size: size_of::<abi::JournaledContainerExtractV1>(),
    register: crate::content::add_item_extract_plan,
    extract: extract_journaled,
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

fn snapshot_rows(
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

fn quote_item_extract(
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
