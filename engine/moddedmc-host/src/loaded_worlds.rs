use std::{ffi::c_void, ptr, sync::Arc};

use moddedmc_api::abi::{LoadedWorldVisit, LoadedWorldsV1, Str};
use pumpkin_core::world::World;

pub static LOADED_WORLDS: LoadedWorldsV1 = LoadedWorldsV1 {
    size: size_of::<LoadedWorldsV1>(),
    with_world,
};

unsafe extern "C" fn with_world(dimension: Str, ctx: *mut c_void, visit: LoadedWorldVisit) -> bool {
    let Some(server) = crate::native::SERVER.get() else {
        return false;
    };
    if server.stop_token.is_cancelled() {
        return false;
    }
    // SAFETY: the caller borrows the ID and visitor context for this inline call.
    unsafe { visit_loaded(&server.worlds.load(), dimension, ctx, visit) }
}

unsafe fn visit_loaded(
    worlds: &[Arc<World>],
    dimension: Str,
    ctx: *mut c_void,
    visit: LoadedWorldVisit,
) -> bool {
    // SAFETY: the caller keeps the ID bytes alive.
    let id = unsafe { dimension.str() };
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    if namespace.is_empty()
        || path.is_empty()
        || !namespace.chars().all(crate::ns_char)
        || !path.chars().all(|c| crate::ns_char(c) || c == '/')
    {
        return false;
    }
    let mut matches = worlds
        .iter()
        .filter(|world| world.dimension.minecraft_name == id);
    let Some(world) = matches.next() else {
        return false;
    };
    if matches.next().is_some() || world.level.cancel_token.is_cancelled() {
        return false;
    }
    // SAFETY: the caller keeps ctx live and the world-list snapshot owns the world
    // for the entire synchronous visit.
    unsafe { visit(ctx, ptr::from_ref(world.as_ref()).cast()) };
    true
}
