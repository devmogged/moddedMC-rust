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

#[cfg(test)]
mod tests {
    use super::*;
    use moddedmc_api::abi::{Pos, UNLOADED_STATE, WorldRef};
    use pumpkin_config::world::LevelConfig;
    use pumpkin_core::block::registry::default_registry;
    use pumpkin_data::dimension::Dimension;
    use pumpkin_util::world_seed::Seed;
    use pumpkin_world::{level::Level, world_info::LevelData};

    struct Visit {
        calls: usize,
        expected: WorldRef,
        matched: bool,
        state: u32,
        read: bool,
    }

    unsafe extern "C" fn record(ctx: *mut c_void, world: WorldRef) {
        // SAFETY: the test borrows Visit and the host borrows the world for this call.
        let result = unsafe { &mut *ctx.cast::<Visit>() };
        result.calls += 1;
        result.matched = result.expected == world;
        let pos = Pos {
            x: 128,
            y: 64,
            z: 128,
        };
        // SAFETY: the world is borrowed and the buffers have space for one entry.
        result.read = unsafe {
            (crate::content::WORLD.read)(world, &raw const pos, &raw mut result.state, 1)
        };
    }

    #[test]
    fn exact_loaded_dimension_is_visited_without_loading_chunks() -> std::io::Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let root = std::env::temp_dir().join(format!("mmc-world-visit-{}", uuid::Uuid::new_v4()));
        let dimension = Dimension::THE_NETHER;
        let world = {
            let _runtime = runtime.enter();
            World::load(
                Level::from_root_folder(
                    &LevelConfig::default(),
                    root.clone(),
                    0,
                    dimension.clone(),
                ),
                Arc::new(Arc::new(LevelData::default(Seed(0))).into()),
                dimension,
                default_registry(),
                std::sync::Weak::new(),
            )
        };
        let loaded = std::slice::from_ref(&world);
        let mut result = Visit {
            calls: 0,
            expected: ptr::from_ref(world.as_ref()).cast(),
            matched: false,
            state: 0,
            read: false,
        };
        let ctx = (&raw mut result).cast();
        let lookup = |worlds: &[Arc<World>], dimension: Str| {
            // SAFETY: the ID and test context stay live for each call.
            unsafe { visit_loaded(worlds, dimension, ctx, record) }
        };

        let id = Str::from("minecraft:the_nether");
        assert!(world.level.loaded_chunks.is_empty());
        assert!(lookup(loaded, id));
        assert!(result.matched);
        assert!(result.read);
        assert_eq!(result.state, UNLOADED_STATE);
        assert!(world.level.loaded_chunks.is_empty());

        for bad_id in [
            "",
            "the_nether",
            "minecraft:THE_NETHER",
            "minecraft:the_nether:extra",
            "minecraft:the_end",
        ] {
            assert!(!lookup(loaded, Str::from(bad_id)));
        }
        assert!(!lookup(loaded, Str::new(&[0xff])));
        assert!(!lookup(&[], id));
        assert!(!lookup(&[world.clone(), world.clone()], id));
        world.level.cancel_token.cancel();
        assert!(!lookup(loaded, id));
        runtime.block_on(world.level.shutdown());
        assert_eq!(result.calls, 1);
        drop(world);
        std::fs::remove_dir_all(root)
    }
}
