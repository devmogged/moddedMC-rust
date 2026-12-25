//! Shared sided fluid handlers. Amounts are in millibuckets.
use crate::{InterfaceUnavailable, Pos, abi, content::World, services};
use std::ffi::c_void;

/// Each sink call describes one tank, including empty tanks.
pub type TankVisit = unsafe extern "C" fn(*mut c_void, abi::Str, u32, u32);
pub type Query =
    unsafe extern "C" fn(abi::WorldRef, Pos, u8, *mut std::ffi::c_void, TankVisit) -> bool;
pub type Transfer = unsafe extern "C" fn(abi::WorldRef, Pos, u8, abi::Str, u32, bool, bool) -> u32;

pub const NAME: &str = "moddedmc:fluid_handlers";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub query: Query,
    pub transfer: Transfer,
}

/// Optional appended query for providers that expose exact fluid resources.
/// Legacy query/transfer offsets and their ID-only semantics are unchanged.
#[repr(C)]
pub struct ResourceTable {
    pub base: Table,
    pub query_resources:
        unsafe extern "C" fn(abi::WorldRef, Pos, u8, *mut c_void, super::item_fluid::Visit) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(ResourceTable, base) == 0);
    assert!(std::mem::offset_of!(ResourceTable, query_resources) == size_of::<Table>());
};

pub const STOCK_VERSION: u32 = 1;

/// Publish as "<package ID>:fluid_stock_view" only for read-only owned reservoirs.
#[repr(C)]
pub struct StockTable {
    pub size: usize,
    pub read:
        unsafe extern "C" fn(abi::WorldRef, *const abi::FluidStockRequest) -> abi::FluidStockAmount,
}

pub struct StockRequest<'a> {
    pub position: Pos,
    pub face: u8,
    pub state: u32,
    pub incarnation: u64,
    pub saved: &'a [u8],
    pub fluid: &'a str,
    pub components: &'a [u8],
}

pub enum StockObservation {
    Unsupported,
    Refused,
    Loaded { bank: Pos, amount: u32 },
}

pub trait ExactFluidStock {
    /// Return one canonical loaded physical bank and its exact measured amount.
    /// This is a pure read of only the same owner's cells in this world; no
    /// notifications, archives, mutations or callbacks into other providers.
    fn read(world: World<'_>, request: StockRequest<'_>) -> StockObservation;
}

impl StockTable {
    pub const fn exact<P: ExactFluidStock>() -> Self {
        Self {
            size: size_of::<Self>(),
            read: invoke_stock::<P>,
        }
    }
}

#[repr(C)]
pub struct StockTableV2 {
    pub base: StockTable,
    pub variants: unsafe extern "C" fn(
        abi::WorldRef,
        *const abi::FluidStockRequest,
        *mut c_void,
        super::item_fluid::Visit,
    ) -> abi::FluidStockAmount,
}

const _: () = {
    assert!(std::mem::offset_of!(StockTableV2, base) == 0);
    assert!(std::mem::offset_of!(StockTableV2, variants) == size_of::<StockTable>());
};

pub enum StockVariantsObservation {
    Unsupported,
    Refused,
    Loaded {
        bank: Pos,
        tanks: Vec<super::item_fluid::Tank>,
    },
}

pub trait ExactFluidStockVariants: ExactFluidStock {
    /// Lend exact typed compartments of this canonical bank that are visible
    /// through the touched side. Emit a valid empty tank when none matches
    /// the base ID, so a loaded empty bank is not confused with refusal.
    fn variants(world: World<'_>, request: StockRequest<'_>) -> StockVariantsObservation;
}

impl StockTableV2 {
    pub const fn exact<P: ExactFluidStockVariants>() -> Self {
        Self {
            base: StockTable {
                size: size_of::<Self>(),
                read: invoke_stock::<P>,
            },
            variants: invoke_variants::<P>,
        }
    }
}

