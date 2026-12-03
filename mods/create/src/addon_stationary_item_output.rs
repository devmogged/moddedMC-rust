//! Stationary direct output, using guarded one-item proposals and Create's
//! existing transport routes. A pulling funnel above has absolute priority.
use std::{
    collections::{HashMap, hash_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::{EntitySnapshot, World},
    services::{self, create_arm_io::ExtractCallback},
};

use crate::{
    addon_arm_io::Proposal,
    belt_inventory::TransportedItemStack,
    kinetics::{FACES, Kinetics, offset},
};

#[repr(C)]
struct Table {
    size: usize,
    declare: unsafe extern "C" fn(abi::Str, ExtractCallback) -> bool,
    track: unsafe extern "C" fn(abi::WorldRef, Pos, u64, bool) -> bool,
}
static TABLE: Table = Table {
    size: size_of::<Table>(),
    declare,
    track,
};
static DECLARED: Mutex<Option<HashMap<String, ExtractCallback>>> = Mutex::new(None);
static STATES: OnceLock<HashMap<u32, Option<ExtractCallback>>> = OnceLock::new();
static LOADED: LazyLock<Mutex<HashMap<usize, HashMap<Pos, u64>>>> = LazyLock::new(Mutex::default);

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime table.
    unsafe {
        host.publish(
            reg,
            "create:stationary_item_output",
            1,
            (&raw const TABLE).cast(),
        )
    }
}

unsafe extern "C" fn declare(selector: abi::Str, extract: ExtractCallback) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if selector.len > 1024 {
            return false;
        }
        // SAFETY: borrowed selector for the synchronous call.
        let selector = unsafe { selector.str() };
        if crate::addon_arm::block_name(selector).is_none() {
            return false;
        }
        let mut declarations = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        if STATES.get().is_some() {
            return false;
        }
        match declarations
            .get_or_insert_with(HashMap::new)
            .entry(selector.into())
        {
            Entry::Vacant(entry) => {
                entry.insert(extract);
                true
            }
            Entry::Occupied(entry) => std::ptr::fn_addr_eq(*entry.get(), extract),
        }
    }))
    .unwrap_or(false)
}

fn handlers() -> Option<&'static HashMap<u32, Option<ExtractCallback>>> {
    let content = crate::CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        let declarations = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        let mut resolved = HashMap::new();
        if let Some(declarations) = declarations.as_ref() {
            for (selector, &callback) in declarations {
                if let Some(state) = content.state(selector) {
                    resolved
                        .entry(state)
                        .and_modify(|old: &mut Option<ExtractCallback>| {
                            if !old.is_some_and(|prior| std::ptr::fn_addr_eq(prior, callback)) {
                                *old = None;
                            }
                        })
                        .or_insert(Some(callback));
                }
            }
        }
        resolved
    }))
}

pub(crate) fn supports_funnel(state: u32) -> bool {
    handlers().is_some_and(|handlers| handlers.get(&state).is_some_and(Option::is_some))
}

// The owner refreshes the live snapshot identity with its own tick.
// Create independently validates the state and incarnation before transfer.
unsafe extern "C" fn track(raw: abi::WorldRef, pos: Pos, incarnation: u64, active: bool) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller supplies its live tick world for this call.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
                if !active {
                    if let Some(positions) = loaded.get_mut(&world.id()) {
                        positions.remove(&pos);
                    }
                    return true;
                }
                loaded
                    .entry(world.id())
                    .or_default()
                    .insert(pos, incarnation);
                true
            })
        }
        .unwrap_or(false)
    }))
    .unwrap_or(false)
}

// Direction.Plane.HORIZONTAL order: north, east, south, west.
const HORIZONTAL: [u8; 4] = [2, 5, 3, 4];

#[derive(Clone, Copy)]
enum Route {
    Funnel(u8),
    Adjacent(u8),
}

fn choose(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    item: &TransportedItemStack,
) -> Option<Route> {
    let above = offset(pos, FACES[1]);
    for facing in HORIZONTAL {
        if let Some(accepted) =
            crate::funnel::addon_output(world, kinetics, above, facing, item, true)
        {
            // A blocked pulling funnel still prevents all adjacent routes.
            return (accepted == 1).then_some(Route::Funnel(facing));
        }
    }
    HORIZONTAL
        .into_iter()
        .find(|&side| {
            crate::addon_item_output::route_adjacent(world, kinetics, pos, side, item, true, false)
        })
        .map(Route::Adjacent)
}

fn transfer(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    old: EntitySnapshot,
    callback: ExtractCallback,
) {
    let mut proposal = Proposal::default();
    // SAFETY: borrowed entity and sink remain live for synchronous callback.
    if !unsafe { callback(old.state, abi::Str::new(&old.nbt), proposal.sink()) } {
        return;
    }
    let Some((replacement, Some(stack))) = proposal.validate(&old.nbt, false) else {
        return;
    };
    let item = TransportedItemStack::new(stack);
    let Some(route) = choose(world, kinetics, pos, &item) else {
        return;
    };
    if !world.compare_entity(pos, &old, &replacement) {
        return;
    }
    let accepted = match route {
        Route::Funnel(facing) => {
            crate::funnel::addon_output(
                world,
                kinetics,
                offset(pos, FACES[1]),
                facing,
                &item,
                false,
            ) == Some(1)
        }
        Route::Adjacent(side) => crate::addon_item_output::route_adjacent(
            world, kinetics, pos, side, &item, false, false,
        ),
    };
    if !accepted {
        let reserved = EntitySnapshot {
            nbt: replacement,
            ..old.clone()
        };
        world.compare_entity(pos, &reserved, &old.nbt);
    }
}

pub(crate) fn tick(world: World<'_>, kinetics: &mut Kinetics) {
    let Some(handlers) = handlers().filter(|h| !h.is_empty()) else {
        return;
    };
    let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(positions) = loaded.get_mut(&world.id()) else {
        return;
    };
    positions.retain(|&pos, &mut incarnation| {
        let Some(old) = world.entity_snapshot(pos) else {
            return false;
        };
        if old.incarnation != incarnation {
            return false;
        }
        let Some(Some(callback)) = handlers.get(&old.state) else {
            return false;
        };
        transfer(world, kinetics, pos, old, *callback);
        true
    });
}
