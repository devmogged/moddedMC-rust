//! The released fluid capability is the same on all six faces. Its combined
//! tanks drain outputs before inputs, but insertion may only fill an input.
use super::{BasinTanks, FluidStack};
use crate::release_machine_owners::BASIN_FLUID_PORTS;
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::World,
    services::{self, fluid_handlers as handlers, item_fluid},
};
use std::{collections::HashMap, ffi::c_void, panic::catch_unwind};

static HANDLERS: handlers::ResourceTable = handlers::ResourceTable {
    base: handlers::Table {
        size: size_of::<handlers::ResourceTable>(),
        query,
        transfer,
    },
    query_resources,
};
static PLAN: handlers::PlanTable = handlers::PlanTable {
    size: size_of::<handlers::PlanTable>(),
    plan,
};

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: these immutable owner-scoped tables live for the process.
    unsafe {
        host.publish(
            reg,
            "create:fluid_handlers",
            handlers::VERSION,
            (&raw const HANDLERS).cast(),
        )?;
        host.publish(
            reg,
            "create:fluid_transfer_plan",
            handlers::PLAN_VERSION,
            (&raw const PLAN).cast(),
        )
    }
}
fn exposes_fluid_port(state: u32) -> bool {
    crate::states()
        .and_then(|ids| ids.by_id.get(&state))
        .is_some_and(|entry| BASIN_FLUID_PORTS.contains(&entry.block))
}
fn visit_tanks(
    world: World<'_>,
    pos: Pos,
    face: u8,
    mut visit: impl FnMut(Option<&FluidStack>, u32),
) -> Option<()> {
    let before = world.entity_snapshot(pos)?;
    if face >= 6 || !exposes_fluid_port(before.state) {
        return None;
    }
    let tanks = BasinTanks::load(&fastnbt::from_bytes(&before.nbt).ok()?)?;
    for tank in tanks.0.iter().flatten() {
        visit(tank.fluid(), tank.capacity());
    }
    Some(())
}
unsafe extern "C" fn query(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    ctx: *mut c_void,
    emit: handlers::TankVisit,
) -> bool {
    catch_unwind(|| {
        // SAFETY: the world, context and visitor belong to this synchronous call.
        unsafe {
            services::with_borrowed_world(raw, |w| {
                visit_tanks(w, pos, face, |f, cap| {
                    emit(
                        ctx,
                        f.map_or("", |v| v.id.as_str()).into(),
                        f.map_or(0, |v| v.amount),
                        cap,
                    );
                })
                .is_some()
            })
        }
        .unwrap_or(false)
    })
    .unwrap_or(false)
}
unsafe extern "C" fn query_resources(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    ctx: *mut c_void,
    emit: item_fluid::Visit,
) -> bool {
    catch_unwind(|| {
        // SAFETY: all slices and the visitor are borrowed for this synchronous query.
        unsafe {
            services::with_borrowed_world(raw, |w| {
                visit_tanks(w, pos, face, |f, cap| {
                    let components = f
                        .and_then(|v| v.components.as_ref())
                        .and_then(|v| fastnbt::to_bytes(v).ok())
                        .unwrap_or_default();
                    emit(
                        ctx,
                        f.map_or("", |v| v.id.as_str()).into(),
                        abi::Str::new(&components),
                        f.map_or(0, |v| v.amount),
                        cap,
                    );
                })
                .is_some()
            })
        }
        .unwrap_or(false)
    })
    .unwrap_or(false)
}
fn request(id: &[u8], components: &[u8], amount: u32) -> Option<FluidStack> {
    let id = std::str::from_utf8(id).ok()?;
    let (namespace, path) = id.split_once(':')?;
    if namespace.is_empty()
        || path.is_empty()
        || id == "minecraft:empty"
        || amount == 0
        || !namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        || !path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_./-".contains(&b))
    {
        return None;
    }
    let components = if components.is_empty() {
        None
    } else {
        Some(Value::Compound(fastnbt::from_bytes(components).ok()?))
    };
    Some(FluidStack {
        id: id.to_owned(),
        amount,
        components,
    })
}
fn exchange(
    state: u32,
    face: u8,
    saved: &[u8],
    fluid: &FluidStack,
    insert: bool,
) -> Option<(u32, Vec<u8>)> {
    if face >= 6 || !exposes_fluid_port(state) {
        return None;
    }
    let mut data: HashMap<String, Value> = fastnbt::from_bytes(saved).ok()?;
    let mut tanks = BasinTanks::load(&data)?;
    let n = tanks.exchange(fluid, !insert);
    if n == 0 {
        return None;
    }
    tanks.store(&mut data);
    Some((n, fastnbt::to_bytes(&data).ok()?))
}
unsafe extern "C" fn plan(
    state: u32,
    face: u8,
    saved: abi::Str,
    id: abi::Str,
    components: abi::Str,
    n: u32,
    insert: bool,
    out: abi::Sink,
) -> bool {
    catch_unwind(|| {
        if !(1..=1024).contains(&id.len)
            || !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&saved.len)
            || components.len > abi::MAX_STACK_BYTES
        {
            return false;
        }
        // SAFETY: the caller lends the bounded saved image, resource and sink.
        unsafe {
            let Some(fluid) = request(id.bytes(), components.bytes(), n) else {
                return false;
            };
            let Some((moved, next)) = exchange(state, face, saved.bytes(), &fluid, insert) else {
                return false;
            };
            if moved != n {
                return false;
            }
            (out.put)(out.ctx, 0, abi::Str::new(&next));
        }
        true
    })
    .unwrap_or(false)
}
unsafe extern "C" fn transfer(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    id: abi::Str,
    n: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    catch_unwind(|| {
        if !(1..=1024).contains(&id.len) {
            return 0;
        }
        // SAFETY: the world and resource identifier are borrowed until this call returns.
        unsafe {
            services::with_borrowed_world(raw, |w| {
                let fluid = request(id.bytes(), &[], n)?;
                moddedmc_api::fluid_world::require_registry()
                    .ok()?
                    .registry_id(&fluid.id)?;
                let before = w.entity_snapshot(pos)?;
                let (moved, next) = exchange(before.state, face, &before.nbt, &fluid, insert)?;
                (simulate || w.compare_entity(pos, &before, &next)).then_some(moved)
            })
        }
        .flatten()
        .unwrap_or(0)
    })
    .unwrap_or(0)
}