const fn stock_result(status: u8, bank: Pos, amount: u32) -> abi::FluidStockAmount {
    abi::FluidStockAmount {
        status,
        bank,
        amount,
    }
}

fn with_stock_request<T>(
    raw: abi::WorldRef,
    request: *const abi::FluidStockRequest,
    observe: impl FnOnce(World<'_>, StockRequest<'_>) -> T + std::panic::UnwindSafe,
) -> Option<T> {
    // SAFETY: the Host holds this request and immutable checked spans during the call.
    let request = unsafe { request.as_ref() }?;
    if request.face >= 6
        || request.incarnation == 0
        || request.expected.ptr.is_null()
        || !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&request.expected.len)
        || request.fluid.ptr.is_null()
        || !(1..=1024).contains(&request.fluid.len)
        || request.components.len > abi::MAX_STACK_BYTES
        || (request.components.len != 0 && request.components.ptr.is_null())
    {
        return None;
    }
    std::panic::catch_unwind(|| {
        // SAFETY: the descriptors passed the bounds above and the world is lent synchronously.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                observe(
                    world,
                    StockRequest {
                        position: request.position,
                        face: request.face,
                        state: request.state,
                        incarnation: request.incarnation,
                        saved: request.expected.bytes(),
                        fluid: request.fluid.str(),
                        components: request.components.bytes(),
                    },
                )
            })
        }
    })
    .ok()
    .flatten()
}

unsafe extern "C" fn invoke_stock<P: ExactFluidStock>(
    raw: abi::WorldRef,
    request: *const abi::FluidStockRequest,
) -> abi::FluidStockAmount {
    match with_stock_request(raw, request, P::read) {
        Some(StockObservation::Loaded { bank, amount }) => {
            stock_result(abi::FLUID_STOCK_LOADED, bank, amount)
        }
        Some(StockObservation::Unsupported) => {
            stock_result(abi::FLUID_STOCK_UNSUPPORTED, Pos::default(), 0)
        }
        _ => stock_result(abi::FLUID_STOCK_REFUSED, Pos::default(), 0),
    }
}

/// Forward already validated typed rows synchronously to a caller's visitor.
///
/// # Safety
/// The context and visitor must remain valid for every call in this iteration.
pub unsafe fn visit_stock_tanks(
    tanks: &[super::item_fluid::Tank],
    context: *mut c_void,
    visit: super::item_fluid::Visit,
) {
    for tank in tanks {
        let (id, components) = tank.fluid.as_ref().map_or(("", &[][..]), |fluid| {
            (fluid.id.as_str(), fluid.components.as_slice())
        });
        // SAFETY: the caller owns the visitor/context, and rows are borrowed until return.
        unsafe {
            visit(
                context,
                abi::Str::from(id),
                abi::Str::new(components),
                tank.amount,
                tank.capacity,
            )
        }
    }
}

unsafe extern "C" fn invoke_variants<P: ExactFluidStockVariants>(
    raw: abi::WorldRef,
    request: *const abi::FluidStockRequest,
    context: *mut c_void,
    visit: super::item_fluid::Visit,
) -> abi::FluidStockAmount {
    match with_stock_request(raw, request, P::variants) {
        Some(StockVariantsObservation::Loaded { bank, tanks }) => {
            // SAFETY: the Host lends its validated synchronous visitor.
            unsafe { visit_stock_tanks(&tanks, context, visit) };
            stock_result(abi::FLUID_STOCK_LOADED, bank, 0)
        }
        Some(StockVariantsObservation::Unsupported) => {
            stock_result(abi::FLUID_STOCK_UNSUPPORTED, Pos::default(), 0)
        }
        _ => stock_result(abi::FLUID_STOCK_REFUSED, Pos::default(), 0),
    }
}

