//! Shared stationary energy endpoints. Create routes to the owning DLL; it
//! neither owns foreign storage nor holds the registry lock during callbacks.
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::{UNLOADED_STATE, World},
    services::{self, stationary_energy::*},
};
use std::{
    cell::Cell,
    collections::{HashMap, hash_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{LazyLock, Mutex, PoisonError},
};

#[derive(Clone, Copy)]
struct Endpoint {
    access: AccessCallback,
    transfer: TransferCallback,
}
impl Endpoint {
    fn same(self, other: Self) -> bool {
        std::ptr::fn_addr_eq(self.access, other.access)
            && std::ptr::fn_addr_eq(self.transfer, other.transfer)
    }
}
#[derive(Default)]
struct Endpoints {
    declared: HashMap<String, Endpoint>,
    states: HashMap<u32, Option<Endpoint>>,
}
impl Endpoints {
    fn declare(&mut self, block: &str, endpoint: Endpoint) -> bool {
        let Some((ns, path)) = block.split_once(':') else {
            return false;
        };
        if ns.is_empty()
            || path.is_empty()
            || !ns
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c))
            || !path
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_./-".contains(&c))
        {
            return false;
        }
        match self.declared.entry(block.into()) {
            Entry::Vacant(entry) => {
                entry.insert(endpoint);
                self.states.clear();
                true
            }
            Entry::Occupied(entry) => entry.get().same(endpoint),
        }
    }
    fn resolve(
        &mut self,
        state: u32,
        describe: impl FnOnce() -> Option<String>,
    ) -> Option<Endpoint> {
        if state == UNLOADED_STATE {
            return None;
        }
        *self.states.entry(state).or_insert_with(|| {
            let description = describe()?;
            let block = description.split('[').next()?;
            self.declared.get(block).copied()
        })
    }
}
static ENDPOINTS: LazyLock<Mutex<Endpoints>> = LazyLock::new(Mutex::default);
thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
}
struct Guard;
impl Guard {
    fn enter() -> Option<Self> {
        if ACTIVE.with(|active| active.replace(true)) {
            None
        } else {
            Some(Self)
        }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        ACTIVE.with(|active| active.set(false));
    }
}
static TABLE: Table = Table {
    size: size_of::<Table>(),
    declare,
    access,
    transfer,
};

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime table.
    unsafe { services.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn declare(
    block: abi::Str,
    access: AccessCallback,
    transfer: TransferCallback,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if block.len > 256 {
            return false;
        }
        let block = unsafe { block.str() };
        ENDPOINTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .declare(block, Endpoint { access, transfer })
    }))
    .unwrap_or(false)
}

fn endpoint(world: World<'_>, pos: Pos) -> Option<Endpoint> {
    let mut state = [UNLOADED_STATE];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    let content = crate::CONTENT.get()?;
    ENDPOINTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .resolve(state[0], || content.describe_state(state[0]))
}

unsafe extern "C" fn access(raw: abi::WorldRef, pos: Pos, face: u8) -> u8 {
    catch_unwind(AssertUnwindSafe(|| {
        if face >= 6 {
            return 0;
        }
        let Some(_guard) = Guard::enter() else {
            return 0;
        };
        unsafe {
            services::with_borrowed_world(raw, |world| {
                endpoint(world, pos).map_or(0, |e| invoke_access(e.access, world, pos, face))
            })
        }
        .unwrap_or(0)
    }))
    .unwrap_or(0)
}

unsafe extern "C" fn transfer(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    amount: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        if face >= 6 || amount <= 0 {
            return 0;
        }
        let Some(_guard) = Guard::enter() else {
            return 0;
        };
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let Some(e) = endpoint(world, pos) else {
                    return 0;
                };
                let required = if receive { RECEIVE } else { EXTRACT };
                if invoke_access(e.access, world, pos, face) & required == 0 {
                    return 0;
                }
                invoke_transfer(e.transfer, world, pos, face, amount, receive, simulate)
            })
        }
        .unwrap_or(0)
    }))
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    unsafe extern "C" fn query(_: abi::WorldRef, _: Pos, _: u8) -> u8 {
        RECEIVE
    }
    unsafe extern "C" fn send(_: abi::WorldRef, _: Pos, _: u8, n: i64, _: bool, _: bool) -> i64 {
        n
    }
    unsafe extern "C" fn other(_: abi::WorldRef, _: Pos, _: u8, _: i64, _: bool, _: bool) -> i64 {
        0
    }
    #[test]
    fn exact_block_dispatch_and_conflicts() {
        let mut r = Endpoints::default();
        let a = Endpoint {
            access: query,
            transfer: send,
        };
        assert!(!r.declare("plain", a));
        assert!(!r.declare("test:machine[face=east]", a));
        assert!(r.declare("test:machine", a));
        assert!(r.declare("test:machine", a));
        assert!(!r.declare(
            "test:machine",
            Endpoint {
                access: query,
                transfer: other
            }
        ));
        assert!(
            r.resolve(1, || Some("test:machine[facing=west]".into()))
                .unwrap()
                .same(a)
        );
        assert!(r.resolve(1, || panic!("cached state")).unwrap().same(a));
        assert!(r.resolve(2, || Some("test:machine_part".into())).is_none());
        assert!(
            r.resolve(UNLOADED_STATE, || panic!("unloaded state"))
                .is_none()
        );
        assert!(r.declare("test:machine_part", a));
        assert!(r.resolve(2, || Some("test:machine_part".into())).is_some());
    }
    #[test]
    fn recursive_provider_calls_fail_closed() {
        let guard = Guard::enter().unwrap();
        assert!(Guard::enter().is_none());
        assert!(Guard::enter().is_none());
        drop(guard);
        assert!(Guard::enter().is_some());
    }
}
