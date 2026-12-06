//! Item, fluid and energy endpoints bound to an exact item in a live player slot.

use super::{fluid_handlers, require};
use crate::{InterfaceUnavailable, abi, content::World, entities::Entity};
use std::ffi::c_void;

pub const VERSION: u32 = 1;
pub const MAX_FLUID_COMPONENTS: usize = 4096;
pub type FluidVisit = unsafe extern "C" fn(*mut c_void, abi::Str, abi::Str, u32, u32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FluidResource {
    pub fluid: String,
    pub components: Vec<u8>,
    pub amount: u32,
    pub capacity: u32,
}

#[repr(C)]
pub struct Carrier {
    pub world: abi::WorldRef,
    pub player: abi::EntityRef,
    pub slot: u32,
    pub expected: abi::Str,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Energy {
    pub stored: u64,
    pub capacity: u64,
}

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub fluids:
        unsafe extern "C" fn(*const Carrier, *mut c_void, fluid_handlers::TankVisit) -> bool,
    pub transfer_fluid: unsafe extern "C" fn(*const Carrier, abi::Str, u32, bool, bool) -> u32,
    pub energy: unsafe extern "C" fn(*const Carrier, *mut Energy) -> bool,
    pub transfer_energy: unsafe extern "C" fn(*const Carrier, u32, bool, bool) -> u32,
    /// Visit visible item resources as saved stack NBT. The key is the slot.
    pub items: unsafe extern "C" fn(*const Carrier, abi::Sink) -> bool,
    pub transfer_items: unsafe extern "C" fn(*const Carrier, abi::Str, u32, bool, bool) -> u32,
    pub fluid_resources: unsafe extern "C" fn(*const Carrier, *mut c_void, FluidVisit) -> bool,
    pub transfer_fluid_resource:
        unsafe extern "C" fn(*const Carrier, abi::Str, abi::Str, u32, bool, bool) -> u32,
}

#[derive(Clone, Copy)]
pub struct CarriedStorage(&'static Table);

/// Resolve a provider by its published `<package>:carried_storage` service name.
pub fn for_provider(name: &'static str) -> Result<CarriedStorage, InterfaceUnavailable> {
    if !name.ends_with(":carried_storage") {
        return Err(InterfaceUnavailable {
            name,
            version: VERSION,
        });
    }
    // SAFETY: carried-storage providers use this exact public C table.
    unsafe { require(name, VERSION) }.map(CarriedStorage)
}

/// The exact saved stack must identify the carrier that the caller intends
/// to query or transfer through. Raw handles never outlive the borrowed call.
#[derive(Clone, Copy)]
pub struct Held<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub slot: u32,
    pub expected: &'a [u8],
}

impl Held<'_> {
    fn raw(self) -> Carrier {
        Carrier {
            world: self.world.raw(),
            player: self.player.raw(),
            slot: self.slot,
            expected: abi::Str::new(self.expected),
        }
    }
}

impl CarriedStorage {
    pub fn fluids(self, held: Held<'_>) -> Option<Vec<fluid_handlers::Tank>> {
        let mut tanks = Vec::new();
        let carrier = held.raw();
        // SAFETY: the carrier, visitor and its output remain live for the call.
        unsafe {
            (self.0.fluids)(
                &raw const carrier,
                (&raw mut tanks).cast(),
                fluid_handlers::collect,
            )
        }
        .then_some(tanks)
    }

    pub fn energy(self, held: Held<'_>) -> Option<Energy> {
        let mut energy = Energy::default();
        let carrier = held.raw();
        // SAFETY: the carrier and output remain live for the call.
        unsafe { (self.0.energy)(&raw const carrier, &raw mut energy) }
            .then_some(energy)
            .filter(|image| image.stored <= image.capacity)
    }

    /// True for insertion. Simulation returns the amount a single transfer
    /// would accept. An applied transfer settles only this provider's endpoint.
    pub fn transfer_fluid(
        self,
        held: Held<'_>,
        id: &str,
        amount: u32,
        insert: bool,
        simulate: bool,
    ) -> u32 {
        let carrier = held.raw();
        // SAFETY: the carrier and fluid identifier are borrowed for the call.
        let accepted = unsafe {
            (self.0.transfer_fluid)(
                &raw const carrier,
                abi::Str::from(id),
                amount,
                insert,
                simulate,
            )
        };
        if accepted <= amount { accepted } else { 0 }
    }

