//! Optional Small Ships helm service.
use std::sync::OnceLock;

use crate::{RegistrationError, Registry, abi, entities::Entity, services};

const NAME: &str = "smallships:operator";

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Vessel {
    pub yaw: f32,
    pub sail: u8,
    pub hull: u8,
}

impl Vessel {
    pub fn mount_id(self) -> Option<&'static str> {
        [
            "smallships:cog",
            "smallships:brigg",
            "smallships:galley",
            "smallships:dhow",
            "smallships:drakkar",
            "smallships:caravel",
            "smallships:galleon",
        ]
        .get(usize::from(self.hull))
        .copied()
    }
}

type Inspect = fn(Entity<'_>) -> Option<Vessel>;
type Sail = fn(Entity<'_>, Entity<'_>, u8) -> bool;
static CALLBACKS: OnceLock<(Inspect, Sail)> = OnceLock::new();

#[repr(C)]
struct Table {
    size: usize,
    inspect: unsafe extern "C" fn(abi::EntityRef, *mut Vessel) -> bool,
    sail: unsafe extern "C" fn(abi::EntityRef, abi::EntityRef, u8) -> bool,
}

static TABLE: Table = Table {
    size: size_of::<Table>(),
    inspect,
    sail,
};

pub fn publish(
    registry: &mut Registry<'_>,
    inspect: Inspect,
    sail: Sail,
) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    let (previous_inspect, previous_sail) = *CALLBACKS.get_or_init(|| (inspect, sail));
    if !std::ptr::fn_addr_eq(previous_inspect, inspect)
        || !std::ptr::fn_addr_eq(previous_sail, sail)
    {
        return Err(RegistrationError::InvalidDefinition);
    }
    // SAFETY: this is the process-lifetime table for the named version.
    unsafe { host.publish(registry, NAME, 1, (&raw const TABLE).cast()) }
}

pub fn vessel(ship: Entity<'_>) -> Option<Vessel> {
    // SAFETY: this module defines the published version and its table layout.
    let table = unsafe { services::require::<Table>(NAME, 1) }.ok()?;
    let mut vessel = Vessel::default();
    // SAFETY: the entity and output remain borrowed through the call.
    unsafe { (table.inspect)(ship.raw(), &raw mut vessel) }.then_some(vessel)
}

/// Request a sail setting from the current helm. Steering uses native actor controls.
pub fn set_sail(ship: Entity<'_>, rider: Entity<'_>, setting: u8) -> bool {
    // SAFETY: this module defines the published version and its table layout.
    let Ok(table) = (unsafe { services::require::<Table>(NAME, 1) }) else {
        return false;
    };
    // SAFETY: both entity handles remain borrowed through the synchronous call.
    unsafe { (table.sail)(ship.raw(), rider.raw(), setting) }
}

unsafe extern "C" fn inspect(raw: abi::EntityRef, out: *mut Vessel) -> bool {
    crate::guard("inspect ship helm", false, || {
        let Some(ship) = Entity::borrowed(raw).and_then(|ship| CALLBACKS.get()?.0(ship)) else {
            return false;
        };
        if out.is_null() {
            return false;
        }
        // SAFETY: the caller supplies a valid output slot.
        unsafe { out.write(ship) };
        true
    })
}

unsafe extern "C" fn sail(ship: abi::EntityRef, rider: abi::EntityRef, setting: u8) -> bool {
    crate::guard("set helm sails", false, || {
        let (Some(ship), Some(rider), Some((_, set))) = (
            Entity::borrowed(ship),
            Entity::borrowed(rider),
            CALLBACKS.get(),
        ) else {
            return false;
        };
        setting <= 4 && set(ship, rider, setting)
    })
}
