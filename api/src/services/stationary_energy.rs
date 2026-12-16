//! Generic stationary block FE capability. Registration is by block identity;
//! each owner implements its own sided storage, configuration and guarded
//! writes. All calls use the live synchronous world callback.
use crate::{InterfaceUnavailable, Pos, abi, content::World, services};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

pub mod settlement;

pub const NAME: &str = "create:stationary_energy";
pub const VERSION: u32 = 1;
pub const RECEIVE: u8 = 1;
pub const EXTRACT: u8 = 2;
pub const BOTH: u8 = RECEIVE | EXTRACT;

// Direction is the queried endpoint's face (0 down, 1 up, 2 north,
// 3 south, 4 west, 5 east). No unsided sentinel is supported.
pub type AccessCallback = unsafe extern "C" fn(abi::WorldRef, Pos, u8) -> u8;
pub type TransferCallback = unsafe extern "C" fn(abi::WorldRef, Pos, u8, i64, bool, bool) -> i64;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, AccessCallback, TransferCallback) -> bool,
    pub access: AccessCallback,
    pub transfer: TransferCallback,
}

/// Additive suffix to the original v1 table. Old providers and consumers
/// retain the leaf-only contract; composite providers explicitly opt in.
#[repr(C)]
pub struct RoutingTable {
    pub base: Table,
    pub declare_composite: unsafe extern "C" fn(abi::Str, AccessCallback, TransferCallback) -> bool,
}

/// Physical store identity and total available FE for the requested direction.
/// All aliases of a store must return the same identity and total, irrespective
/// of face or per-call transfer limit. The slot distinguishes independent
/// stores at one canonical position.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StoreQuote {
    pub pos: Pos,
    pub slot: u32,
    pub available: i64,
}

pub type QuoteCallback =
    unsafe extern "C" fn(abi::WorldRef, Pos, u8, bool, *mut StoreQuote) -> bool;

/// One owner-local bandwidth budget. IDs must uniquely identify live path
/// resources within the provider for the duration of a synchronous route.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BudgetEntry {
    pub id: u64,
    pub available: i64,
}

#[repr(C)]
pub struct IdentifiedTable {
    pub base: RoutingTable,
    pub declare_identified:
        unsafe extern "C" fn(abi::Str, AccessCallback, TransferCallback, QuoteCallback) -> bool,
    pub reserve_simulated: unsafe extern "C" fn(*const BudgetEntry, usize, i64) -> i64,
    pub refund_simulated: unsafe extern "C" fn(*const BudgetEntry, usize, i64),
}

pub type SinkCallback = unsafe extern "C" fn(*mut std::ffi::c_void, i64) -> i64;
pub type ExtractCallback =
    unsafe extern "C" fn(abi::WorldRef, Pos, u8, i64, SinkCallback, *mut std::ffi::c_void) -> i64;

/// Additive owner-settled extraction. The provider must reserve its own FE,
/// release owner locks, invoke the sink exactly once, and refund rejection
/// to the original physical store (even for extract-only capabilities).
#[repr(C)]
pub struct ExtractionTable {
    pub base: IdentifiedTable,
    pub declare_extractor: unsafe extern "C" fn(abi::Str, ExtractCallback) -> bool,
    pub move_to: unsafe extern "C" fn(abi::WorldRef, Pos, u8, Pos, u8, i64) -> i64,
}

/// Optional v1 suffix for owners that can lend exact storage edits.
#[repr(C)]
pub struct SettlementTable {
    pub base: ExtractionTable,
    pub declare_settler: unsafe extern "C" fn(abi::Str, settlement::Callback) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(SettlementTable, base) == 0);
    assert!(std::mem::offset_of!(SettlementTable, declare_settler) == size_of::<ExtractionTable>());
    assert!(size_of::<SettlementTable>() == size_of::<ExtractionTable>() + size_of::<usize>());
};

pub struct Sink<'a> {
    callback: SinkCallback,
    context: *mut std::ffi::c_void,
    _borrow: std::marker::PhantomData<&'a mut ()>,
}

impl Sink<'_> {
    pub(crate) fn into_raw(self) -> (SinkCallback, *mut std::ffi::c_void) {
        (self.callback, self.context)
    }
    pub fn accept(self, reserved: i64) -> i64 {
        if reserved <= 0 {
            return 0;
        }
        // SAFETY: the dispatcher lends this single-use callback synchronously.
        checked_amount(reserved, unsafe { (self.callback)(self.context, reserved) })
    }
}

