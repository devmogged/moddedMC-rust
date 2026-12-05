//! Independently loaded movement actors borrow the body's combined fluid storage.
use std::{
    collections::HashMap,
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    RegistrationError, Registry, abi,
    content::World,
    services::{self, create_mounted_fluid::*},
};

use crate::{
    collider::Frame,
    contraption::Blocks,
    fluids::{mounted_transfer, pipe_connection::FluidStack},
};

static DECLARED: Mutex<Option<HashMap<String, TickCallback>>> = Mutex::new(None);
static ACTORS: OnceLock<HashMap<String, TickCallback>> = OnceLock::new();
static TABLE: Table = Table {
    size: size_of::<Table>(),
    declare,
};

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime service table.
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn declare(id: abi::Str, tick: TickCallback) -> bool {
    catch_unwind(|| {
        if id.len > 256 {
            return false;
        }
        // SAFETY: registration lends the identifier for this call.
        let id = unsafe { id.str() };
        let Some((ns, path)) = id.split_once(':') else {
            return false;
        };
        if ns.is_empty()
            || path.is_empty()
            || matches!(ns, "minecraft" | "create")
            || !ns
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
            || !path
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
        {
            return false;
        }
        let mut declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        if ACTORS.get().is_some() {
            return false;
        }
        let actors = declared.get_or_insert_with(HashMap::new);
        if let Some(&old) = actors.get(id) {
            return std::ptr::fn_addr_eq(old, tick);
        }
        actors.insert(id.into(), tick);
        true
    })
    .unwrap_or(false)
}

fn actors() -> &'static HashMap<String, TickCallback> {
    ACTORS.get_or_init(|| {
        DECLARED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or_default()
    })
}

struct Storage<'a> {
    blocks: &'a mut Blocks,
    dirty: bool,
}

unsafe extern "C" fn fill(ctx: *mut c_void, id: abi::Str, amount: u32, simulate: bool) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        if ctx.is_null() || id.len == 0 || id.len > 256 || amount == 0 || amount > i32::MAX as u32 {
            return 0;
        }
        // SAFETY: tick lends this exclusive body and the caller lends its fluid ID.
        let storage = unsafe { &mut *ctx.cast::<Storage<'_>>() };
        let id = unsafe { id.str() };
        let fluid = FluidStack {
            id: id.to_owned(),
            amount,
            components: None,
        };
        let accepted = mounted_transfer::fill_body(storage.blocks, &fluid, simulate);
        storage.dirty |= !simulate && accepted != 0;
        accepted
    }))
    .unwrap_or(0)
}

pub(crate) fn tick(blocks: &mut Blocks, world: World<'_>, frame: Frame) -> bool {
    let actors = actors();
    if actors.is_empty()
        || !blocks
            .palette
            .iter()
            .any(|entry| actors.contains_key(&entry.name))
    {
        return false;
    }
    let Some(now) = world.game_time() else {
        return false;
    };
    if blocks.fluid_actor_tick.replace(now) == Some(now) {
        return false;
    }
    let mut changed = false;
    for i in 0..blocks.block_list.len() {
        let block = &blocks.block_list[i];
        let entry = &blocks.palette[block.palette_index()];
        let Some(&callback) = actors.get(&entry.name) else {
            continue;
        };
        if blocks.disabled_actors.disables(&entry.name) {
            continue;
        }
        let center = frame.to_world(block.local_pos().map(|n| f64::from(n) + 0.5));
        let mut storage = Storage {
            blocks,
            dirty: false,
        };
        let input = Input {
            world: world.as_raw(),
            center,
            storage: (&raw mut storage).cast(),
            fill,
        };
        // SAFETY: the registered callback receives only live synchronous borrows.
        unsafe { callback(&raw const input) };
        changed |= storage.dirty;
    }
    changed
}
