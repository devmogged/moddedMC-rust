//! One-item direct transport output from independently registered kinetic machines.
//! Callbacks are pure NBT proposals: Create reserves the source before handing
//! its item to the existing direct input path, and restores on rejection.
use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::{self, EntitySnapshot, World},
    services,
};

use crate::{
    belt_inventory::{self, TransportedItemStack, count},
    kinetics::{FACES, Kind, Kinetics, offset},
};

// Source state, above state, their effective speeds, saved source, item and
// replacement sinks -> movement face (2..5), or zero when not ready.
type Output = unsafe extern "C" fn(u32, u32, f32, f32, abi::Str, abi::Sink, abi::Sink) -> u8;

#[repr(C)]
struct Table {
    size: usize,
    declare: unsafe extern "C" fn(abi::Str, Output) -> bool,
}
static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    declare,
};
static DECLARED: Mutex<Option<HashMap<String, Output>>> = Mutex::new(None);
static STATES: OnceLock<HashMap<u32, Option<Output>>> = OnceLock::new();

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime service table.
    unsafe {
        host.publish(
            reg,
            "create:direct_item_output",
            1,
            (&raw const TABLE).cast(),
        )
    }
}

unsafe extern "C" fn declare(selector: abi::Str, output: Output) -> bool {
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
                entry.insert(output);
                true
            }
            std::collections::hash_map::Entry::Occupied(entry) => {
                std::ptr::fn_addr_eq(*entry.get(), output)
            }
        }
    }))
    .unwrap_or(false)
}

fn handlers() -> Option<&'static HashMap<u32, Option<Output>>> {
    let content = crate::CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        let declarations = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        let mut resolved = HashMap::new();
        if let Some(declarations) = declarations.as_ref() {
            for (selector, &output) in declarations {
                if let Some(state) = content.state(selector) {
                    resolved
                        .entry(state)
                        .and_modify(|old: &mut Option<Output>| {
                            if !old.is_some_and(|prior| std::ptr::fn_addr_eq(prior, output)) {
                                *old = None;
                            }
                        })
                        .or_insert(Some(output));
                }
            }
        }
        resolved
    }))
}

unsafe extern "C" fn receive(ctx: *mut std::ffi::c_void, _: u64, bytes: abi::Str) {
    // SAFETY: ctx and bytes are live for this synchronous callback.
    unsafe { (*ctx.cast::<Vec<u8>>()).extend_from_slice(bytes.bytes()) };
}

fn sink(out: &mut Vec<u8>) -> abi::Sink {
    abi::Sink {
        ctx: (&raw mut *out).cast(),
        put: receive,
    }
}

fn route(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    side: u8,
    item: &TransportedItemStack,
    simulate: bool,
) -> bool {
    let above = offset(pos, FACES[1]);
    // Java's tryExportingToBeltFunnel takes the opposite of the movement side.
    if let Some(accepted) =
        crate::funnel::addon_output(world, kinetics, above, side ^ 1, item, simulate)
    {
        return accepted == 1;
    }
    route_adjacent(world, kinetics, pos, side, item, simulate, true)
}

pub(crate) fn route_adjacent(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    side: u8,
    item: &TransportedItemStack,
    simulate: bool,
    allow_air: bool,
) -> bool {
    let next = offset(pos, FACES[usize::from(side)]);
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[next], &mut state) || state[0] == content::UNLOADED_STATE {
        return false;
    }
    if let Some(depot) = kinetics.depots.get_mut(&next) {
        return crate::depot::offer_from_side(world, next, depot, item, side, simulate) == 1;
    }
    if let Some(drain) = kinetics.item_drains.get_mut(&next) {
        return drain.offer(item, side, simulate) == 1;
    }
    if let Some(accepted) = crate::addon_item_input::insert(world, next, side ^ 1, item, simulate) {
        return accepted == 1;
    }
    if matches!(kinetics.kind(next), Some(Kind::Belt(_))) {
        return belt_inventory::try_inserting_from_side(
            world, kinetics, None, next, item, side, simulate,
        );
    }
    if kinetics.chutes.entries.contains_key(&next) {
        return crate::states().is_some_and(|states| {
            crate::chute::direct_insert(world, states, &mut kinetics.chutes, next, item, simulate)
                == 1
        });
    }
    if crate::funnel::direct_input_present(&kinetics.funnels, next) {
        return crate::funnel::insert_from_belt_end(world, kinetics, next, item, simulate) == 1;
    }
    if kinetics.kind(next) == Some(Kind::Millstone) {
        return crate::millstone::insert(kinetics, next, &item.item, simulate) == 1;
    }
    if crate::crusher::is_controller(kinetics, next, side) {
        return crate::crusher::insert(kinetics, next, &item.item, simulate) == 1;
    }
    // Retain the existing conservative free-air rule; never eject into an
    // unloaded or occupied destination.
    if !allow_air || crate::CONTENT.get().and_then(|c| c.state("minecraft:air")) != Some(state[0]) {
        return false;
    }
    if simulate {
        return true;
    }
    let [dx, _, dz] = FACES[usize::from(side)].map(f64::from);
    let position = [
        f64::from(pos.x) + 0.5 + dx * 0.5,
        f64::from(pos.y) + 1.0,
        f64::from(pos.z) + 0.5 + dz * 0.5,
    ];
    crate::STACKS
        .get()
        .zip(item.bytes())
        .is_some_and(|(stacks, bytes)| {
            stacks
                .spawn(world, position, [dx * 0.0625, 0.125, dz * 0.0625], &bytes)
                .is_some()
        })
}

pub(crate) fn tick(world: World<'_>, kinetics: &mut Kinetics) {
    let Some(handlers) = handlers().filter(|handlers| !handlers.is_empty()) else {
        return;
    };
    let positions = kinetics.take_positions_of(crate::kinetics::KindBucket::Addon);
    for &pos in &positions {
        let rpm = kinetics.get(pos).map_or(0.0, |be| be.get_speed());
        if rpm == 0.0 {
            continue;
        }
        let above = offset(pos, FACES[1]);
        let mut states = [content::UNLOADED_STATE; 2];
        if !world.read(&[pos, above], &mut states) {
            continue;
        }
        let Some(Some(output)) = handlers.get(&states[0]) else {
            continue;
        };
        let Some(old) = world
            .entity_snapshot(pos)
            .filter(|old| old.state == states[0])
        else {
            continue;
        };
        let above_rpm = kinetics.get(above).map_or(0.0, |be| be.get_speed());
        let mut bytes = Vec::new();
        let mut replacement = Vec::new();
        // SAFETY: both sinks and saved source are live only during this call.
        let side = unsafe {
            output(
                old.state,
                states[1],
                rpm,
                above_rpm,
                abi::Str::new(&old.nbt),
                sink(&mut bytes),
                sink(&mut replacement),
            )
        };
        if !(2..=5).contains(&side) || replacement.is_empty() {
            continue;
        }
        let Ok(stack) = fastnbt::from_bytes(&bytes) else {
            continue;
        };
        if count(&stack) != 1 {
            continue;
        }
        let item = TransportedItemStack::new(stack);
        if !route(world, kinetics, pos, side, &item, true)
            || !world.compare_entity(pos, &old, &replacement)
        {
            continue;
        }
        if !route(world, kinetics, pos, side, &item, false) {
            let reserved = EntitySnapshot {
                nbt: replacement,
                ..old.clone()
            };
            world.compare_entity(pos, &reserved, &old.nbt);
        }
    }
    kinetics.recycle_positions(positions);
}
