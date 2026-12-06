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

    #[derive(Default)]
    struct EntityVisit {
        snapshot: Option<(u32, u64, Vec<u8>)>,
        expected: Option<(u32, u64, Vec<u8>)>,
        replacement: Vec<u8>,
        committed: bool,
    }

    unsafe extern "C" fn copy_entity(ctx: *mut c_void, _: u64, value: Str) {
        // SAFETY: the caller keeps the vector and returned bytes alive for this call.
        unsafe { (*ctx.cast::<Vec<u8>>()).extend_from_slice(value.bytes()) };
    }

    unsafe extern "C" fn visit_entity(ctx: *mut c_void, world: WorldRef) {
        // SAFETY: the visitor borrows its context and the resolved world inline.
        let result = unsafe { &mut *ctx.cast::<EntityVisit>() };
        let pos = Pos { x: 8, y: 64, z: 8 };
        if let Some((state, incarnation, expected)) = &result.expected {
            // SAFETY: the world and both NBT inputs are borrowed for this call.
            result.committed = unsafe {
                (crate::content::WORLD.compare_content_entity)(
                    world,
                    pos,
                    *state,
                    *incarnation,
                    Str::new(expected),
                    Str::new(&result.replacement),
                )
            };
        }
        let mut state = 0;
        let mut incarnation = 0;
        let mut bytes = Vec::new();
        // SAFETY: all output slots and the vector sink are live for this call.
        let found = unsafe {
            (crate::content::WORLD.content_entity_snapshot)(
                world,
                pos,
                &raw mut state,
                &raw mut incarnation,
                moddedmc_api::abi::Sink {
                    ctx: (&raw mut bytes).cast(),
                    put: copy_entity,
                },
            )
        };
        result.snapshot = found.then_some((state, incarnation, bytes));
    }

    #[test]
    fn scoped_entity_transactions_reject_stale_and_unloaded_targets() -> std::io::Result<()> {
        // The custom block registry is process-wide and cannot be reset between tests.
        let result = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "loaded_worlds::tests::scoped_entity_transactions_child",
                "--nocapture",
            ])
            .output()?;
        assert!(result.status.success(), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
        Ok(())
    }

    #[test]
    #[ignore = "isolated content registry for scoped entity transactions"]
    #[allow(clippy::too_many_lines)]
    fn scoped_entity_transactions_child() -> Result<(), Box<dyn std::error::Error>> {
        use pumpkin_core::block::entities::content::ContentBlockEntity;
        use pumpkin_data::{
            Block,
            content::{BlockDefinition, Registry, StateDefinition},
            item::Item,
        };
        use pumpkin_nbt::Nbt;
        use pumpkin_util::math::{position::BlockPos, vector2::Vector2};
        use pumpkin_world::chunk::ChunkData;

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let root = std::env::temp_dir().join(format!("mmc-scoped-entity-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root)?;
        let definition = BlockDefinition {
            name: "test:scoped_cell".into(),
            display_name: "Scoped cell".into(),
            entity: Some("test:scoped_cell".into()),
            item_carrier: &Item::STONE,
            item_alias: None,
            item_components: vec![],
            material: None,
            experience: None,
            fire: None,
            experience: None,
            states: vec![StateDefinition {
                properties: std::collections::BTreeMap::new(),
                physical: Block::STONE.default_state,
                luminance: None,
                face_support: None,
                connections: None,
                water_fill: None,
                random_ticks: false,
                carrier: Block::NOTE_BLOCK.default_state.id,
                carrier_replacement: None,
                predicates: pumpkin_data::content::StatePredicates::default(),
                shape: vec![],
            }],
        };
        let registry = Registry::open(&root.join("registry.dat"), &[definition], &[])?;
        let state = registry
            .block("test:scoped_cell")
            .ok_or("missing test block")?
            .default_state
            .id;
        registry.install()?;
        let dimension = Dimension::THE_NETHER;
        let world = {
            let _runtime = runtime.enter();
            World::load(
                Level::from_root_folder(
                    &LevelConfig::default(),
                    root.join("world"),
                    0,
                    dimension.clone(),
                ),
                Arc::new(Arc::new(LevelData::default(Seed(0))).into()),
                dimension,
                default_registry(),
                std::sync::Weak::new(),
            )
        };
        let chunk_pos = Vector2::new(0, 0);
        let chunk = ChunkData::empty_sync(0, 0);
        chunk.set_block_absolute_y(8, 64, 8, state);
        world.level.loaded_chunks.insert(chunk_pos, chunk);
        let pos = BlockPos::new(8, 64, 8);
        let new_entity = || Arc::new(ContentBlockEntity::new("test:scoped_cell", pos));
        world.add_block_entity(new_entity());
        let loaded = std::slice::from_ref(&world);
        let id = Str::from("minecraft:the_nether");
        let lookup = |dimension, result: &mut EntityVisit| {
            // SAFETY: the world list, dimension and context stay live through the visit.
            unsafe {
                visit_loaded(
                    loaded,
                    dimension,
                    std::ptr::from_mut::<EntityVisit>(result).cast(),
                    visit_entity,
                )
            }
        };
        let mut result = EntityVisit::default();
        assert!(lookup(id, &mut result));
        let original = result.snapshot.take().ok_or("missing initial snapshot")?;
        assert_eq!(original.0, state.as_u32());
        let mut after = crate::content::read_nbt(&original.2).ok_or("invalid snapshot")?;
        after.put_int("value", 42);
        result.replacement = Nbt::from(after).write_canonical().to_vec();
        result.expected = Some(original.clone());

        // A new entity with identical state and NBT is still a different incarnation.
        world.add_block_entity(new_entity());
        assert!(lookup(id, &mut result));
        assert!(!result.committed);
        let fresh = result
            .snapshot
            .take()
            .ok_or("missing replacement snapshot")?;
        assert_ne!(fresh.1, original.1);
        assert_eq!(fresh.2, original.2);
        result.expected = Some(fresh.clone());

        // An absent dimension never invokes the visitor or modifies the loaded target.
        assert!(!lookup(Str::from("minecraft:the_end"), &mut result));
        assert!(result.snapshot.is_none());
        let (_, chunk) = world
            .level
            .loaded_chunks
            .remove(&chunk_pos)
            .ok_or("missing chunk")?;
        assert!(lookup(id, &mut result));
        assert!(!result.committed);
        assert!(result.snapshot.is_none());
        assert!(world.level.loaded_chunks.is_empty());
        world.level.loaded_chunks.insert(chunk_pos, chunk);

        // The same preimage remains valid after both failed attempts.
        assert!(lookup(id, &mut result));
        assert!(result.committed);
        let updated = result.snapshot.take().ok_or("missing committed snapshot")?;
        assert_eq!(updated.1, fresh.1);
        assert_eq!(updated.2, result.replacement);
        world.level.cancel_token.cancel();
        assert!(!lookup(id, &mut result));
        runtime.block_on(world.level.shutdown());
        drop(world);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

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
