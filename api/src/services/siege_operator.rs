//! Optional Siege Weapons service used by native recruit controllers.
use std::sync::OnceLock;

use crate::{
    RegistrationError, Registry, abi, content::World, entities::Entity, native_entity::PayloadEdit,
    services,
};

const NAME: &str = "siege-weapons:operator";
const SUPPLIES: &str = "siege-weapons:operator_supplies";
pub const REPAIR: &str = "minecraft:iron_nugget";
pub const CATAPULT: u8 = 1;
pub const BALLISTA: u8 = 2;
pub const DRAW: u8 = 0;
pub const READY_FOR_AMMO: u8 = 1;
pub const LOADED: u8 = 2;
pub const FIRING: u8 = 3;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Machine {
    pub owner: [u8; 16],
    pub yaw: f32,
    pub pitch: f32,
    pub range: f32,
    pub kind: u8,
    pub phase: u8,
}

#[repr(C)]
struct Table {
    size: usize,
    inspect: unsafe extern "C" fn(abi::EntityRef, *mut Machine) -> bool,
}

type Inspect = fn(Entity<'_>) -> Option<Machine>;
static INSPECT: OnceLock<Inspect> = OnceLock::new();
static TABLE: Table = Table {
    size: size_of::<Table>(),
    inspect,
};

pub fn publish(registry: &mut Registry<'_>, handler: Inspect) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    if !std::ptr::fn_addr_eq(*INSPECT.get_or_init(|| handler), handler) {
        return Err(RegistrationError::InvalidDefinition);
    }
    // SAFETY: TABLE is process-lifetime and implements this version's layout.
    unsafe { host.publish(registry, NAME, 1, (&raw const TABLE).cast()) }
}

pub fn machine(actor: Entity<'_>) -> Option<Machine> {
    // SAFETY: this module defines the table advertised by this named service.
    let table = unsafe { services::require::<Table>(NAME, 1) }.ok()?;
    let mut machine = Machine::default();
    // SAFETY: the actor and result are borrowed only during this call.
    unsafe { (table.inspect)(actor.raw(), &raw mut machine) }.then_some(machine)
}

type Supply = fn(World<'_>, Entity<'_>, Entity<'_>, [u8; 16], &str, PayloadEdit<'_>) -> bool;
static SUPPLY: OnceLock<Supply> = OnceLock::new();

#[repr(C)]
struct Supplies {
    size: usize,
    apply: unsafe extern "C" fn(
        abi::WorldRef,
        abi::EntityRef,
        abi::EntityRef,
        *const [u8; 16],
        abi::Str,
        abi::Str,
        abi::Str,
    ) -> bool,
}

static SUPPLY_TABLE: Supplies = Supplies {
    size: size_of::<Supplies>(),
    apply,
};

pub fn publish_supplies(
    registry: &mut Registry<'_>,
    handler: Supply,
) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    if !std::ptr::fn_addr_eq(*SUPPLY.get_or_init(|| handler), handler) {
        return Err(RegistrationError::InvalidDefinition);
    }
    // SAFETY: the complete v1 supplies table is process-lifetime.
    unsafe { host.publish(registry, SUPPLIES, 1, (&raw const SUPPLY_TABLE).cast()) }
}

/// Apply one ammo type, or a repair paid with a nugget and a plank.
/// The caller supplies the exact rider-state plan containing its inventory debit.
pub fn supply(
    world: World<'_>,
    actor: Entity<'_>,
    rider: Entity<'_>,
    owner: [u8; 16],
    material: &str,
    rider_data: PayloadEdit<'_>,
) -> bool {
    // SAFETY: this module defines the table advertised by this named service.
    let Ok(table) = (unsafe { services::require::<Supplies>(SUPPLIES, 1) }) else {
        return false;
    };
    // SAFETY: the handles, UUID and bytes are borrowed for this call.
    unsafe {
        (table.apply)(
            world.raw(),
            actor.raw(),
            rider.raw(),
            &raw const owner,
            crate::s(material),
            abi::Str::new(rider_data.expected),
            abi::Str::new(rider_data.replacement),
        )
    }
}

unsafe extern "C" fn apply(
    world: abi::WorldRef,
    actor: abi::EntityRef,
    rider: abi::EntityRef,
    owner: *const [u8; 16],
    material: abi::Str,
    expected: abi::Str,
    replacement: abi::Str,
) -> bool {
    crate::guard("settle siege weapon supply", false, || {
        let (Some(world), Some(actor), Some(rider), Some(handler)) = (
            World::borrowed(world),
            Entity::borrowed(actor),
            Entity::borrowed(rider),
            SUPPLY.get(),
        ) else {
            return false;
        };
        if owner.is_null()
            || material.len > 256
            || expected.len > abi::MAX_STACK_BYTES
            || replacement.len > abi::MAX_STACK_BYTES
        {
            return false;
        }
        // SAFETY: supplies callers borrow the descriptors and bytes for this dispatch.
        let (owner, material, expected, replacement) = unsafe {
            (
                *owner,
                material.str(),
                expected.bytes(),
                replacement.bytes(),
            )
        };
        handler(
            world,
            actor,
            rider,
            owner,
            material,
            PayloadEdit {
                expected,
                replacement,
            },
        )
    })
}

unsafe extern "C" fn inspect(actor: abi::EntityRef, out: *mut Machine) -> bool {
    crate::guard("inspect siege weapon", false, || {
        let Some(machine) = Entity::borrowed(actor).and_then(|actor| INSPECT.get()?(actor)) else {
            return false;
        };
        if out.is_null() {
            return false;
        }
        // SAFETY: the caller provides an output slot for this call.
        unsafe { out.write(machine) };
        true
    })
}