    pub fn transfer_energy(self, held: Held<'_>, amount: u32, insert: bool, simulate: bool) -> u32 {
        let carrier = held.raw();
        // SAFETY: the carrier is borrowed for the call.
        let accepted =
            unsafe { (self.0.transfer_energy)(&raw const carrier, amount, insert, simulate) };
        if accepted <= amount { accepted } else { 0 }
    }

    pub fn items(self, held: Held<'_>) -> Option<Vec<(u32, Vec<u8>)>> {
        let carrier = held.raw();
        let mut slots = Vec::<(u32, Vec<u8>)>::new();
        unsafe extern "C" fn collect(ctx: *mut c_void, slot: u64, stack: abi::Str) {
            if let Ok(slot) = u32::try_from(slot)
                && stack.len > 0
                && stack.len <= abi::MAX_STACK_BYTES
                && !stack.ptr.is_null()
            {
                // SAFETY: the caller owns the value and borrows stack bytes only for this visit.
                unsafe { &mut *ctx.cast::<Vec<(u32, Vec<u8>)>>() }
                    .push((slot, unsafe { stack.bytes() }.to_vec()));
            }
        }
        // SAFETY: the carrier and sink data are live for the call.
        unsafe {
            (self.0.items)(
                &raw const carrier,
                abi::Sink {
                    ctx: (&raw mut slots).cast(),
                    put: collect,
                },
            )
        }
        .then_some(slots)
    }

    /// Move up to amount items matching the exact resource in the stack.
    /// The stack count is ignored. The caller owns the other transfer endpoint.
    pub fn transfer_items(
        self,
        held: Held<'_>,
        stack: &[u8],
        amount: u32,
        insert: bool,
        simulate: bool,
    ) -> u32 {
        let carrier = held.raw();
        // SAFETY: the carrier and resource stack are borrowed for the call.
        let accepted = unsafe {
            (self.0.transfer_items)(
                &raw const carrier,
                abi::Str::new(stack),
                amount,
                insert,
                simulate,
            )
        };
        if accepted <= amount { accepted } else { 0 }
    }

    pub fn fluid_resources(self, held: Held<'_>) -> Option<Vec<FluidResource>> {
        let carrier = held.raw();
        let mut tanks = Vec::<FluidResource>::new();
        unsafe extern "C" fn collect(
            ctx: *mut c_void,
            id: abi::Str,
            components: abi::Str,
            amount: u32,
            capacity: u32,
        ) {
            if capacity == 0 || amount > capacity || components.len > MAX_FLUID_COMPONENTS {
                return;
            }
            // SAFETY: the provider borrows the vector and both byte fields synchronously.
            let (tanks, fluid, components) = unsafe {
                (
                    &mut *ctx.cast::<Vec<FluidResource>>(),
                    id.str(),
                    components.bytes(),
                )
            };
            if (amount == 0) == fluid.is_empty() && (amount != 0 || components.is_empty()) {
                tanks.push(FluidResource {
                    fluid: fluid.to_owned(),
                    components: components.to_vec(),
                    amount,
                    capacity,
                });
            }
        }
        // SAFETY: the carrier and visitor data remain alive for this call.
        unsafe { (self.0.fluid_resources)(&raw const carrier, (&raw mut tanks).cast(), collect) }
            .then_some(tanks)
    }

    /// Move a resource with the exact supplied component bytes.
    pub fn transfer_fluid_resource(
        self,
        held: Held<'_>,
        id: &str,
        components: &[u8],
        amount: u32,
        insert: bool,
        simulate: bool,
    ) -> u32 {
        if components.len() > MAX_FLUID_COMPONENTS {
            return 0;
        }
        let carrier = held.raw();
        // SAFETY: the carrier, id and component bytes are borrowed for the call.
        let accepted = unsafe {
            (self.0.transfer_fluid_resource)(
                &raw const carrier,
                abi::Str::from(id),
                abi::Str::new(components),
                amount,
                insert,
                simulate,
            )
        };
        if accepted <= amount { accepted } else { 0 }
    }
}
