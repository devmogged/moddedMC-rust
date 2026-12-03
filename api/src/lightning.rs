//! Native lightning and loaded rod POIs.

use std::{ffi::c_void, sync::OnceLock};

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    guard, require_interface,
};

#[derive(Clone, Copy)]
pub struct Lightning(&'static abi::LightningV1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DimensionFlags {
    pub skylight: bool,
    pub ceiling: bool,
}

pub type FirstStrike = fn(World<'_>, [f64; 3], Option<u64>);
static FIRST_STRIKE: OnceLock<FirstStrike> = OnceLock::new();

pub fn require() -> Result<Lightning, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the published table for moddedmc:lightning v1.
    unsafe { require_interface(abi::LIGHTNING, 1) }.map(Lightning)
}

unsafe extern "C" fn collect_rod(ctx: *mut c_void, pos: Pos) {
    // SAFETY: rods() lends a live Vec for the synchronous visitor.
    unsafe { &mut *ctx.cast::<Vec<Pos>>() }.push(pos);
}

unsafe extern "C" fn first_strike(raw: abi::WorldRef, pos: abi::Vec3, marked: bool, marker: u64) {
    guard("first lightning strike", (), || {
        if let (Some(world), Some(callback)) = (World::borrowed(raw), FIRST_STRIKE.get()) {
            callback(world, pos.0, marked.then_some(marker));
        }
    });
}

impl Lightning {
    /// Effective dimension lighting and ceiling settings.
    pub fn dimension_flags(self, world: World<'_>) -> DimensionFlags {
        // SAFETY: the world is borrowed for this call.
        let flags = unsafe { (self.0.dimension_flags)(world.raw()) };
        DimensionFlags {
            skylight: flags & 1 != 0,
            ceiling: flags & 2 != 0,
        }
    }

    /// Loaded rod POIs in a spherical radius, in unspecified order. Does not load chunks.
    /// None means the query was invalid; an empty vector means no indexed rods were found.
    pub fn rods(self, world: World<'_>, center: Pos, radius: u32) -> Option<Vec<Pos>> {
        let mut rods = Vec::new();
        // SAFETY: the world and visitor context live through the synchronous query.
        let ok = unsafe {
            (self.0.rods)(
                world.raw(),
                center,
                radius,
                (&raw mut rods).cast(),
                collect_rod,
            )
        };
        ok.then_some(rods)
    }

    /// Spawn a real lightning bolt at exact world coordinates in a loaded chunk.
    pub fn spawn(self, world: World<'_>, position: [f64; 3], marker: u64) -> bool {
        // SAFETY: the world is borrowed for this call.
        unsafe { (self.0.spawn)(world.raw(), abi::Vec3(position), marker) }
    }

    /// Observe each non-cosmetic bolt's first strike, including unmarked vanilla bolts.
    pub fn on_first_strike(
        self,
        registry: &mut Registry<'_>,
        callback: FirstStrike,
    ) -> Result<(), RegistrationError> {
        FIRST_STRIKE
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: live registration and a process-lifetime callback.
        RegistrationError::from_code(unsafe {
            (self.0.on_first_strike)(registry.reg, first_strike)
        })
    }
}