pub type Extractor = fn(World<'_>, Pos, u8, i64, Sink<'_>) -> i64;
static EXTRACTOR: OnceLock<Extractor> = OnceLock::new();

pub type Quote = fn(World<'_>, Pos, u8, bool) -> Option<StoreQuote>;
static QUOTE: OnceLock<Quote> = OnceLock::new();

pub type Access = fn(World<'_>, Pos, u8) -> u8;
pub type Transfer = fn(World<'_>, Pos, u8, i64, bool, bool) -> i64;
static PROVIDER: OnceLock<(Access, Transfer)> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct StationaryEnergy(
    &'static Table,
    Option<&'static RoutingTable>,
    Option<&'static IdentifiedTable>,
    Option<&'static ExtractionTable>,
);

pub fn require() -> Result<StationaryEnergy, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify this immutable C table.
    let base = unsafe { services::require(NAME, VERSION) }?;
    let routing = unsafe { services::require(NAME, VERSION) }.ok();
    let identified = unsafe { services::require(NAME, VERSION) }.ok();
    let extraction = unsafe { services::require(NAME, VERSION) }.ok();
    Ok(StationaryEnergy(base, routing, identified, extraction))
}

/// Composite providers require the full capacity and bandwidth accounting
/// extension at startup rather than silently dropping simulated transfers.
pub fn require_accounting() -> Result<StationaryEnergy, InterfaceUnavailable> {
    let service = require()?;
    if service.2.is_some() {
        Ok(service)
    } else {
        Err(InterfaceUnavailable {
            name: NAME,
            version: VERSION,
        })
    }
}

pub fn require_extraction() -> Result<StationaryEnergy, InterfaceUnavailable> {
    let service = require_accounting()?;
    if service.3.is_some() {
        Ok(service)
    } else {
        Err(InterfaceUnavailable {
            name: NAME,
            version: VERSION,
        })
    }
}

impl StationaryEnergy {
    /// Declare the block's provider during registration. Access reports
    /// capabilities even if the store is currently full or empty; simulation
    /// returns the amount available now without changing anything. The real
    /// callback must return only FE actually committed to/removed from its
    /// owner. It must not recurse into this service or call another endpoint.
    /// Each DLL supplies one pair of dispatch functions for its block ids.
    pub fn declare(self, block: &str, access: Access, transfer: Transfer) -> bool {
        let prior = PROVIDER.get_or_init(|| (access, transfer));
        if !std::ptr::fn_addr_eq(prior.0, access) || !std::ptr::fn_addr_eq(prior.1, transfer) {
            return false;
        }
        // SAFETY: the name is borrowed synchronously and both callbacks static.
        unsafe { (self.0.declare)(abi::Str::from(block), access_callback, transfer_callback) }
    }

    /// Opt in to bounded nested endpoint calls during transfer. Access must
    /// remain a leaf query. Simulated transfers may only simulate nested
    /// transfers. Release all owner locks before entering another endpoint.
    /// The caller owns any path-budget reservation and simulation accounting.
    pub fn declare_composite(self, block: &str, access: Access, transfer: Transfer) -> bool {
        // SAFETY: the named service's additive suffix is checked for size.
        let Some(table) = self.1 else {
            return false;
        };
        let prior = PROVIDER.get_or_init(|| (access, transfer));
        if !std::ptr::fn_addr_eq(prior.0, access) || !std::ptr::fn_addr_eq(prior.1, transfer) {
            return false;
        }
        // SAFETY: the name is borrowed synchronously and both callbacks static.
        unsafe {
            (table.declare_composite)(abi::Str::from(block), access_callback, transfer_callback)
        }
    }

    /// Declare a leaf with a physical-store quote for composite routing.
    /// Quotes are read-only; a missing quote rejects nested transfers. Older
    /// service implementations remain usable through ordinary leaf dispatch.
    pub fn declare_identified(
        self,
        block: &str,
        access: Access,
        transfer: Transfer,
        quote: Quote,
    ) -> bool {
        // SAFETY: the complete extension is checked before accessing it.
        let Some(table) = self.2 else {
            return self.declare(block, access, transfer);
        };
        let prior = PROVIDER.get_or_init(|| (access, transfer));
        let prior_quote = QUOTE.get_or_init(|| quote);
        if !std::ptr::fn_addr_eq(prior.0, access)
            || !std::ptr::fn_addr_eq(prior.1, transfer)
            || !std::ptr::fn_addr_eq(*prior_quote, quote)
        {
            return false;
        }
        // SAFETY: the name is borrowed synchronously; callbacks are static.
        unsafe {
            (table.declare_identified)(
                abi::Str::from(block),
                access_callback,
                transfer_callback,
                quote_callback,
            )
        }
    }

    /// Opt an identified source into owner-settled extraction. Older Create
    /// versions retain direct transfers but cannot initiate this operation.
    pub fn declare_extractor(self, block: &str, extractor: Extractor) -> bool {
        let Some(table) = self.3 else {
            return true;
        };
        if !std::ptr::fn_addr_eq(*EXTRACTOR.get_or_init(|| extractor), extractor) {
            return false;
        }
        // SAFETY: the name is borrowed and the trampoline is static.
        unsafe { (table.declare_extractor)(abi::Str::from(block), extract_callback) }
    }

    pub fn move_to(
        self,
        world: World<'_>,
        source: Pos,
        source_face: u8,
        target: Pos,
        target_face: u8,
        amount: i64,
    ) -> i64 {
        let Some(table) = self.3 else {
            return 0;
        };
        if source_face >= 6 || target_face >= 6 || amount <= 0 {
            return 0;
        }
        // SAFETY: the world is borrowed synchronously for the complete route.
        checked_amount(amount, unsafe {
            (table.move_to)(
                world.raw(),
                source,
                source_face,
                target,
                target_face,
                amount,
            )
        })
    }

    /// Reserve every edge in a simulated path without changing live state.
    /// Only valid inside a composite simulation callback. The dispatcher
    /// scopes the overlay to the outermost simulated call and owning DLL.
    pub fn reserve_simulated(self, path: &[BudgetEntry], requested: i64) -> i64 {
        let Some(table) = self.2 else {
            return 0;
        };
        checked_amount(requested, unsafe {
            (table.reserve_simulated)(path.as_ptr(), path.len(), requested)
        })
    }

    /// Return the unaccepted part of a reservation to all the same edges.
    pub fn refund_simulated(self, path: &[BudgetEntry], unaccepted: i64) {
        if unaccepted <= 0 {
            return;
        }
        if let Some(table) = self.2 {
            unsafe { (table.refund_simulated)(path.as_ptr(), path.len(), unaccepted) }
        }
    }
    pub fn access(self, world: World<'_>, pos: Pos, face: u8) -> u8 {
        if face >= 6 {
            return 0;
        }
        // SAFETY: world is borrowed for this synchronous query.
        unsafe { (self.0.access)(world.raw(), pos, face) & BOTH }
    }
    /// Returns actual accepted FE. This is a one-owner operation, not an
    /// atomic two-block transfer; callers own source debit and rollback.
    pub fn transfer(
        self,
        world: World<'_>,
        pos: Pos,
        face: u8,
        amount: i64,
        receive: bool,
        simulate: bool,
    ) -> i64 {
        if amount <= 0 || face >= 6 {
            return 0;
        }
        // SAFETY: world is borrowed for this synchronous call.
        let accepted =
            unsafe { (self.0.transfer)(world.raw(), pos, face, amount, receive, simulate) };
        checked_amount(amount, accepted)
    }
}

unsafe extern "C" fn extract_callback(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    amount: i64,
    callback: SinkCallback,
    context: *mut std::ffi::c_void,
) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(extractor) = EXTRACTOR.get() else {
            return 0;
        };
        if face >= 6 || amount <= 0 || context.is_null() {
            return 0;
        }
        // SAFETY: the dispatcher lends the world and sink until this call returns.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                checked_amount(
                    amount,
                    extractor(
                        world,
                        pos,
                        face,
                        amount,
                        Sink {
                            callback,
                            context,
                            _borrow: std::marker::PhantomData,
                        },
                    ),
                )
            })
        }
        .unwrap_or(0)
    }))
    .unwrap_or(0)
}

