//! Optional Siege Weapons service used by native recruit controllers.
use std::sync::OnceLock;

use crate::{RegistrationError, Registry, abi, entities::Entity, services};

const NAME: &str = "siege-weapons:operator";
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
