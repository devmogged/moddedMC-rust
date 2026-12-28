//! Declarative mounted FE storage using Create's contraption ownership.
use crate::services::stationary_energy::{Sink, SinkCallback, StoreQuote, settlement};
use crate::{
    InterfaceUnavailable, Pos, abi,
    content::{ContentEvent, World},
    services,
};

pub const NAME: &str = "create:mounted_energy";
pub const VERSION: u32 = 1;

/// Reserved identity in the existing StoreQuote slot namespace for the
/// ordinary base Create bearing CAA intake. External controlled bearings
/// retain their existing u32::MAX identity; no ABI table layout changes.
pub const BASE_CAA_BEARING_SLOT: u32 = u32::MAX - 1;

/// Upright square multiblock. Saved controllers use Size, Height,
/// EnergyCapacity and EnergyContent.energy; members use Controller (int[3]).
/// Block states have exact bottom/top boolean properties.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageSpec {
    pub capacity_per_block: i32,
    pub max_width: u8,
    pub max_height: u8,
}

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare_storage: unsafe extern "C" fn(abi::Str, StorageSpec) -> bool,
    pub declare_interface: unsafe extern "C" fn(abi::Str) -> bool,
    pub transfer: unsafe extern "C" fn(abi::WorldRef, Pos, i32, bool, bool, *mut i32) -> bool,
}

#[repr(C)]
pub struct IdentifiedTable {
    pub base: Table,
    pub quote: unsafe extern "C" fn(abi::WorldRef, Pos, bool, *mut StoreQuote) -> bool,
    pub extract_to:
        unsafe extern "C" fn(abi::WorldRef, Pos, i32, SinkCallback, *mut std::ffi::c_void) -> i64,
}

/// Optional v1 suffix. The live bearing owns both the saved and runtime body.
#[repr(C)]
pub struct SettlementTable {
    pub base: IdentifiedTable,
    pub settle: settlement::Callback,
}

/// Optional v1 suffix for two distinct bodies held in the same bearing registry.
#[repr(C)]
pub struct GroupTable {
    pub base: SettlementTable,
    pub settle_group: settlement::group::Callback,
}

/// Optional v1 suffix. Add-ons forward events for their own placed docks;
/// Create's content subscription doesn't receive them.
#[repr(C)]
pub struct VisualEventsTable {
    pub base: GroupTable,
    pub events: unsafe extern "C" fn(abi::WorldRef, *const ContentEvent, usize),
}

/// Released presentation parameters. This does not alter the paid docking window.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CollarProfile {
    pub ramp: u32,
    pub exponent: f64,
    pub divisor: f64,
    pub step: f64,
    pub scale: f64,
    pub offset: f64,
}

impl CollarProfile {
    #[must_use]
    pub fn is_bounded(self) -> bool {
        (1..=32).contains(&self.ramp)
            && (0.25..=4.).contains(&self.exponent)
            && (0.25..=8.).contains(&self.divisor)
            && (0.015625..=2.).contains(&self.step)
            && (0.0..=2.).contains(&self.scale)
            && (0.0..=2.).contains(&self.offset)
    }
}

/// Optional v1 suffix to opt into a released charging collar without changing settlement.
#[repr(C)]
pub struct CollarProfileTable {
    pub base: VisualEventsTable,
    pub declare_profile: unsafe extern "C" fn(abi::Str, CollarProfile) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(SettlementTable, base) == 0);
    assert!(std::mem::offset_of!(SettlementTable, settle) == size_of::<IdentifiedTable>());
    assert!(size_of::<SettlementTable>() == size_of::<IdentifiedTable>() + size_of::<usize>());
    assert!(std::mem::offset_of!(GroupTable, base) == 0);
    assert!(std::mem::offset_of!(GroupTable, settle_group) == size_of::<SettlementTable>());
    assert!(size_of::<GroupTable>() == size_of::<SettlementTable>() + size_of::<usize>());
    assert!(std::mem::offset_of!(VisualEventsTable, base) == 0);
    assert!(std::mem::offset_of!(VisualEventsTable, events) == size_of::<GroupTable>());
    assert!(size_of::<VisualEventsTable>() == size_of::<GroupTable>() + size_of::<usize>());
    assert!(std::mem::offset_of!(CollarProfileTable, base) == 0);
    assert!(
        std::mem::offset_of!(CollarProfileTable, declare_profile) == size_of::<VisualEventsTable>()
    );
    assert!(size_of::<CollarProfileTable>() == size_of::<VisualEventsTable>() + size_of::<usize>());
};

