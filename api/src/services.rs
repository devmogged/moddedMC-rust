//! Typed access to immutable, versioned cross-mod C tables.

use std::ffi::c_void;

use crate::{
    InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi, require_interface,
};

pub mod carried_energy;
pub mod carried_storage;
pub mod corpse;
pub mod create_arm;
pub mod create_arm_io;
pub mod create_assembly;
pub mod create_bearings;
pub mod create_burner_hats;
pub mod create_contraption;
pub mod create_crusher_kills;
pub mod create_display_sources;
pub mod create_doors;
pub mod create_fan;
pub mod create_fluid_pumps;
pub mod create_fluid_tanks;
pub mod create_flywheels;
pub mod create_heat;
pub mod create_kinetics;
pub mod create_ladders;
pub mod create_mounted_energy;
pub mod create_mounted_fluid_actors;
pub mod create_open_pipe_effects;
pub mod create_package_unpack;
pub mod create_polishing;
pub mod create_potato_cannon;
pub mod create_recipe_conversion;
pub mod create_schedule_conditions;
pub mod create_signal_displays;
pub mod create_switch_views;
pub mod create_threshold_observables;
pub mod create_tracks;
pub mod create_transport;
pub mod create_value_settings;
pub mod create_wireless_inputs;
pub mod create_wrench;
pub mod curios;
pub mod energy_world;
pub mod farmersdelight_board;
pub mod farmersdelight_cookware;
pub mod farmersdelight_heat;
pub mod farmersdelight_pot_unpack;
pub mod fluid_handlers;
pub mod item_energy;
pub mod item_fluid;
pub mod lootr_team;
pub mod ship_operator;
pub mod siege_operator;
pub mod small_ships_factory;
pub mod stationary_energy;

fn item_provider_name(id: &str, service: &str) -> Option<String> {
    let (owner, path) = id.split_once(':')?;
    if owner.is_empty()
        || path.is_empty()
        || owner == "minecraft"
        || !owner.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.')
        })
        || !path.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.' | b'/')
        })
    {
        return None;
    }
    Some(format!("{owner}:{service}"))
}

/// Reborrow a host world passed across a synchronous cross-mod service.
///
/// # Safety
/// The caller must pass a live host world from the current callback. The
/// world may only be used during this call, and the host must allow the
/// operations performed by the closure.
pub unsafe fn with_borrowed_world<R>(
    raw: abi::WorldRef,
    call: impl for<'a> FnOnce(crate::content::World<'a>) -> R,
) -> Option<R> {
    if raw.is_null() {
        return None;
    }
    crate::content::World::borrowed(raw).map(call)
}

/// Reborrow the entity associated with a synchronous service call.
///
/// # Safety
/// The handle must be a live entity borrowed by the host for this call.
pub unsafe fn with_borrowed_entity<R>(
    raw: abi::EntityRef,
    call: impl for<'a> FnOnce(crate::entities::Entity<'a>) -> R,
) -> Option<R> {
    crate::entities::Entity::borrowed(raw).map(call)
}

/// Reborrow a registrar passed across a synchronous cross-mod service.
///
/// # Safety
/// The handle must be live and exclusively borrowed for this call.
pub unsafe fn with_borrowed_registry<R>(
    reg: abi::Reg,
    call: impl for<'a> FnOnce(&mut Registry<'a>) -> R,
) -> R {
    call(&mut Registry {
        reg,
        _call: std::marker::PhantomData,
    })
}

#[derive(Clone, Copy)]
pub struct Services(&'static abi::ServicesV1);

/// Require the host's registry to publish services from this module.
pub fn require_host() -> Result<Services, InterfaceUnavailable> {
    // SAFETY: moddedmc:services v1 has a stable repr(C) layout and a byte-size header.
    unsafe { require_interface(abi::SERVICES, 1) }.map(Services)
}

impl Services {
    /// Publish a pointer to a permanently allocated, immutable repr(C) C interface.
    /// # Safety
    /// The table must have a leading usize size field, match its published ABI,
    /// and remain readable and valid until this process exits.
    pub unsafe fn publish(
        self,
        registration: &mut Registry<'_>,
        name: &str,
        version: u32,
        table: *const c_void,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the caller guarantees the pointer is valid for the process lifetime.
        let result =
            unsafe { (self.0.publish)(registration.reg, abi::Str::from(name), version, table) };
        RegistrationError::from_code(result)
    }
}

/// Require an independently published service during Mod::start.
/// # Safety
/// T must be the exact repr(C) table type for the name/version, beginning
/// with a usize size. It must remain a process-lifetime table.
pub unsafe fn require<T>(
    name: &'static str,
    version: u32,
) -> Result<&'static T, InterfaceUnavailable> {
    // SAFETY: the caller identifies the published table and requires all fields.
    unsafe { require_interface(name, version) }
}

/// Require only the published prefix, returning its raw pointer and advertised byte size.
/// Check each field's complete extent before reading it using a raw field pointer.
/// # Safety
/// T must be the exact repr(C) type for the named service, beginning with a usize size.
/// Do not create a reference to T unless the returned size covers all of T.
pub unsafe fn require_prefix<T>(
    name: &'static str,
    version: u32,
    min_size: usize,
) -> Result<(*const T, usize), InterfaceUnavailable> {
    // SAFETY: the caller promises T matches the published service ABI.
    let table = unsafe { InterfacePrefix::<T>::require(name, version, min_size)? };
    Ok((table.ptr, table.size))
}
