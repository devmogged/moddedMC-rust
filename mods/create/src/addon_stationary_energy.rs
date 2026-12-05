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
    quote: Option<QuoteCallback>,
    extractor: Option<ExtractCallback>,
}
impl Endpoint {
    fn same(self, other: Self) -> bool {
        std::ptr::fn_addr_eq(self.access, other.access)
            && std::ptr::fn_addr_eq(self.transfer, other.transfer)
            && self.composite == other.composite
            && match (self.quote, other.quote) {
                (Some(a), Some(b)) => std::ptr::fn_addr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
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
    static SIMULATED: RefCell<SimulationLedger> = RefCell::new(SimulationLedger::default());
    static BUDGETS: RefCell<HashMap<(usize, u64), i64>> = RefCell::new(HashMap::new());
}
type StoreKey = (usize, Pos, u32, bool);
type PhysicalKey = (usize, Pos, u32);

#[derive(Default)]
struct SimulationLedger(HashMap<StoreKey, i64>);

impl SimulationLedger {
    fn offer(&self, key: StoreKey, available: i64, requested: i64) -> i64 {
        requested.min(
            available
                .saturating_sub(self.0.get(&key).copied().unwrap_or(0))
                .max(0),
        )
    }

    fn accept(&mut self, key: StoreKey, accepted: i64) {
        if accepted > 0 {
            let used = self.0.entry(key).or_default();
            *used = used.saturating_add(accepted);
        }
    }
}
const MAX_ROUTE_DEPTH: usize = 32;
struct Frame {
    world: usize,
    pos: Pos,
    simulate: bool,
    owner: usize,
    excluded: Option<PhysicalKey>,
    // None means this callback cannot enter another endpoint. Some(true)
    // allows only simulation; Some(false) also permits real transfers.
    nested: Option<bool>,
}
struct Guard;
impl Guard {
    fn is_nested(&self) -> bool {
        ACTIVE.with(|active| active.borrow().len() > 1)
    }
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
                simulate,
                owner: 0,
                excluded: None,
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

    fn set_owner(&self, owner: usize) {
        ACTIVE.with(|active| {
            if let Some(frame) = active.borrow_mut().last_mut() {
                frame.owner = owner;
            }
        });
    }

    fn exclude(&self, key: PhysicalKey) {
        ACTIVE.with(|active| active.borrow_mut().last_mut().unwrap().excluded = Some(key));
    }

    fn is_excluded(key: PhysicalKey) -> bool {
        ACTIVE.with(|active| {
            active
                .borrow()
                .iter()
                .any(|frame| frame.excluded == Some(key))
        })
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        ACTIVE.with(|active| {
            let mut stack = active.borrow_mut();
            stack.pop();
            if !stack.iter().any(|frame| frame.simulate) {
                SIMULATED.with(|s| s.borrow_mut().0.clear());
                BUDGETS.with(|s| s.borrow_mut().clear());
            }
        });
    }
}
static TABLE: ExtractionTable = ExtractionTable {
    base: IdentifiedTable {
        base: RoutingTable {
            base: Table {
                size: size_of::<ExtractionTable>(),
                declare,
                access,
                transfer,
            },
            declare_composite,
        },
        declare_identified,
        reserve_simulated,
        refund_simulated,
    },
    declare_extractor,
    move_to,
};

fn simulated_owner() -> Option<usize> {
    ACTIVE.with(|active| {
        active.borrow().last().and_then(|frame| {
            (frame.simulate && frame.nested == Some(true) && frame.owner != 0)
                .then_some(frame.owner)
        })
    })
}

fn valid_path(path: &[BudgetEntry]) -> bool {
    !path.is_empty()
        && path.iter().enumerate().all(|(index, edge)| {
            edge.id != 0
                && edge.available >= 0
                && !path[..index].iter().any(|prior| prior.id == edge.id)
        })
}

unsafe extern "C" fn reserve_simulated(raw: *const BudgetEntry, len: usize, requested: i64) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(owner) = simulated_owner() else {
            return 0;
        };
        if raw.is_null() || len == 0 || len > 4096 || requested <= 0 {
            return 0;
        }
        // SAFETY: the composite provider lends a valid slice synchronously.
        let path = unsafe { std::slice::from_raw_parts(raw, len) };
        if !valid_path(path) {
            return 0;
        }
        BUDGETS.with(|budgets| {
            let mut budgets = budgets.borrow_mut();
            let offered = path.iter().fold(requested, |n, edge| {
                n.min(
                    edge.available
                        .saturating_sub(budgets.get(&(owner, edge.id)).copied().unwrap_or(0))
                        .max(0),
                )
            });
            if offered > 0 {
                for edge in path {
                    *budgets.entry((owner, edge.id)).or_default() += offered;
                }
            }
            offered
        })
    }))
    .unwrap_or(0)
}

