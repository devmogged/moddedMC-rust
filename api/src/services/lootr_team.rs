//! Native Lootr team ownership extension. Providers declare a dependency on
//! Lootr and register their resolver before any player can access a claim.
use std::sync::OnceLock;

use crate::{abi, entities::Entity, services};

pub const NAME: &str = "lootr:team_resolvers";
pub const VERSION: u32 = 1;

pub type ResolvePlayer = fn(Entity<'_>) -> Option<[u8; 16]>;
pub type RawResolver = unsafe extern "C" fn(abi::EntityRef, *mut [u8; 16]) -> bool;

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct Resolver(RawResolver);

impl Resolver {
    /// # Safety
    /// The callback must remain callable for the entire server process. It
    /// borrows the entity for this call and writes a UUID on success only.
    pub const unsafe fn from_raw(callback: RawResolver) -> Self {
        Self(callback)
    }

    pub fn resolve(self, player: Entity<'_>) -> Option<[u8; 16]> {
        let mut owner = [0; 16];
        // SAFETY: registration guarantees the callback's lifetime and contract.
        unsafe { (self.0)(player.raw(), &raw mut owner) }.then_some(owner)
    }
}

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub register: unsafe extern "C" fn(abi::Str, i32, Resolver) -> bool,
}

/// Register one typed resolver from a native provider's registration callback.
/// A declined resolution closes access; it never switches ownership silently.
pub fn register(id: &str, priority: i32, handler: ResolvePlayer) -> bool {
    static HANDLER: OnceLock<ResolvePlayer> = OnceLock::new();
    unsafe extern "C" fn invoke(raw: abi::EntityRef, out: *mut [u8; 16]) -> bool {
        crate::guard("Lootr team resolver", false, || {
            let (Some(player), Some(handler)) = (Entity::borrowed(raw), HANDLER.get()) else {
                return false;
            };
            let Some(uuid) = handler(player) else {
                return false;
            };
            if out.is_null() {
                return false;
            }
            // SAFETY: the consumer provides a writable UUID slot.
            unsafe { out.write(uuid) };
            true
        })
    }
    // Each native library has its own SDK table cache. Initialize it before
    // borrowing the consumer's entity inside this library's callback.
    if crate::entities::require().is_err() {
        return false;
    }
    if !std::ptr::fn_addr_eq(*HANDLER.get_or_init(|| handler), handler) {
        return false;
    }
    // SAFETY: the published name and version identify Table. The trampoline is static.
    let Ok(table) = (unsafe { services::require::<Table>(NAME, VERSION) }) else {
        return false;
    };
    // SAFETY: the table was resolved for this version, id is borrowed for the call,
    // and invoke remains callable for the process lifetime with the registered handler.
    unsafe { (table.register)(abi::Str::from(id), priority, Resolver::from_raw(invoke)) }
}
