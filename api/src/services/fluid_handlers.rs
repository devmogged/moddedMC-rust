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
