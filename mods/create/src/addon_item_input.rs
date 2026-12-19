//! Direct insertion into add-on machines. The add-on proposes a new saved
//! block entity and Create commits it against the exact snapshot before
//! removing the accepted items from its transport.
use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::{EntitySnapshot, World},
    services,
};

type Offer = unsafe extern "C" fn(abi::Str, abi::Str, u8, abi::Sink) -> u32;

#[repr(C)]
struct Table {
    size: usize,
    declare: unsafe extern "C" fn(abi::Str, Offer) -> bool,
}

static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    declare,
};
static DECLARED: Mutex<Option<HashMap<String, Offer>>> = Mutex::new(None);
static STATES: OnceLock<HashMap<u32, Option<Offer>>> = OnceLock::new();

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime service table.
    unsafe {
        host.publish(
            reg,
            "create:direct_item_input",
            1,
            (&raw const TABLE).cast(),
        )
    }
}

unsafe extern "C" fn declare(selector: abi::Str, offer: Offer) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if selector.len > 1024 {
            return false;
        }
        // SAFETY: synchronous borrowed selector.
        let selector = unsafe { selector.str() };
        if !selector.contains(':') || !selector.contains('[') || !selector.ends_with(']') {
            return false;
        }
        let mut declarations = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        if STATES.get().is_some() {
            return false;
        }
        match declarations
            .get_or_insert_with(HashMap::new)
            .entry(selector.to_owned())
        {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(offer);
                true
            }
            std::collections::hash_map::Entry::Occupied(entry) => {
                std::ptr::fn_addr_eq(*entry.get(), offer)
            }
        }
    }))
    .unwrap_or(false)
}

fn handler(state: u32) -> Option<Offer> {
    let content = crate::CONTENT.get()?;
    STATES
        .get_or_init(|| {
            let declarations = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
            let mut resolved = HashMap::new();
            if let Some(declarations) = declarations.as_ref() {
                for (selector, &offer) in declarations {
                    if let Some(state) = content.state(selector) {
                        resolved
                            .entry(state)
                            .and_modify(|old: &mut Option<Offer>| {
                                if !old.is_some_and(|prior| std::ptr::fn_addr_eq(prior, offer)) {
                                    *old = None;
                                }
                            })
                            .or_insert(Some(offer));
                    }
                }
            }
            resolved
        })
        .get(&state)
        .copied()
        .flatten()
}

fn at(world: World<'_>, pos: Pos) -> Option<Offer> {
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    handler(state[0])
}

pub(crate) fn present(world: World<'_>, pos: Pos) -> bool {
    at(world, pos).is_some()
}

pub(crate) fn accepts_state(state: u32) -> bool {
    handler(state).is_some()
}

unsafe extern "C" fn receive(ctx: *mut std::ffi::c_void, _: u64, bytes: abi::Str) {
    // SAFETY: ctx and bytes are live for this synchronous callback.
    unsafe { (*ctx.cast::<Vec<u8>>()).extend_from_slice(bytes.bytes()) };
}

pub(crate) fn insert(
    world: World<'_>,
    pos: Pos,
    face: u8,
    item: &crate::belt_inventory::TransportedItemStack,
    simulate: bool,
) -> Option<i32> {
    let offer = at(world, pos)?;
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return Some(0);
    };
    let Some(current) = handler(snapshot.state) else {
        return Some(0);
    };
    if !std::ptr::fn_addr_eq(offer, current) {
        return Some(0);
    }
    let Some((accepted, next)) = propose(offer, &snapshot, face, &item.item) else {
        return Some(0);
    };
    if simulate || world.compare_entity(pos, &snapshot, &next) {
        Some(accepted)
    } else {
        Some(0)
    }
}

/// Stage one item admission against the exact destination snapshot. The
/// caller can include this pure proposal in a transaction with its source.
pub(crate) fn prepare(snapshot: &EntitySnapshot, face: u8, item: &Value) -> Option<(i32, Vec<u8>)> {
    propose(handler(snapshot.state)?, snapshot, face, item)
}

fn propose(
    offer: Offer,
    snapshot: &EntitySnapshot,
    face: u8,
    item: &Value,
) -> Option<(i32, Vec<u8>)> {
    let bytes = fastnbt::to_bytes(item).ok()?;
    let mut next = Vec::<u8>::new();
    let sink = abi::Sink {
        ctx: (&raw mut next).cast(),
        put: receive,
    };
    // SAFETY: both saved values and the sink are live for this synchronous call.
    let accepted = unsafe {
        offer(
            abi::Str::new(&snapshot.nbt),
            abi::Str::new(&bytes),
            face,
            sink,
        )
    };
    let accepted = i32::try_from(accepted).ok()?;
    (accepted > 0 && accepted <= crate::belt_inventory::count(item) && !next.is_empty())
        .then_some((accepted, next))
}
