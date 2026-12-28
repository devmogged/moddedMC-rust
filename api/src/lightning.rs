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

/// Observe one explicitly named vanilla species per mod; modded mobs with the same carrier are excluded.
#[derive(Clone, Copy)]
pub struct VanillaVictims(&'static abi::VanillaLightningVictimV1);
pub type VanillaVictim =
    fn(World<'_>, crate::entities::Entity<'_>, crate::entities::Entity<'_>) -> bool;
static VICTIM: OnceLock<VanillaVictim> = OnceLock::new();

pub fn require_vanilla_victims() -> Result<VanillaVictims, InterfaceUnavailable> {
    // The callback borrows both a World and two Entities from this module’s SDK tables.
    content::require()?;
    crate::entities::require()?;
    // SAFETY: the stable name and version identify this separate size-checked table.
    unsafe { require_interface(abi::VANILLA_LIGHTNING_VICTIM, 1) }.map(VanillaVictims)
}

impl VanillaVictims {
    /// An ordinary native victim is passed after radius/deduplication and before its hit.
    /// Return true only after completing the replacement. False preserves the native response
    /// while the same victim remains present in this world.
    pub fn on_hit(
        self,
        registry: &mut Registry<'_>,
        kind: &str,
        callback: VanillaVictim,
    ) -> Result<(), RegistrationError> {
        VICTIM
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: identifier and registry are borrowed only for registration.
        RegistrationError::from_code(unsafe {
            (self.0.register)(registry.reg, abi::Str::new(kind.as_bytes()), before_victim)
        })
    }
}

unsafe extern "C" fn before_victim(
    w: abi::WorldRef,
    victim: abi::EntityRef,
    bolt: abi::EntityRef,
) -> bool {
    guard("vanilla lightning victim", false, || {
        let (Some(w), Some(victim), Some(bolt), Some(callback)) = (
            World::borrowed(w),
            crate::entities::Entity::borrowed(victim),
            crate::entities::Entity::borrowed(bolt),
            VICTIM.get(),
        ) else {
            return false;
        };
        callback(w, victim, bolt)
    })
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