/// # Safety
/// The registered provider implements the extraction contract and must not
/// retain the world or sink. The sink may be invoked only synchronously.
pub unsafe fn invoke_extractor<F: FnOnce(i64) -> i64>(
    callback: ExtractCallback,
    world: World<'_>,
    pos: Pos,
    face: u8,
    amount: i64,
    sink: F,
) -> i64 {
    unsafe extern "C" fn accept<F: FnOnce(i64) -> i64>(raw: *mut std::ffi::c_void, n: i64) -> i64 {
        catch_unwind(AssertUnwindSafe(|| {
            if raw.is_null() || n <= 0 {
                return 0;
            }
            // SAFETY: the caller lends a live Option<F> for this call only.
            let sink = unsafe { &mut *raw.cast::<Option<F>>() };
            sink.take().map_or(0, |f| checked_amount(n, f(n)))
        }))
        .unwrap_or(0)
    }
    let mut sink = Some(sink);
    // SAFETY: the context and world remain valid until the callback returns.
    checked_amount(amount, unsafe {
        callback(
            world.raw(),
            pos,
            face,
            amount,
            accept::<F>,
            (&raw mut sink).cast(),
        )
    })
}

/// # Safety
/// The registered callback must accept the live borrowed world and output
/// pointer, must not retain either, and must not mutate any storage.
pub unsafe fn invoke_quote(
    callback: QuoteCallback,
    world: World<'_>,
    pos: Pos,
    face: u8,
    receive: bool,
) -> Option<StoreQuote> {
    if face >= 6 {
        return None;
    }
    let mut quote = StoreQuote::default();
    (unsafe { callback(world.raw(), pos, face, receive, &mut quote) } && quote.available >= 0)
        .then_some(quote)
}

