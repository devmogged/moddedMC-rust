//! Declarative single-tank endpoints in Create's fluid pipe network.
pub mod hatch;
pub use hatch::Hatch;

use crate::{
    InterfacePrefix, InterfaceUnavailable, abi,
    content::{ContentEvent, World},
    interaction::{BlockUseResult, UseBlock},
};

pub const NAME: &str = "create:fluid_tanks";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare_state: unsafe extern "C" fn(abi::Str, u32, u8, abi::Str) -> bool,
    pub declare_multiblock: unsafe extern "C" fn(abi::Str, FluidFilter) -> bool,
    pub declare_portable: unsafe extern "C" fn(abi::Str, abi::Str) -> bool,
    pub use_multiblock: abi::UseBlockFn,
    pub replaced_multiblock: abi::ContentReplaced,
    pub multiblock_events: abi::ContentTick,
    pub use_hatch: abi::UseBlockFn,
    pub replaced_hatch: abi::ContentReplaced,
}

/// Tests whether a fluid ID may enter the tank. The ID is borrowed for the call.
pub type FluidFilter = unsafe extern "C" fn(abi::Str) -> bool;
const MULTIBLOCK: usize = std::mem::offset_of!(Table, declare_multiblock);

#[derive(Clone, Copy)]
pub struct Tanks(InterfacePrefix<Table>);

pub fn require() -> Result<Tanks, InterfaceUnavailable> {
    // SAFETY: the name/version identify this process-lifetime C table.
    unsafe { InterfacePrefix::require(NAME, VERSION, MULTIBLOCK) }.map(Tanks)
}

impl Tanks {
    /// Declare a family with Create's tank state schema and dimensions.
    ///
    /// # Safety
    /// The callback must accept a borrowed UTF-8 fluid ID and remain callable
    /// for the life of the mod. It may inspect data and must never mutate the tank.
    pub unsafe fn declare_multiblock(self, id: &str, accepts: FluidFilter) -> bool {
        let Some(table) = self.0.upto(MULTIBLOCK) else {
            return false;
        };
        // SAFETY: the appended field is present and the caller owns the callback.
        unsafe { ((&raw const (*table).declare_multiblock).read())(id.into(), accepts) }
    }

    /// Declare a portable fluid interface which connects only to the given
    /// mounted multiblock tank family.
    pub fn declare_portable(self, id: &str, tank: &str) -> bool {
        let Some(table) = self.0.upto(std::mem::offset_of!(Table, declare_portable)) else {
            return false;
        };
        // SAFETY: the checked field exists and both strings are borrowed synchronously.
        unsafe { ((&raw const (*table).declare_portable).read())(id.into(), tank.into()) }
    }

    pub fn require_multiblock_callbacks(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(Table, multiblock_events))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:fluid_tanks.multiblock_events",
                version: VERSION,
            })
    }

    fn forward(context: &mut UseBlock<'_>, callback: abi::UseBlockFn) -> BlockUseResult {
        // SAFETY: forwarding the original block-use handles preserves their lifetime.
        match unsafe { context.forward(callback) } {
            abi::USE_SUCCESS => BlockUseResult::Success,
            abi::USE_FAIL => BlockUseResult::Fail,
            abi::USE_CONSUME => BlockUseResult::Consume,
            abi::USE_TRY_EMPTY_HAND => BlockUseResult::TryEmptyHand,
            _ => BlockUseResult::Pass,
        }
    }

    /// Forward a registered tank family's normal block use.
    pub fn use_multiblock(self, context: &mut UseBlock<'_>) -> BlockUseResult {
        let Some(table) = self.0.upto(std::mem::offset_of!(Table, use_multiblock)) else {
            return BlockUseResult::Pass;
        };
        // SAFETY: the checked provider field is present.
        Self::forward(context, unsafe {
            (&raw const (*table).use_multiblock).read()
        })
    }

    pub fn require_hatch_callbacks(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(Table, replaced_hatch))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:fluid_tanks.replaced_hatch",
                version: VERSION,
            })
    }

    /// Forward a fluid hatch click to Create's container and recipe handlers.
    pub fn use_hatch(self, context: &mut UseBlock<'_>) -> BlockUseResult {
        let Some(table) = self.0.upto(std::mem::offset_of!(Table, use_hatch)) else {
            return BlockUseResult::Pass;
        };
        // SAFETY: the checked provider field is present.
        Self::forward(context, unsafe { (&raw const (*table).use_hatch).read() })
    }

    /// Release the installed filter before removing a fluid hatch.
    pub fn replaced_hatch(self, world: World<'_>, event: &ContentEvent) {
        if let Some(table) = self.0.upto(std::mem::offset_of!(Table, replaced_hatch)) {
            // SAFETY: the checked provider borrows both handles for this call.
            unsafe { ((&raw const (*table).replaced_hatch).read())(world.raw(), &raw const *event) }
        }
    }

    /// Forward the pre-removal notification before the engine clears the old block entity.
    pub fn replaced_multiblock(self, world: World<'_>, event: &ContentEvent) {
        if let Some(table) = self
            .0
            .upto(std::mem::offset_of!(Table, replaced_multiblock))
        {
            // SAFETY: the event and world are borrowed synchronously.
            unsafe {
                ((&raw const (*table).replaced_multiblock).read())(world.raw(), &raw const *event)
            }
        }
    }

    /// Forward the owning add-on's content tick events for tanks and portable interfaces.
    pub fn events(self, world: World<'_>, tick: u64, events: &[ContentEvent]) {
        if let Some(table) = self.0.upto(std::mem::offset_of!(Table, multiblock_events)) {
            // SAFETY: the checked provider borrows the world and events synchronously.
            unsafe {
                world.forward_events(tick, events, (&raw const (*table).multiblock_events).read())
            }
        }
    }

    /// Declare an exact state during registration. `field` is an NBT path
    /// to the Create tank-content compound, using dot-separated compound keys
    /// and optional list indexes (for example, `Tanks[0].TankContent` for
    /// `SmartFluidTankBehaviour.single`). The target compound stores
    /// `{Fluid:{id:string,amount:int,components:compound?}}`; a missing path
    /// or empty compound represents an empty tank. The provider changes only
    /// its `Fluid` member, preserving sibling data such as the lerped `Level`
    /// field, and commits through a guarded entity transaction. Capacity is
    /// in mB; face bits are down/up/north/south/west/east. All declared faces
    /// allow both insertion and extraction.
    pub fn declare_state(self, selector: &str, capacity: u32, faces: u8, field: &str) -> bool {
        // SAFETY: the strings are borrowed for this synchronous call.
        unsafe {
            ((&raw const (*self.0.ptr).declare_state).read())(
                abi::Str::from(selector),
                capacity,
                faces,
                abi::Str::from(field),
            )
        }
    }
}
