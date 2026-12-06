//! Optional Small Ships helm service.
use std::sync::OnceLock;

use crate::native_entity::PayloadEdit;
use crate::{RegistrationError, Registry, abi, content::World, entities::Entity, services};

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
    unsafe { host.publish(registry, PACKAGE_NAME, 1, (&raw const TABLE).cast()) }
}

pub fn vessel(ship: Entity<'_>) -> Option<Vessel> {
    // SAFETY: this module defines the published version and its table layout.
    let table = unsafe {
        services::require::<Table>(PACKAGE_NAME, 1).or_else(|_| services::require::<Table>(NAME, 1))
    }
    .ok()?;
    let mut vessel = Vessel::default();
    // SAFETY: the entity and output remain borrowed through the call.
    unsafe { (table.inspect)(ship.raw(), &raw mut vessel) }.then_some(vessel)
}

/// Request a sail setting from the current helm. Steering uses native actor controls.
pub fn set_sail(ship: Entity<'_>, rider: Entity<'_>, setting: u8) -> bool {
    // SAFETY: this module defines the published version and its table layout.
    let Ok(table) = (unsafe {
        services::require::<Table>(PACKAGE_NAME, 1).or_else(|_| services::require::<Table>(NAME, 1))
    }) else {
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

const BROADSIDE: &str = "smallships:broadside";
type Fire = fn(World<'_>, Entity<'_>, Entity<'_>, f32, f32) -> bool;
static FIRE: OnceLock<Fire> = OnceLock::new();

#[repr(C)]
struct Broadside {
    size: usize,
    fire: unsafe extern "C" fn(abi::WorldRef, abi::EntityRef, abi::EntityRef, f32, f32) -> bool,
}

static BROADSIDE_TABLE: Broadside = Broadside {
    size: size_of::<Broadside>(),
    fire: fire_broadside,
};

pub fn publish_broadside(registry: &mut Registry<'_>, fire: Fire) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    if !std::ptr::fn_addr_eq(*FIRE.get_or_init(|| fire), fire) {
        return Err(RegistrationError::InvalidDefinition);
    }
    // SAFETY: the immutable table remains available for the life of the mod.
    unsafe { host.publish(registry, BROADSIDE, 1, (&raw const BROADSIDE_TABLE).cast()) }
}

/// Ignite one available broadside from the current NPC helm, using ship cargo.
/// Invoke outside entity ticks so the provider can journal the hull and cargo.
pub fn fire(world: World<'_>, ship: Entity<'_>, rider: Entity<'_>, yaw: f32, pitch: f32) -> bool {
    // SAFETY: this module defines the complete table for smallships:broadside v1.
    let Ok(table) = (unsafe { services::require::<Broadside>(BROADSIDE, 1) }) else {
        return false;
    };
    // SAFETY: world and both entities are live for the synchronous service call.
    unsafe { (table.fire)(world.raw(), ship.raw(), rider.raw(), yaw, pitch) }
}

unsafe extern "C" fn fire_broadside(
    world: abi::WorldRef,
    raw_ship: abi::EntityRef,
    raw_rider: abi::EntityRef,
    yaw: f32,
    pitch: f32,
) -> bool {
    crate::guard("ignite ship broadside", false, || {
        let (Some(ship), Some(rider), Some(fire)) = (
            Entity::borrowed(raw_ship),
            Entity::borrowed(raw_rider),
            FIRE.get(),
        ) else {
            return false;
        };
        if !yaw.is_finite() || !pitch.is_finite() {
            return false;
        }
        // SAFETY: the service caller gives us its live world for this call only.
        unsafe {
            services::with_borrowed_world(world, |world| fire(world, ship, rider, yaw, pitch))
        }
        .unwrap_or(false)
    })
}

const SUPPLY: &str = "smallships:supply";

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SupplyStatus {
    pub hull_damage: f32,
    pub speed: f64,
    pub cannon_balls: u32,
    pub has_cannons: bool,
    pub cargo_space: bool,
}

type SupplyStatusFn = fn(Entity<'_>) -> Option<SupplyStatus>;
type SupplyFn = fn(World<'_>, Entity<'_>, Entity<'_>, Option<&[u8]>, PayloadEdit<'_>) -> bool;
static SUPPLIES: OnceLock<(SupplyStatusFn, SupplyFn)> = OnceLock::new();

#[repr(C)]
struct SupplyTable {
    size: usize,
    status: unsafe extern "C" fn(abi::EntityRef, *mut SupplyStatus) -> bool,
    supply: unsafe extern "C" fn(
        abi::WorldRef,
        abi::EntityRef,
        abi::EntityRef,
        abi::Str,
        abi::ActorPayloadEdit,
    ) -> bool,
}

static SUPPLY_TABLE: SupplyTable = SupplyTable {
    size: size_of::<SupplyTable>(),
    status: supply_status_callback,
    supply: supply_callback,
};

pub fn publish_supply(
    registry: &mut Registry<'_>,
    status: SupplyStatusFn,
    supply: SupplyFn,
) -> Result<(), RegistrationError> {
    let current = SUPPLIES.get_or_init(|| (status, supply));
    if !std::ptr::fn_addr_eq(current.0, status) || !std::ptr::fn_addr_eq(current.1, supply) {
        return Err(RegistrationError::InvalidDefinition);
    }
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the complete immutable table lives for the lifetime of the mod.
    unsafe { host.publish(registry, SUPPLY, 1, (&raw const SUPPLY_TABLE).cast()) }
}

pub fn supply_status(ship: Entity<'_>) -> Option<SupplyStatus> {
    // SAFETY: this module defines the complete named v1 table.
    let table = unsafe { services::require::<SupplyTable>(SUPPLY, 1) }.ok()?;
    let mut status = SupplyStatus::default();
    // SAFETY: the ship and output are borrowed for the call.
    unsafe { (table.status)(ship.raw(), &raw mut status) }.then_some(status)
}

pub fn supports_supply() -> bool {
    // SAFETY: this module defines the complete named v1 table.
    unsafe { services::require::<SupplyTable>(SUPPLY, 1) }.is_ok()
}

/// Repair the hull or put one exact cannonball stack in an empty hold slot.
/// The provider commits the edit and the recruit debit together outside entity ticks.
pub fn supply(
    world: World<'_>,
    ship: Entity<'_>,
    rider: Entity<'_>,
    cargo: Option<&[u8]>,
    debit: PayloadEdit<'_>,
) -> bool {
    // SAFETY: this module defines the complete named v1 table.
    let Ok(table) = (unsafe { services::require::<SupplyTable>(SUPPLY, 1) }) else {
        return false;
    };
    let debit = abi::ActorPayloadEdit {
        expected: abi::Str::new(debit.expected),
        replacement: abi::Str::new(debit.replacement),
    };
    // SAFETY: every world, entity and byte slice remains borrowed through the call.
    unsafe {
        (table.supply)(
            world.raw(),
            ship.raw(),
            rider.raw(),
            cargo.map_or(abi::Str::EMPTY, abi::Str::new),
            debit,
        )
    }
}

unsafe extern "C" fn supply_status_callback(ship: abi::EntityRef, out: *mut SupplyStatus) -> bool {
    crate::guard("inspect ship supply", false, || {
        let Some(status) = Entity::borrowed(ship).and_then(|ship| SUPPLIES.get()?.0(ship)) else {
            return false;
        };
        if out.is_null() {
            return false;
        }
        // SAFETY: the caller provided a writable status output.
        unsafe { out.write(status) };
        true
    })
}

unsafe extern "C" fn supply_callback(
    world: abi::WorldRef,
    ship: abi::EntityRef,
    rider: abi::EntityRef,
    cargo: abi::Str,
    debit: abi::ActorPayloadEdit,
) -> bool {
    crate::guard("commit ship supply", false, || {
        let (Some(ship), Some(rider), Some((_, apply))) = (
            Entity::borrowed(ship),
            Entity::borrowed(rider),
            SUPPLIES.get(),
        ) else {
            return false;
        };
        // SAFETY: these slices and the world remain borrowed for the synchronous call.
        unsafe {
            services::with_borrowed_world(world, |world| {
                apply(
                    world,
                    ship,
                    rider,
                    (cargo.len != 0).then(|| cargo.bytes()),
                    PayloadEdit {
                        expected: debit.expected.bytes(),
                        replacement: debit.replacement.bytes(),
                    },
                )
            })
        }
        .unwrap_or(false)
    })
}