unsafe extern "C" fn quote_callback(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    receive: bool,
    out: *mut StoreQuote,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(quote) = QUOTE.get() else {
            return false;
        };
        if out.is_null() || face >= 6 {
            return false;
        }
        let Some(value) = (unsafe {
            services::with_borrowed_world(raw, |world| quote(world, pos, face, receive))
        })
        .flatten() else {
            return false;
        };
        if value.available < 0 {
            return false;
        }
        // SAFETY: the synchronous caller supplied a writable output pointer.
        unsafe { out.write(value) };
        true
    }))
    .unwrap_or(false)
}

pub fn checked_amount(requested: i64, accepted: i64) -> i64 {
    if requested > 0 && (0..=requested).contains(&accepted) {
        accepted
    } else {
        0
    }
}

/// # Safety
/// The registered callback must implement the documented ABI and accept
/// the live borrowed world. The provider must not retain the handle.
pub unsafe fn invoke_access(callback: AccessCallback, world: World<'_>, pos: Pos, face: u8) -> u8 {
    if face >= 6 {
        return 0;
    }
    unsafe { callback(world.raw(), pos, face) & BOTH }
}

/// # Safety
/// The callback must implement the documented ABI, respect simulation and
/// return only the amount committed by its owner.
pub unsafe fn invoke_transfer(
    callback: TransferCallback,
    world: World<'_>,
    pos: Pos,
    face: u8,
    amount: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    if amount <= 0 || face >= 6 {
        return 0;
    }
    checked_amount(amount, unsafe {
        callback(world.raw(), pos, face, amount, receive, simulate)
    })
}

unsafe extern "C" fn access_callback(raw: abi::WorldRef, pos: Pos, face: u8) -> u8 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some((access, _)) = PROVIDER.get() else {
            return 0;
        };
        if face >= 6 {
            return 0;
        }
        unsafe { services::with_borrowed_world(raw, |world| access(world, pos, face) & BOTH) }
            .unwrap_or(0)
    }))
    .unwrap_or(0)
}

unsafe extern "C" fn transfer_callback(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    amount: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some((access, transfer)) = PROVIDER.get() else {
            return 0;
        };
        if amount <= 0 || face >= 6 {
            return 0;
        }
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let needed = if receive { RECEIVE } else { EXTRACT };
                if access(world, pos, face) & needed == 0 {
                    return 0;
                }
                checked_amount(
                    amount,
                    transfer(world, pos, face, amount, receive, simulate),
                )
            })
        }
        .unwrap_or(0)
    }))
    .unwrap_or(0)
}
