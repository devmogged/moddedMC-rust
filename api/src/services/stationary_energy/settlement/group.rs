//! One proposal for two distinct stores sharing a cache or saved-data key.
use super::{NAME, Offer, Request, SettlementTable, Submit, VERSION, submit};
use crate::{
    abi, block_output::ArchiveEdit, content::World, multi_entity_cas::Participant, services,
};
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
};

pub type Callback = unsafe extern "C" fn(abi::WorldRef, Request, Request, Submit, *mut c_void);

/// The dispatcher registers all members at once. A leaf belongs to at most one group.
#[repr(C)]
pub struct Table {
    pub base: SettlementTable,
    pub declare_group: unsafe extern "C" fn(*const abi::Str, usize, Callback) -> bool,
}
const _: () = {
    assert!(std::mem::offset_of!(Table, base) == 0);
    assert!(std::mem::offset_of!(Table, declare_group) == size_of::<SettlementTable>());
    assert!(size_of::<Table>() == size_of::<SettlementTable>() + size_of::<usize>());
};

pub trait Provider {
    fn plan(world: World<'_>, from: Request, to: Request, decision: Decision<'_>);
}

pub fn declare<P: Provider>(blocks: &[&str]) -> bool {
    // SAFETY: the full optional table is required.
    let Ok(table) = (unsafe { services::require::<Table>(NAME, VERSION) }) else {
        return false;
    };
    let names: Vec<_> = blocks.iter().copied().map(abi::Str::from).collect();
    // SAFETY: the dispatcher borrows this array and its strings only for registration.
    unsafe { (table.declare_group)(names.as_ptr(), names.len(), dispatch::<P>) }
}

pub struct Decision<'a> {
    source: super::Decision<'a>,
    target: Request,
}

impl Decision<'_> {
    pub fn commit(self, cells: &[Participant<'_>], archive: Option<ArchiveEdit<'_>>) -> bool {
        self.source.commit(cells, archive)
    }

    pub(crate) unsafe fn forward(self, callback: Callback) {
        let source = self.source;
        // SAFETY: the synchronous call consumes both original requests and their context.
        unsafe {
            callback(
                source.world.raw(),
                source.request,
                self.target,
                source.submit,
                source.context,
            )
        }
    }
}

/// Lend a joint decision to its registered owner.
///
/// # Safety
/// All arguments must be supplied by a live synchronous settlement call.
pub unsafe extern "C" fn dispatch<P: Provider>(
    raw: abi::WorldRef,
    from: Request,
    to: Request,
    submit: Submit,
    context: *mut c_void,
) {
    if context.is_null() || !from.matches_target(to) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the world and the decision are lent only during this invocation.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let source = super::Decision {
                    world,
                    request: from,
                    submit,
                    context,
                };
                P::plan(world, from, to, Decision { source, target: to });
            })
        }
    }));
}

/// Ask one owner to plan both changes. A refusal is final for this offer.
///
/// # Safety
/// Both ports must belong to this registered group. The callback may only
/// submit valid borrowed edits synchronously and may not retain any pointer.
pub unsafe fn settle(world: World<'_>, callback: Callback, from: Request, to: Request) -> bool {
    if !from.matches_target(to) {
        return false;
    }
    // SAFETY: the complete journal table includes the archive operation.
    let Ok(tx) = (unsafe {
        crate::require_interface::<abi::MultiEntityCasV1Archive>(abi::MULTI_ENTITY_CAS, 1)
    }) else {
        return false;
    };
    let raw = world.raw();
    let mut offer = Offer {
        request: from,
        partner: Some(to),
        committed: false,
        // SAFETY: all edits are borrowed until the journal decision returns.
        apply: Some(&mut |cells, archive| unsafe {
            if let Some(edit) = archive {
                (tx.compare_archive)(raw, cells.as_ptr(), cells.len(), edit)
            } else {
                (tx.base.compare)(raw, cells.as_ptr(), cells.len())
            }
        }),
    };
    // SAFETY: the group is registered and cannot outlive the stack offer.
    unsafe { callback(raw, from, to, submit, (&raw mut offer).cast()) };
    offer.committed
}
