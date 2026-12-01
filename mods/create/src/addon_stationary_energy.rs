//! Shared stationary energy endpoints. Create routes to the owning DLL; it
//! neither owns foreign storage nor holds the registry lock during callbacks.
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::{UNLOADED_STATE, World},
    services::{self, stationary_energy::*},
};
use std::{
    cell::RefCell,
    collections::{HashMap, hash_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{LazyLock, Mutex, PoisonError},
};

#[derive(Clone, Copy)]
struct Endpoint {
    access: AccessCallback,
    transfer: TransferCallback,
    composite: bool,
}
impl Endpoint {
    fn same(self, other: Self) -> bool {
        std::ptr::fn_addr_eq(self.access, other.access)
            && std::ptr::fn_addr_eq(self.transfer, other.transfer)
            && self.composite == other.composite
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
    static ACTIVE: RefCell<Vec<Frame>> = const { RefCell::new(Vec::new()) };
}
const MAX_ROUTE_DEPTH: usize = 32;
struct Frame {
    world: usize,
    pos: Pos,
    // None means this callback cannot enter another endpoint. Some(true)
    // allows only simulation; Some(false) also permits real transfers.
    nested: Option<bool>,
}
struct Guard;
impl Guard {
    fn enter(world: usize, pos: Pos, simulate: bool) -> Option<Self> {
        ACTIVE.with(|active| {
            let mut stack = active.borrow_mut();
            if stack.len() >= MAX_ROUTE_DEPTH
                || stack
                    .iter()
                    .any(|frame| frame.world == world && frame.pos == pos)
                || stack.last().is_some_and(|parent| {
                    parent.world != world
                        || match parent.nested {
                            None => true,
                            Some(true) => !simulate,
                            Some(false) => false,
                        }
                })
            {
                return None;
            }
            stack.push(Frame {
                world,
                pos,
                nested: None,
            });
            Some(Self)
        })
    }

    fn allow_nested(&self, simulate: bool) {
        ACTIVE.with(|active| {
            if let Some(frame) = active.borrow_mut().last_mut() {
                frame.nested = Some(simulate);
            }
        });
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        ACTIVE.with(|active| {
            active.borrow_mut().pop();
        });
    }
}
static TABLE: RoutingTable = RoutingTable {
    base: Table {
        size: size_of::<RoutingTable>(),
        declare,
        access,
        transfer,
    },
    declare_composite,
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
    register(block, access, transfer, false)
}

unsafe extern "C" fn declare_composite(
    block: abi::Str,
    access: AccessCallback,
    transfer: TransferCallback,
) -> bool {
    register(block, access, transfer, true)
}

fn register(
    block: abi::Str,
    access: AccessCallback,
    transfer: TransferCallback,
    composite: bool,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if block.len > 256 {
            return false;
        }
        let block = unsafe { block.str() };
        ENDPOINTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .declare(
                block,
                Endpoint {
                    access,
                    transfer,
                    composite,
                },
            )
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
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let Some(_guard) = Guard::enter(world.id(), pos, true) else {
                    return 0;
                };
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
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let Some(guard) = Guard::enter(world.id(), pos, simulate) else {
                    return 0;
                };
                let Some(e) = endpoint(world, pos) else {
                    return 0;
                };
                let required = if receive { RECEIVE } else { EXTRACT };
                if invoke_access(e.access, world, pos, face) & required == 0 {
                    return 0;
                }
                if e.composite {
                    guard.allow_nested(simulate);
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
            composite: false,
        };
        assert!(!r.declare("plain", a));
        assert!(!r.declare("test:machine[face=east]", a));
        assert!(r.declare("test:machine", a));
        assert!(r.declare("test:machine", a));
        assert!(!r.declare(
            "test:machine",
            Endpoint {
                access: query,
                transfer: other,
                composite: false,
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
        let p = Pos::default();
        let q = Pos { x: 1, ..p };
        let guard = Guard::enter(1, p, false).unwrap();
        assert!(Guard::enter(1, p, false).is_none());
        assert!(Guard::enter(1, q, true).is_none());
        drop(guard);
        assert!(Guard::enter(1, p, false).is_some());
    }

    #[test]
    fn composite_routes_are_scoped_and_simulation_cannot_commit() {
        let p = Pos::default();
        let q = Pos { x: 1, ..p };
        let root = Guard::enter(1, p, true).unwrap();
        root.allow_nested(true);
        assert!(Guard::enter(1, p, true).is_none());
        assert!(Guard::enter(2, q, true).is_none());
        assert!(Guard::enter(1, q, false).is_none());
        let child = Guard::enter(1, q, true).unwrap();
        child.allow_nested(true);
        assert!(Guard::enter(1, p, true).is_none());
        drop(child);
        assert!(Guard::enter(1, q, true).is_some());
        drop(root);
        let root = Guard::enter(1, p, false).unwrap();
        root.allow_nested(false);
        assert!(Guard::enter(1, q, false).is_some());
    }

    #[test]
    fn route_depth_is_bounded() {
        fn descend(depth: usize) {
            let guard = Guard::enter(
                1,
                Pos {
                    x: depth as i32,
                    y: 0,
                    z: 0,
                },
                true,
            );
            if depth == MAX_ROUTE_DEPTH {
                assert!(guard.is_none());
                return;
            }
            let guard = guard.unwrap();
            guard.allow_nested(true);
            descend(depth + 1);
        }
        descend(0);
        assert!(Guard::enter(1, Pos::default(), false).is_some());
    }
}