/// Pure saved-image planner for durable fluid exchange. Publish as
/// `<package ID>:fluid_transfer_plan` v1. Return true and emit exactly
/// one complete replacement entity NBT at key zero only if the requested
/// amount, fluid id/components and face can be honored exactly. No world
/// calls, callbacks, side effects or mutations of other cells are permitted.
#[repr(C)]
pub struct PlanTable {
    pub size: usize,
    pub plan: unsafe extern "C" fn(
        state: u32,
        face: u8,
        entity: abi::Str,
        fluid: abi::Str,
        components: abi::Str,
        amount: u32,
        insert: bool,
        out: abi::Sink,
    ) -> bool,
}

pub struct PlanRequest<'a> {
    pub state: u32,
    pub face: u8,
    pub saved: &'a [u8],
    pub fluid: &'a str,
    /// Empty for the default resource, otherwise a named-root component patch.
    pub components: &'a [u8],
    pub amount: u32,
    pub insert: bool,
}

/// A package's pure policy for one observed endpoint. The returned count and
/// image describe the same exchange. Partial and overlarge quotes never leave
/// the provider through the exact plan service.
pub trait ExactFluidPlan {
    fn exchange(request: PlanRequest<'_>) -> Option<(u32, Vec<u8>)>;
}

impl PlanTable {
    pub const fn exact<P: ExactFluidPlan>() -> Self {
        Self {
            size: size_of::<Self>(),
            plan: exact_plan::<P>,
        }
    }
}

unsafe extern "C" fn exact_plan<P: ExactFluidPlan>(
    state: u32,
    face: u8,
    saved: abi::Str,
    fluid: abi::Str,
    components: abi::Str,
    amount: u32,
    insert: bool,
    out: abi::Sink,
) -> bool {
    std::panic::catch_unwind(|| {
        if face >= 6
            || amount == 0
            || !(1..=1024).contains(&fluid.len)
            || !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&saved.len)
            || components.len > abi::MAX_STACK_BYTES
            || fluid.ptr.is_null()
            || saved.ptr.is_null()
            || (components.len != 0 && components.ptr.is_null())
        {
            return None;
        }
        // SAFETY: the host lends these bounded, immutable input spans for this call.
        let (fluid, saved, components) =
            unsafe { (fluid.str(), saved.bytes(), components.bytes()) };
        if fluid.is_empty() {
            return None;
        }
        let (accepted, replacement) = P::exchange(PlanRequest {
            state,
            face,
            saved,
            fluid,
            components,
            amount,
            insert,
        })?;
        if accepted != amount || !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&replacement.len()) {
            return None;
        }
        // SAFETY: the synchronous sink copies the entire image before returning.
        unsafe { (out.put)(out.ctx, 0, abi::Str::new(&replacement)) };
        Some(())
    })
    .ok()
    .flatten()
    .is_some()
}

/// The live proposal has one borrowed world and one native-owned submission.
pub type LiveFluidSubmit = unsafe extern "C" fn(
    *mut c_void,
    u32,
    *const abi::ContentEntityEdit,
    usize,
    *const abi::OutputArchiveEdit,
) -> bool;
pub type LiveFluidCallback = unsafe extern "C" fn(
    abi::WorldRef,
    *const abi::FluidProviderEdit,
    bool,
    LiveFluidSubmit,
    *mut c_void,
);

/// The optional owner service prefix extension. Publish this table under the
/// existing `<provider>:fluid_transfer_plan` name and version.
#[repr(C)]
pub struct LivePlanTable {
    pub base: PlanTable,
    pub live: LiveFluidCallback,
}

impl LivePlanTable {
    pub const fn exact<Ordinary: ExactFluidPlan, Live: LiveExactFluidPlan>() -> Self {
        Self {
            base: PlanTable {
                size: size_of::<Self>(),
                plan: exact_plan::<Ordinary>,
            },
            live: invoke_live::<Live>,
        }
    }
}

/// Explicit opt-in to the same pure proposal on a linked catalogue thread.
#[repr(C)]
pub struct LinkedPlanTable {
    pub base: LivePlanTable,
    pub linked: LiveFluidCallback,
}

