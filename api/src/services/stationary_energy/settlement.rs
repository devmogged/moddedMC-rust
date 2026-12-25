//! Lend two owner proposals to one host journal decision. The service accounts
//! only for the amount whose decision actually committed, even if a provider
//! returns early or tries to submit the same offer twice.
use super::{NAME, SettlementTable, StoreQuote, VERSION};
use crate::{
    Pos, abi, block_output::ArchiveEdit, content::World, multi_entity_cas::Participant, services,
};
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
};

pub mod group;

/// A rebuilt dispatcher advertises that it can settle two independent existing
/// archive owners. The original service and group-referral offsets stay intact.
#[repr(C)]
pub struct GuardedArchivePairTable {
    pub base: group::Table,
    pub supports_guarded_archive_pair: unsafe extern "C" fn() -> bool,
}

/// True only when the currently loaded dispatcher and host both implement the
/// guarded pair. Providers must not change their legacy routes on partial upgrades.
pub fn guarded_archive_pair_available() -> bool {
    // SAFETY: both immutable tables are size-checked under their published identities.
    unsafe {
        crate::require_interface::<abi::MultiEntityCasV10>(abi::MULTI_ENTITY_CAS, 10).is_ok()
            && services::require::<GuardedArchivePairTable>(NAME, VERSION)
                .is_ok_and(|table| (table.supports_guarded_archive_pair)())
    }
}

/// One side of an exact transfer, after simulation and route admission.
/// Recheck the physical identity, sided access, amount and current capacity.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub port: Pos,
    pub face: u8,
    pub receive: bool,
    pub store: StoreQuote,
    pub amount: i64,
}

impl Request {
    fn valid(self) -> bool {
        self.face < 6 && self.amount > 0 && self.amount <= self.store.available
    }

    fn matches_target(self, to: Self) -> bool {
        self.valid()
            && to.valid()
            && !self.receive
            && to.receive
            && self.amount == to.amount
            && self.port != to.port
            && (self.store.pos, self.store.slot) != (to.store.pos, to.store.slot)
    }
}

const _: () = {
    assert!(std::mem::offset_of!(Request, port) == 0);
    assert!(std::mem::offset_of!(Request, face) == size_of::<Pos>());
    assert!(std::mem::offset_of!(Request, receive) == size_of::<Pos>() + 1);
    assert!(std::mem::offset_of!(Request, store) == 16);
    assert!(std::mem::offset_of!(Request, amount) == 16 + size_of::<StoreQuote>());
    assert!(size_of::<Request>() == 24 + size_of::<StoreQuote>());
};

pub type Submit = unsafe extern "C" fn(
    *mut c_void,
    *const abi::ContentEntityEdit,
    usize,
    *const abi::OutputArchiveEdit,
) -> bool;
pub type Callback = unsafe extern "C" fn(abi::WorldRef, Request, Submit, *mut c_void);
pub type Planner = fn(World<'_>, Request, Decision<'_>);

/// Supply an exact proposal for one identified leaf or family of leaves.
pub trait Provider {
    fn plan(world: World<'_>, request: Request, decision: Decision<'_>);
}

/// Register a typed dispatcher for an identified leaf.
pub fn declare<P: Provider>(block: &str) -> bool {
    // SAFETY: this requests the complete additive suffix.
    let Ok(table) = (unsafe { services::require::<SettlementTable>(NAME, VERSION) }) else {
        return false;
    };
    // SAFETY: the block name is borrowed during registration and the callback is static.
    unsafe { (table.declare_settler)(abi::Str::from(block), dispatch::<P>) }
}

unsafe extern "C" fn dispatch<P: Provider>(
    raw: abi::WorldRef,
    request: Request,
    submit: Submit,
    context: *mut c_void,
) {
    // SAFETY: the service lends these arguments for this callback only.
    unsafe { provide(P::plan, raw, request, submit, context) }
}

/// Reborrow a decision for a provider that owns a delegated store.
///
/// # Safety
/// The world and decision must come from the same live, synchronous call.
/// The callback must not retain pointers or unwind across the ABI.
pub unsafe fn provide(
    planner: Planner,
    raw: abi::WorldRef,
    request: Request,
    submit: Submit,
    context: *mut c_void,
) {
    if !request.valid() || context.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the live callback lends both the world and the one-shot decision.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                planner(
                    world,
                    request,
                    Decision {
                        world,
                        request,
                        submit,
                        context,
                    },
                );
            })
        }
    }));
}