unsafe extern "C" fn refund_simulated(raw: *const BudgetEntry, len: usize, refund: i64) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(owner) = simulated_owner() else {
            return;
        };
        if raw.is_null() || len == 0 || len > 4096 || refund <= 0 {
            return;
        }
        // SAFETY: the composite provider lends a valid slice synchronously.
        let path = unsafe { std::slice::from_raw_parts(raw, len) };
        if !valid_path(path) {
            return;
        }
        BUDGETS.with(|budgets| {
            let mut budgets = budgets.borrow_mut();
            if path
                .iter()
                .any(|edge| budgets.get(&(owner, edge.id)).copied().unwrap_or(0) < refund)
            {
                return;
            }
            for edge in path {
                *budgets.get_mut(&(owner, edge.id)).expect("reserved edge") -= refund;
            }
        });
    }));
}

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
    register(block, access, transfer, false, None)
}

unsafe extern "C" fn declare_composite(
    block: abi::Str,
    access: AccessCallback,
    transfer: TransferCallback,
) -> bool {
    register(block, access, transfer, true, None)
}

unsafe extern "C" fn declare_identified(
    block: abi::Str,
    access: AccessCallback,
    transfer: TransferCallback,
    quote: QuoteCallback,
) -> bool {
    register(block, access, transfer, false, Some(quote))
}