const _: () = {
    assert!(std::mem::offset_of!(LinkedPlanTable, base) == 0);
    assert!(std::mem::offset_of!(LinkedPlanTable, linked) == size_of::<LivePlanTable>());
};

impl LinkedPlanTable {
    /// Opt in only if every proposal path can run against borrowed loaded state
    /// without tick ownership or changing live state before payment. Presentation
    /// may refresh from committed data only after the one-shot decision succeeds.
    pub const fn exact<Ordinary: ExactFluidPlan, Live: LiveExactFluidPlan>() -> Self {
        let mut base = LivePlanTable::exact::<Ordinary, Live>();
        base.base.size = size_of::<Self>();
        Self {
            base,
            linked: invoke_live::<Live>,
        }
    }
}

/// An owner-published insertion plan that submits only fluid actually retained.
#[repr(C)]
pub struct RetainedPlanTable {
    pub size: usize,
    pub retained: LiveFluidCallback,
}

impl RetainedPlanTable {
    pub const fn exact<P: LiveExactFluidPlan>() -> Self {
        Self {
            size: size_of::<Self>(),
            retained: invoke_live::<P>,
        }
    }
}

/// Publish an ordinary same-world retained-only insertion plan in this package's namespace.
///
/// The quote may submit a nonzero retained prefix. Compare must replan the exact offered
/// quantity against the current physical cells. Always/overflow acceptance is not retained
/// stock; submit no archive, no discarded amount, and no mutation before the decision.
pub fn register_retained_plan<P: LiveExactFluidPlan>(
    registry: &mut crate::Registry<'_>,
    namespace: &str,
) -> Result<(), crate::RegistrationError> {
    let table: &'static RetainedPlanTable = const { &RetainedPlanTable::exact::<P>() };
    let services =
        services::require_host().map_err(|_| crate::RegistrationError::InvalidDefinition)?;
    // SAFETY: the promoted table is immutable, process-lifetime, and has the published layout.
    unsafe {
        services.publish(
            registry,
            &format!("{namespace}:fluid_retained_plan"),
            PLAN_VERSION,
            std::ptr::from_ref(table).cast(),
        )
    }
}

pub struct LivePlanRequest<'a> {
    pub position: Pos,
    pub face: u8,
    pub expected: &'a crate::content::EntitySnapshot,
    pub fluid: &'a str,
    pub components: &'a [u8],
    pub amount: u32,
    pub insert: bool,
    pub simulate: bool,
}

pub trait LiveExactFluidPlan {
    /// Only stage a plan from the exact physical port. On simulation report
    /// the amount actually retained/drained; on compare submit only the whole
    /// requested amount. Never write cells, archives, or offer notifications
    /// independently. Cached views may be refreshed after committed success.
    fn plan(world: World<'_>, request: LivePlanRequest<'_>, decision: LiveFluidDecision<'_>);
}

/// A synchronous one-shot proposal, never an authorization to edit another owner.
pub struct LiveFluidDecision<'a> {
    callback: LiveFluidSubmit,
    context: *mut c_void,
    lifetime: std::marker::PhantomData<&'a mut ()>,
}