/// A provider may submit once or decline by returning. Publish any cached
/// store image only on success. The other owner can run inside this call,
/// so take cache locks with try_lock and never re-enter routing.
pub struct Decision<'a> {
    world: World<'a>,
    request: Request,
    submit: Submit,
    context: *mut c_void,
}

impl Decision<'_> {
    pub(crate) unsafe fn forward(self, callback: Callback) {
        // SAFETY: forwarding consumes the decision during its original borrow.
        unsafe { callback(self.world.raw(), self.request, self.submit, self.context) }
    }

    /// Submit a store whose entire state lives at the exposed port.
    pub fn commit_port(
        self,
        expected: &crate::content::EntitySnapshot,
        replacement: &[u8],
    ) -> bool {
        let position = self.request.port;
        self.commit(
            &[Participant {
                position,
                expected,
                replacement,
            }],
            None,
        )
    }

    /// Submit the physical store and any unchanged alias guards. An archive
    /// store supplies its exact edit and at least the unchanged port cell.
    pub fn commit(self, cells: &[Participant<'_>], archive: Option<ArchiveEdit<'_>>) -> bool {
        let Some(cells) = crate::multi_entity_cas::encode_participants(cells) else {
            return false;
        };
        let archive = archive.map(|edit| abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement: abi::Str::new(edit.replacement),
        });
        // SAFETY: all images and the opaque decision remain live until submission returns.
        unsafe {
            (self.submit)(
                self.context,
                cells.as_ptr(),
                cells.len(),
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

type Propose<'a> =
    dyn FnMut(&[abi::ContentEntityEdit], Option<&abi::OutputArchiveEdit>) -> bool + 'a;

struct Offer<'a> {
    request: Request,
    partner: Option<Request>,
    apply: Option<&'a mut Propose<'a>>,
    committed: bool,
}

unsafe extern "C" fn submit(
    context: *mut c_void,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: invoke lends a unique Offer, used synchronously by this provider.
    let Some(offer) = (unsafe { context.cast::<Offer<'_>>().as_mut() }) else {
        return false;
    };
    let Some(apply) = offer.apply.take() else {
        return false;
    };
    if cells.is_null() || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count) {
        return false;
    }
    // SAFETY: the provider lends count initialized edits and an optional archive.
    let cells = unsafe { std::slice::from_raw_parts(cells, count) };
    let archive = unsafe { archive.as_ref() };
    for request in std::iter::once(offer.request).chain(offer.partner) {
        let required = if archive.is_some() {
            request.port
        } else {
            request.store.pos
        };
        let Some(store) = cells.iter().find(|cell| cell.position == required) else {
            return false;
        };
        // SAFETY: both preimage and proposed bytes are borrowed for this submission.
        if archive.is_none() && unsafe { store.expected.bytes() == store.replacement.bytes() } {
            return false;
        }
    }
    offer.committed = catch_unwind(AssertUnwindSafe(|| apply(cells, archive))).unwrap_or(false);
    offer.committed
}

unsafe fn invoke(
    raw: abi::WorldRef,
    (callback, request): (Callback, Request),
    apply: &mut Propose<'_>,
) -> bool {
    let mut offer = Offer {
        request,
        partner: None,
        apply: Some(apply),
        committed: false,
    };
    // SAFETY: the registered callback may only use the offer before returning.
    unsafe { callback(raw, request, submit, (&raw mut offer).cast()) };
    offer.committed
}

/// Submit a source and receiver through the existing multi-entity journal.
/// No synchronous debit/refund fallback is permitted after an attempted decision.
///
/// # Safety
/// Both callbacks must be registered, synchronous leaf planners. Each may
/// borrow the world and submit only valid, live descriptors during its call.
pub unsafe fn pair(
    world: World<'_>,
    source: (Callback, Request),
    target: (Callback, Request),
) -> bool {
    let (from, to) = (source.1, target.1);
    if !from.matches_target(to) {
        return false;
    }
    // SAFETY: require the immutable table including the optional archive operation.
    let Ok(tx) = (unsafe {
        crate::require_interface::<abi::MultiEntityCasV1Archive>(abi::MULTI_ENTITY_CAS, 1)
    }) else {
        return false;
    };
    let raw = world.raw();
    // SAFETY: neither planner may outlive the outer call. The journal copies
    // both complete images before the inner proposal's borrows end.
    unsafe {
        invoke(raw, source, &mut |debit, a| {
            invoke(raw, target, &mut |credit, b| {
                if debit.len() + credit.len() > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS {
                    return false;
                }
                if let (Some(source), Some(target)) = (a, b) {
                    let Ok(guarded) = crate::require_interface::<abi::MultiEntityCasV10>(
                        abi::MULTI_ENTITY_CAS,
                        10,
                    ) else {
                        return false;
                    };
                    let debit = abi::GuardedArchivePort {
                        port: from.port,
                        guards: debit.as_ptr(),
                        guard_count: debit.len(),
                        archive: source,
                    };
                    let credit = abi::GuardedArchivePort {
                        port: to.port,
                        guards: credit.as_ptr(),
                        guard_count: credit.len(),
                        archive: target,
                    };
                    return (guarded.compare_guarded_archive_pair)(
                        raw,
                        &raw const debit,
                        &raw const credit,
                    );
                }
                let edits = [debit, credit].concat();
                if let Some(archive) = a.or(b) {
                    (tx.compare_archive)(raw, edits.as_ptr(), edits.len(), archive)
                } else {
                    (tx.base.compare)(raw, edits.as_ptr(), edits.len())
                }
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn repeat(
        _: abi::WorldRef,
        request: Request,
        submit: Submit,
        context: *mut c_void,
    ) {
        let cell = abi::ContentEntityEdit {
            position: request.port,
            state: 1,
            incarnation: 1,
            expected: abi::Str::new(b"old"),
            replacement: abi::Str::new(b"new"),
        };
        // SAFETY: the test offer only inspects the position, synchronously.
        unsafe {
            submit(context, &cell, 1, std::ptr::null());
            let retry = abi::ContentEntityEdit {
                position: request.store.pos,
                ..cell
            };
            submit(context, &retry, 1, std::ptr::null());
        }
    }

    #[test]
    fn shared_owner_must_supply_both_distinct_changed_stores() {
        let from = Request {
            port: Pos::default(),
            face: 3,
            receive: false,
            store: StoreQuote {
                available: 20,
                ..Default::default()
            },
            amount: 20,
        };
        let mut to = Request {
            port: Pos {
                x: 1,
                ..Pos::default()
            },
            receive: true,
            ..from
        };
        assert!(!from.matches_target(to));
        to.store.pos = to.port;
        assert!(from.matches_target(to));
        assert!(!from.matches_target(Request { amount: 19, ..to }));
        assert!(!to.matches_target(from));
        let source = abi::ContentEntityEdit {
            position: from.port,
            state: 1,
            incarnation: 1,
            expected: abi::Str::new(b"full"),
            replacement: abi::Str::new(b"empty"),
        };
        let mut cells = [
            source,
            abi::ContentEntityEdit {
                position: to.port,
                expected: source.replacement,
                replacement: source.expected,
                ..source
            },
        ];
        for (count, unchanged, expected) in [(1, false, false), (2, true, false), (2, false, true)]
        {
            cells[1].replacement = if unchanged {
                source.replacement
            } else {
                source.expected
            };
            let mut offer = Offer {
                request: from,
                partner: Some(to),
                apply: Some(&mut |_, _| true),
                committed: false,
            };
            // SAFETY: both proposals and all byte slices outlive this call.
            let accepted = unsafe {
                submit(
                    (&raw mut offer).cast(),
                    cells.as_ptr(),
                    count,
                    std::ptr::null(),
                )
            };
            assert_eq!(accepted, expected);
            assert_eq!(offer.committed, expected);
        }
    }

    #[test]
    fn repeated_submission_cannot_replace_a_rejected_or_committed_store() {
        let mut request = Request {
            port: Pos::default(),
            face: 1,
            receive: true,
            store: StoreQuote {
                pos: Pos::default(),
                slot: 0,
                available: 100,
            },
            amount: 20,
        };
        for (owner_x, approve, expected_calls) in [(0, true, 1), (0, false, 1), (1, true, 0)] {
            request.store.pos.x = owner_x;
            let mut calls = 0;
            // SAFETY: repeat never reads the world and borrows the offer only during the call.
            let result = unsafe {
                invoke(std::ptr::null(), (repeat, request), &mut |_, _| {
                    calls += 1;
                    approve
                })
            };
            assert_eq!(result, approve && owner_x == 0);
            assert_eq!(calls, expected_calls);
        }
    }
}
