//! Generic stationary block FE capability. Registration is by block identity;
//! each owner implements its own sided storage, configuration and guarded
//! writes. All calls use the live synchronous world callback.
use crate::{InterfaceUnavailable, Pos, abi, content::World, services};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

pub const NAME: &str = "create:stationary_energy";
pub const VERSION: u32 = 1;
pub const RECEIVE: u8 = 1;
pub const EXTRACT: u8 = 2;
pub const BOTH: u8 = RECEIVE | EXTRACT;

// Direction is the queried endpoint's face (0 down, 1 up, 2 north,
// 3 south, 4 west, 5 east). No unsided sentinel is supported.
pub type AccessCallback = unsafe extern "C" fn(abi::WorldRef, Pos, u8) -> u8;
pub type TransferCallback = unsafe extern "C" fn(abi::WorldRef, Pos, u8, i64, bool, bool) -> i64;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, AccessCallback, TransferCallback) -> bool,
    pub access: AccessCallback,
    pub transfer: TransferCallback,
}

/// Additive suffix to the original v1 table. Old providers and consumers
/// retain the leaf-only contract; composite providers explicitly opt in.
#[repr(C)]
pub struct RoutingTable {
    pub base: Table,
    pub declare_composite: unsafe extern "C" fn(abi::Str, AccessCallback, TransferCallback) -> bool,
}

pub type Access = fn(World<'_>, Pos, u8) -> u8;
pub type Transfer = fn(World<'_>, Pos, u8, i64, bool, bool) -> i64;
static PROVIDER: OnceLock<(Access, Transfer)> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct StationaryEnergy(&'static Table);

pub fn require() -> Result<StationaryEnergy, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify this immutable C table.
    unsafe { services::require(NAME, VERSION) }.map(StationaryEnergy)
}

impl StationaryEnergy {
    /// Declare the block's provider during registration. Access reports
    /// capabilities even if the store is currently full or empty; simulation
    /// returns the amount available now without changing anything. The real
    /// callback must return only FE actually committed to/removed from its
    /// owner. It must not recurse into this service or call another endpoint.
    /// Each DLL supplies one pair of dispatch functions for its block ids.
    pub fn declare(self, block: &str, access: Access, transfer: Transfer) -> bool {
        let prior = PROVIDER.get_or_init(|| (access, transfer));
        if !std::ptr::fn_addr_eq(prior.0, access) || !std::ptr::fn_addr_eq(prior.1, transfer) {
            return false;
        }
        // SAFETY: the name is borrowed synchronously and both callbacks static.
        unsafe { (self.0.declare)(abi::Str::from(block), access_callback, transfer_callback) }
    }

    /// Opt in to bounded nested endpoint calls during transfer. Access must
    /// remain a leaf query. Simulated transfers may only simulate nested
    /// transfers. Release all owner locks before entering another endpoint.
    /// The caller owns any path-budget reservation and simulation accounting.
    pub fn declare_composite(self, block: &str, access: Access, transfer: Transfer) -> bool {
        // SAFETY: the named service's additive suffix is checked for size.
        let Ok(table) = (unsafe { services::require::<RoutingTable>(NAME, VERSION) }) else {
            return false;
        };
        let prior = PROVIDER.get_or_init(|| (access, transfer));
        if !std::ptr::fn_addr_eq(prior.0, access) || !std::ptr::fn_addr_eq(prior.1, transfer) {
            return false;
        }
        // SAFETY: the name is borrowed synchronously and both callbacks static.
        unsafe {
            (table.declare_composite)(abi::Str::from(block), access_callback, transfer_callback)
        }
    }
    pub fn access(self, world: World<'_>, pos: Pos, face: u8) -> u8 {
        if face >= 6 {
            return 0;
        }
        // SAFETY: world is borrowed for this synchronous query.
        unsafe { (self.0.access)(world.raw(), pos, face) & BOTH }
    }
    /// Returns actual accepted FE. This is a one-owner operation, not an
    /// atomic two-block transfer; callers own source debit and rollback.
    pub fn transfer(
        self,
        world: World<'_>,
        pos: Pos,
        face: u8,
        amount: i64,
        receive: bool,
        simulate: bool,
    ) -> i64 {
        if amount <= 0 || face >= 6 {
            return 0;
        }
        // SAFETY: world is borrowed for this synchronous call.
        let accepted =
            unsafe { (self.0.transfer)(world.raw(), pos, face, amount, receive, simulate) };
        checked_amount(amount, accepted)
    }
}

pub fn checked_amount(requested: i64, accepted: i64) -> i64 {
    if requested > 0 && (0..=requested).contains(&accepted) {
        accepted
    } else {
        0
    }
}

/// # Safety
/// The registered callback must implement the documented ABI and accept
/// the live borrowed world. The provider must not retain the handle.
pub unsafe fn invoke_access(callback: AccessCallback, world: World<'_>, pos: Pos, face: u8) -> u8 {
    if face >= 6 {
        return 0;
    }
    unsafe { callback(world.raw(), pos, face) & BOTH }
}

/// # Safety
/// The callback must implement the documented ABI, respect simulation and
/// return only the amount committed by its owner.
pub unsafe fn invoke_transfer(
    callback: TransferCallback,
    world: World<'_>,
    pos: Pos,
    face: u8,
    amount: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    if amount <= 0 || face >= 6 {
        return 0;
    }
    checked_amount(amount, unsafe {
        callback(world.raw(), pos, face, amount, receive, simulate)
    })
}

unsafe extern "C" fn access_callback(raw: abi::WorldRef, pos: Pos, face: u8) -> u8 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some((access, _)) = PROVIDER.get() else {
            return 0;
        };
        if face >= 6 {
            return 0;
        }
        unsafe { services::with_borrowed_world(raw, |world| access(world, pos, face) & BOTH) }
            .unwrap_or(0)
    }))
    .unwrap_or(0)
}

unsafe extern "C" fn transfer_callback(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    amount: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some((access, transfer)) = PROVIDER.get() else {
            return 0;
        };
        if amount <= 0 || face >= 6 {
            return 0;
        }
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let needed = if receive { RECEIVE } else { EXTRACT };
                if access(world, pos, face) & needed == 0 {
                    return 0;
                }
                checked_amount(
                    amount,
                    transfer(world, pos, face, amount, receive, simulate),
                )
            })
        }
        .unwrap_or(0)
    }))
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_results_fail_closed() {
        assert_eq!(checked_amount(100, 50), 50);
        assert_eq!(checked_amount(100, 0), 0);
        assert_eq!(checked_amount(100, -1), 0);
        assert_eq!(checked_amount(100, 101), 0);
        assert_eq!(checked_amount(-1, 0), 0);
        assert_eq!(checked_amount(i64::MAX, i64::MAX), i64::MAX);
    }
}