impl LiveFluidDecision<'_> {
    pub fn submit(
        self,
        accepted: u32,
        cells: &[crate::multi_entity_cas::Participant<'_>],
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
    ) -> bool {
        let Some(raw) = crate::multi_entity_cas::encode_participants(cells) else {
            return false;
        };
        let archive = archive.map(|archive| abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        });
        // SAFETY: the provider lends the exact images and the host's single decision only here.
        unsafe {
            (self.callback)(
                self.context,
                accepted,
                raw.as_ptr(),
                raw.len(),
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

unsafe extern "C" fn invoke_live<P: LiveExactFluidPlan>(
    raw: abi::WorldRef,
    edit: *const abi::FluidProviderEdit,
    simulate: bool,
    callback: LiveFluidSubmit,
    context: *mut c_void,
) {
    // SAFETY: the native host borrows this descriptor until the provider returns.
    let Some(edit) = (unsafe { edit.as_ref() }) else {
        return;
    };
    if context.is_null()
        || edit.face >= 6
        || edit.amount == 0
        || edit.incarnation == 0
        || edit.expected.ptr.is_null()
        || !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&edit.expected.len)
        || edit.fluid.ptr.is_null()
        || !(1..=1024).contains(&edit.fluid.len)
        || edit.components.len > abi::MAX_STACK_BYTES
        || (edit.components.len != 0 && edit.components.ptr.is_null())
    {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: all bounded descriptor spans and the world live through this call.
        let (fluid, saved, components) = unsafe {
            (
                edit.fluid.str(),
                edit.expected.bytes(),
                edit.components.bytes(),
            )
        };
        let expected = crate::content::EntitySnapshot {
            state: edit.state,
            incarnation: edit.incarnation,
            nbt: saved.to_vec(),
        };
        // SAFETY: the native host holds the world only for this synchronous proposal.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                P::plan(
                    world,
                    LivePlanRequest {
                        position: edit.position,
                        face: edit.face,
                        expected: &expected,
                        fluid,
                        components,
                        amount: edit.amount,
                        insert: edit.insert,
                        simulate,
                    },
                    LiveFluidDecision {
                        callback,
                        context,
                        lifetime: std::marker::PhantomData,
                    },
                );
            })
        };
    }));
}

pub const PLAN_VERSION: u32 = 1;

/// A provider publishes this same table as `<package ID>:fluid_handlers`
/// using Services::publish. Callbacks must handle the package's blocks,
/// respect the queried face, and never unwind or recursively call this service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tank {
    pub fluid: String,
    pub amount: u32,
    pub capacity: u32,
}

#[derive(Clone, Copy)]
pub struct FluidHandlers(&'static Table, Option<&'static ResourceTable>);

pub fn require() -> Result<FluidHandlers, InterfaceUnavailable> {
    // SAFETY: the name and version identify the published C table.
    if let Ok(extended) = unsafe { services::require::<ResourceTable>(NAME, VERSION) } {
        return Ok(FluidHandlers(&extended.base, Some(extended)));
    }
    // SAFETY: the base layout is required independently on legacy hosts.
    unsafe { services::require(NAME, VERSION) }.map(|base| FluidHandlers(base, None))
}

impl FluidHandlers {
    /// Exact component-bearing tanks, or None on an ID-only provider.
    /// Use the pure provider planner to commit any component-bearing exchange.
    pub fn resources(
        self,
        world: World<'_>,
        pos: Pos,
        face: u8,
    ) -> Option<Vec<super::item_fluid::Tank>> {
        if face >= 6 {
            return None;
        }
        let table = self.1?;
        super::item_fluid::inspect_tanks(|context, visit| {
            // SAFETY: all arguments are borrowed for this synchronous call.
            unsafe { (table.query_resources)(world.raw(), pos, face, context, visit) }
        })
    }

    /// Empty fluid id denotes an empty tank. None means no accessible handler.
    pub fn tanks(self, world: World<'_>, pos: Pos, face: u8) -> Option<Vec<Tank>> {
        if face >= 6 {
            return None;
        }
        let mut tanks = Vec::<Tank>::new();
        // SAFETY: the visitor and borrowed context remain live for the call.
        unsafe { (self.0.query)(world.raw(), pos, face, (&raw mut tanks).cast(), collect) }
            .then_some(tanks)
    }

    /// Returns the accepted amount; simulation must not mutate the endpoint.
    pub fn insert(
        self,
        world: World<'_>,
        pos: Pos,
        face: u8,
        fluid: &str,
        amount: u32,
        simulate: bool,
    ) -> u32 {
        self.transfer(world, pos, face, fluid, amount, true, simulate)
    }