#[derive(Clone, Copy)]
pub struct MountedEnergy(&'static Table, Option<&'static IdentifiedTable>);

pub fn require() -> Result<MountedEnergy, InterfaceUnavailable> {
    // SAFETY: immutable service table for NAME v1.
    let base = unsafe { services::require(NAME, VERSION) }?;
    let extension = unsafe { services::require(NAME, VERSION) }.ok();
    Ok(MountedEnergy(base, extension))
}

impl MountedEnergy {
    /// False only when the current owner rejects a supplied profile. Older owners
    /// continue to serve the original interface without this presentation suffix.
    pub fn declare_collar_profile(self, block: &str, profile: CollarProfile) -> bool {
        // SAFETY: request the size-checked immutable profile suffix for NAME v1.
        let Ok(table) = (unsafe { services::require::<CollarProfileTable>(NAME, VERSION) }) else {
            return true;
        };
        // SAFETY: the owner borrows the initialized ID bytes through this call only.
        unsafe { (table.declare_profile)(abi::Str::new(block.as_bytes()), profile) }
    }

    /// Refresh the portable display for owner-scoped position events. Old providers
    /// without the optional suffix still serve energy normally.
    pub fn visual_events(self, world: World<'_>, events: &[ContentEvent]) {
        // SAFETY: the provider size is checked before borrowing the world and
        // immutable event storage for this synchronous call.
        if !events.is_empty()
            && let Ok(table) = unsafe { services::require::<VisualEventsTable>(NAME, VERSION) }
        {
            // SAFETY: the provider receives the live world and slice only until this call returns.
            unsafe { (table.events)(world.raw(), events.as_ptr(), events.len()) };
        }
    }
    /// Forward a joint request after checking both portable ports' limits.
    pub fn settle_group(self, decision: settlement::group::Decision<'_>) {
        // SAFETY: require the entire suffix and forward the original requests synchronously.
        if let Ok(table) = unsafe { services::require::<GroupTable>(NAME, VERSION) } {
            unsafe { decision.forward(table.settle_group) };
        }
    }
    /// Forward a single-use settlement request after checking the port's own limits.
    pub fn settle(self, decision: settlement::Decision<'_>) {
        // SAFETY: require the entire suffix before borrowing the world and decision.
        if let Ok(table) = unsafe { services::require::<SettlementTable>(NAME, VERSION) } {
            unsafe { decision.forward(table.settle) };
        }
    }
    /// The live contraption, not the stationary dock, is the shared store.
    pub fn quote(self, world: World<'_>, pos: Pos, receive: bool) -> Option<StoreQuote> {
        let table = self.1?;
        let mut quote = StoreQuote::default();
        // SAFETY: the live world and output pointer are lent synchronously.
        (unsafe { (table.quote)(world.raw(), pos, receive, &raw mut quote) }
            && quote.available >= 0)
            .then_some(quote)
    }

    /// Forward the dispatcher-owned sink to the actual mounted owner.
    pub fn extract_to(self, world: World<'_>, pos: Pos, amount: i32, sink: Sink<'_>) -> i64 {
        let Some(table) = self.1 else {
            return 0;
        };
        if amount <= 0 {
            return 0;
        }
        let (callback, context) = sink.into_raw();
        // SAFETY: this consumes the single-use sink and lends it only for the synchronous call.
        services::stationary_energy::checked_amount(i64::from(amount), unsafe {
            (table.extract_to)(world.raw(), pos, amount, callback, context)
        })
    }
    /// Declare during registration. Create owns capture and restoration of
    /// complete groups, never a second independent copy of the energy.
    pub fn declare_storage(self, block: &str, spec: StorageSpec) -> bool {
        // SAFETY: the string is borrowed for this synchronous call.
        unsafe { (self.0.declare_storage)(abi::Str::from(block), spec) }
    }

    /// Declare a six-facing portable interface. Both ends must be the same block.
    pub fn declare_interface(self, block: &str) -> bool {
        unsafe { (self.0.declare_interface)(abi::Str::from(block)) }
    }

    /// Transfer from or into the live contraption at a connected stationary interface.
    pub fn transfer(
        self,
        world: World<'_>,
        pos: Pos,
        amount: i32,
        receive: bool,
        simulate: bool,
    ) -> i32 {
        let mut moved = 0;
        if amount > 0
            && unsafe {
                (self.0.transfer)(world.raw(), pos, amount, receive, simulate, &raw mut moved)
            }
        {
            moved
        } else {
            0
        }
    }
}
