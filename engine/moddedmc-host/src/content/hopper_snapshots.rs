//! Borrowed pure foreign-provider views during a registered native Hopper dispatch.
use std::{cell::Cell, ptr};

use moddedmc_api::abi::{HopperTransfer, LinkedItemSlot, NO_FACE, Str, WorldRef};
use pumpkin_core::world::World;
use pumpkin_data::BlockId;

use crate::{containers::mixed::linked_world_server, stacks::read_exact_stack};

/// The offered stack and transfer descriptor are lent by the synchronous native call.
#[derive(Clone, Copy)]
pub(super) enum Phase {
    Read,
    Preview(Str),
    Transfer(*const HopperTransfer),
}

#[derive(Clone, Copy)]
pub enum Access {
    View,
    Insert(Str),
    Extract(u8),
    Capacity,
}

#[derive(Clone, Copy)]
struct Frame {
    source: WorldRef,
    owner: usize,
    phase: Phase,
}

thread_local! {
    static FRAME: Cell<Option<Frame>> = const { Cell::new(None) };
}

struct Restore(Option<Frame>);

impl Drop for Restore {
    fn drop(&mut self) {
        FRAME.set(self.0);
    }
}

pub(super) fn dispatch<R>(
    world: &World,
    owner: Option<usize>,
    phase: Phase,
    call: impl FnOnce() -> R,
) -> R {
    let scope = owner.map(|owner| Frame {
        source: ptr::from_ref(world).cast(),
        owner,
        phase,
    });
    let _restore = Restore(FRAME.replace(scope));
    call()
}

pub(super) fn same_bytes(left: Str, right: Str) -> bool {
    left.len == right.len
        && (right.len == 0
            || (!left.ptr.is_null() && !right.ptr.is_null()
                // SAFETY: both exact stack views are borrowed synchronously.
                && unsafe { left.bytes() == right.bytes() }))
}

fn same_unit(left: Str, right: Str) -> bool {
    let (Some(left), Some(right)) = (read_exact_stack(left), read_exact_stack(right)) else {
        return false;
    };
    left.item_count == 1 && right.item_count == 1 && left.are_items_and_components_equal(&right)
}

impl Phase {
    fn permits(self, access: Access) -> bool {
        match (self, access) {
            (_, Access::View) => true,
            (Self::Preview(item), Access::Insert(offered)) => same_unit(item, offered),
            (Self::Transfer(native), Access::Insert(offered)) => {
                // SAFETY: the host-created descriptor lives through this dispatch only.
                let native = unsafe { &*native };
                native.output_slot < 0 && same_unit(native.item, offered)
            }
            (Self::Transfer(native), Access::Extract(count)) => {
                // SAFETY: the host-created descriptor lives through this dispatch only.
                count == 1 && unsafe { (*native).output_slot >= 0 }
            }
            _ => false,
        }
    }
}

pub fn permits(target: &World, block: BlockId, access: Access) -> bool {
    let Some(frame) = FRAME.get() else {
        return false;
    };
    if super::runtime_block(block).is_none_or(|provider| provider.owner() == frame.owner)
        || !frame.phase.permits(access)
    {
        return false;
    }
    // SAFETY: only a synchronous native dispatch installs this borrowed world.
    let Some(source) = (unsafe { super::world(frame.source) }) else {
        return false;
    };
    !ptr::eq(source, target) && linked_world_server(source, target).is_some()
}

/// A pure native preflight cannot use a linked quote as payment. Actual
/// transfer can only settle the native slot and unit lent by this callback.
pub fn admits_linked_payer(
    source: &World,
    debit: Option<&LinkedItemSlot>,
    destination: &World,
    credit: Option<&LinkedItemSlot>,
    moved: Str,
) -> bool {
    let Some(frame) = FRAME.get() else {
        return true;
    };
    let Phase::Transfer(native) = frame.phase else {
        return false;
    };
    // SAFETY: the engine descriptor remains live until this dispatch returns.
    let native = unsafe { &*native };
    let (world, slot) = if native.output_slot < 0 {
        (source, debit)
    } else {
        (destination, credit)
    };
    ptr::from_ref(world).cast() == frame.source
        && same_unit(native.item, moved)
        && slot.is_some_and(|slot| {
            slot.position == native.hopper
                && slot.state == native.hopper_state
                && slot.slot == native.hopper_slot
                && slot.face == NO_FACE
                && same_bytes(native.expected, slot.expected)
        })
}