fn register(
    block: abi::Str,
    access: AccessCallback,
    transfer: TransferCallback,
    composite: bool,
    quote: Option<QuoteCallback>,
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
                    quote,
                    extractor: None,
                },
            )
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn declare_extractor(block: abi::Str, callback: ExtractCallback) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if block.len > 256 {
            return false;
        }
        // SAFETY: registration lends the block identifier synchronously.
        let block = unsafe { block.str() };
        let mut registry = ENDPOINTS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(endpoint) = registry.declared.get_mut(block) else {
            return false;
        };
        if endpoint.composite || endpoint.quote.is_none() {
            return false;
        }
        if let Some(existing) = endpoint.extractor {
            return std::ptr::fn_addr_eq(existing, callback);
        }
        endpoint.extractor = Some(callback);
        registry.states.clear();
        true
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn move_to(
    raw: abi::WorldRef,
    source: Pos,
    source_face: u8,
    target: Pos,
    target_face: u8,
    amount: i64,
) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        if source_face >= 6 || target_face >= 6 || amount <= 0 {
            return 0;
        }
        // SAFETY: the caller lends the world for this entire synchronous route.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let Some(guard) = Guard::enter(world.id(), source, false) else {
                    return 0;
                };
                if guard.is_nested() {
                    return 0;
                }
                let Some(e) = endpoint(world, source) else {
                    return 0;
                };
                let (Some(quote_callback), Some(extractor)) = (e.quote, e.extractor) else {
                    return 0;
                };
                if invoke_access(e.access, world, source, source_face) & EXTRACT == 0 {
                    return 0;
                }
                let Some(quote) = invoke_quote(quote_callback, world, source, source_face, false)
                else {
                    return 0;
                };
                let available = invoke_transfer(
                    e.transfer,
                    world,
                    source,
                    source_face,
                    amount.min(quote.available),
                    false,
                    true,
                );
                if available <= 0 {
                    return 0;
                }
                guard.exclude((quote_callback as usize, quote.pos, quote.slot));
                guard.allow_nested(false);
                let demand = transfer(raw, target, target_face, available, true, true);
                if demand <= 0 {
                    return 0;
                }
                let mut delivered = 0;
                let settled =
                    invoke_extractor(extractor, world, source, source_face, demand, |reserved| {
                        delivered =
                            transfer(raw, target, target_face, reserved.min(demand), true, false);
                        delivered
                    });
                if settled != delivered {
                    moddedmc_api::error("stationary energy extraction settlement mismatch");
                }
                delivered
            })
        }
        .unwrap_or(0)
    }))
    .unwrap_or(0)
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
                    guard.set_owner(e.transfer as usize);
                }
                if !guard.is_nested() || e.composite {
                    return invoke_transfer(
                        e.transfer, world, pos, face, amount, receive, simulate,
                    );
                }
                let Some(callback) = e.quote else {
                    return 0;
                };
                let Some(quote) = invoke_quote(callback, world, pos, face, receive) else {
                    return 0;
                };
                if Guard::is_excluded((callback as usize, quote.pos, quote.slot)) {
                    return 0;
                }
                // A composite simulation shares remaining physical capacity
                // across sibling routes and aliases, without changing storage.
                let key = (callback as usize, quote.pos, quote.slot, receive);
                let offered = if simulate {
                    SIMULATED.with(|s| s.borrow().offer(key, quote.available, amount))
                } else {
                    amount.min(quote.available)
                };
                let accepted =
                    invoke_transfer(e.transfer, world, pos, face, offered, receive, simulate);
                if simulate && accepted > 0 {
                    SIMULATED.with(|s| s.borrow_mut().accept(key, accepted));
                }
                accepted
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
            quote: None,
            extractor: None,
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
                quote: None,
                extractor: None,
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
    fn extraction_excludes_physical_aliases_until_route_returns() {
        let p = Pos::default();
        let key = (1, p, 0);
        let root = Guard::enter(1, p, false).unwrap();
        root.exclude(key);
        root.allow_nested(false);
        let child = Guard::enter(1, Pos { x: 2, ..p }, true).unwrap();
        assert!(Guard::is_excluded(key));
        assert!(!Guard::is_excluded((1, p, 1)));
        assert!(!Guard::is_excluded((2, p, 0)));
        drop(child);
        drop(root);
        assert!(!Guard::is_excluded(key));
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

    #[test]
    fn aliases_share_total_capacity_and_independent_simulations_reset() {
        let p = Pos::default();
        let q = Pos { x: 1, ..p };
        let key = (1, q, 0, true);
        let other = (1, q, 1, true);
        let root = Guard::enter(1, p, true).unwrap();
        root.allow_nested(true);
        let child = Guard::enter(1, q, true).unwrap();
        SIMULATED.with(|s| {
            assert_eq!(s.borrow().offer(key, 100, 70), 70);
            s.borrow_mut().accept(key, 40);
        });
        drop(child);
        let alias = Guard::enter(1, Pos { x: 2, ..q }, true).unwrap();
        SIMULATED.with(|s| {
            assert_eq!(s.borrow().offer(key, 100, 80), 60);
            assert_eq!(s.borrow().offer(other, 100, 80), 80);
            s.borrow_mut().accept(key, 60);
            assert_eq!(s.borrow().offer(key, 100, 80), 0);
        });
        drop(alias);
        drop(root);
        SIMULATED.with(|s| assert_eq!(s.borrow().offer(key, 100, 80), 80));
        let real = Guard::enter(1, p, false).unwrap();
        real.allow_nested(false);
        let probe = Guard::enter(1, q, true).unwrap();
        SIMULATED.with(|s| s.borrow_mut().accept(key, 100));
        drop(probe);
        SIMULATED.with(|s| assert_eq!(s.borrow().offer(key, 100, 80), 80));
    }

    #[test]
    fn simulated_paths_share_bandwidth_across_sibling_calls() {
        let root = Guard::enter(1, Pos::default(), true).unwrap();
        root.allow_nested(true);
        root.set_owner(1);
        let a = [
            BudgetEntry {
                id: 1,
                available: 10,
            },
            BudgetEntry {
                id: 2,
                available: 6,
            },
        ];
        let b = [
            BudgetEntry {
                id: 1,
                available: 10,
            },
            BudgetEntry {
                id: 3,
                available: 9,
            },
        ];
        unsafe {
            assert_eq!(reserve_simulated(a.as_ptr(), a.len(), 10), 6);
            let child = Guard::enter(1, Pos { x: 1, y: 0, z: 0 }, true).unwrap();
            child.allow_nested(true);
            child.set_owner(1);
            assert_eq!(reserve_simulated(b.as_ptr(), b.len(), 10), 4);
            drop(child);
            refund_simulated(a.as_ptr(), a.len(), 2);
            assert_eq!(reserve_simulated(b.as_ptr(), b.len(), 10), 2);
            assert_eq!(reserve_simulated(b.as_ptr(), b.len(), 10), 0);
        }
        drop(root);
        let root = Guard::enter(1, Pos::default(), true).unwrap();
        root.allow_nested(true);
        root.set_owner(1);
        assert_eq!(unsafe { reserve_simulated(b.as_ptr(), b.len(), 10) }, 9);
    }
}