    /// Extract only the requested fluid, returning the actual amount.
    pub fn extract(
        self,
        world: World<'_>,
        pos: Pos,
        face: u8,
        fluid: &str,
        amount: u32,
        simulate: bool,
    ) -> u32 {
        self.transfer(world, pos, face, fluid, amount, false, simulate)
    }

    #[allow(clippy::too_many_arguments)]
    fn transfer(
        self,
        world: World<'_>,
        pos: Pos,
        face: u8,
        fluid: &str,
        amount: u32,
        insert: bool,
        simulate: bool,
    ) -> u32 {
        if face >= 6 || fluid.is_empty() || amount == 0 {
            return 0;
        }
        // SAFETY: world and fluid id are borrowed synchronously.
        let accepted = unsafe {
            (self.0.transfer)(
                world.raw(),
                pos,
                face,
                abi::Str::from(fluid),
                amount,
                insert,
                simulate,
            )
        };
        if accepted <= amount { accepted } else { 0 }
    }
}

pub(super) unsafe extern "C" fn collect(
    ctx: *mut c_void,
    id: abi::Str,
    amount: u32,
    capacity: u32,
) {
    // SAFETY: ctx is the caller's borrowed vector, and id lives for this visit.
    let (tanks, fluid) = unsafe { (&mut *ctx.cast::<Vec<Tank>>(), id.str()) };
    if capacity > 0 && amount <= capacity && (amount == 0) == fluid.is_empty() {
        tanks.push(Tank {
            fluid: fluid.to_owned(),
            amount,
            capacity,
        });
    }
}

#[cfg(test)]
mod exact_provider_tests {
    use super::*;

    struct Tank;

    impl ExactFluidPlan for Tank {
        fn exchange(request: PlanRequest<'_>) -> Option<(u32, Vec<u8>)> {
            (request.state == 15
                && request.face == 2
                && request.fluid == "demo:paint"
                && request.components == b"red"
                && request.saved == b"old"
                && request.insert)
                .then(|| (request.amount.min(250), b"new".to_vec()))
        }
    }

    unsafe extern "C" fn collect_image(ctx: *mut c_void, key: u64, value: abi::Str) {
        // SAFETY: run() supplies a live Vec and the table lends the replacement.
        let images = unsafe { &mut *ctx.cast::<Vec<(u64, Vec<u8>)>>() };
        images.push((key, unsafe { value.bytes() }.to_vec()));
    }

    fn run(face: u8, id: &[u8], patch: &[u8], amount: u32) -> (bool, Vec<(u64, Vec<u8>)>) {
        let table = PlanTable::exact::<Tank>();
        let mut images: Vec<(u64, Vec<u8>)> = Vec::new();
        // SAFETY: all borrowed inputs and the sink are live until the table returns.
        let accepted = unsafe {
            (table.plan)(
                15,
                face,
                abi::Str::new(b"old"),
                abi::Str::new(id),
                abi::Str::new(patch),
                amount,
                true,
                abi::Sink {
                    ctx: (&raw mut images).cast::<c_void>(),
                    put: collect_image,
                },
            )
        };
        (accepted, images)
    }

    #[test]
    fn whole_fluid_plan_emits_one_exact_after_image() {
        let (accepted, images) = run(2, b"demo:paint", b"red", 250);
        assert!(accepted);
        assert_eq!(images, [(0, b"new".to_vec())]);
    }

    #[test]
    fn whole_fluid_plan_never_emits_partial_or_refused_images() {
        for (face, id, patch, count) in [
            (2u8, b"demo:paint".as_slice(), b"red".as_slice(), 251u32),
            (2, b"demo:paint", b"blue", 250),
            (3, b"demo:paint", b"red", 250),
            (6, b"demo:paint", b"red", 250),
            (2, &[0xff], b"red", 250),
            (2, b"demo:paint", b"red", 0),
        ] {
            assert_eq!(run(face, id, patch, count), (false, Vec::new()));
        }
    }
}
