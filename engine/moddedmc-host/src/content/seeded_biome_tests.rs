use super::{Dimension, Pos, Vector2, World, abi, in_biome};
use arc_swap::ArcSwap;
use pumpkin_config::world::LevelConfig;
use pumpkin_core::world::LevelData;
use pumpkin_data::biome::Biome;
use pumpkin_util::world_seed::Seed;
use pumpkin_world::{chunk::ChunkData, level::Level};
use std::{io, ptr, sync::Arc};

#[test]
fn named_interface_reads_the_seeded_palette_and_does_not_generate_its_neighbor() -> io::Result<()> {
    // The real Level owns a Tokio-backed chunk scheduler even when no chunk is generated.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let _entered = runtime.enter();
    let folder = tempfile::tempdir()?;
    let level = Level::from_root_folder(
        &LevelConfig::default(),
        folder.path().to_owned(),
        7526,
        Dimension::OVERWORLD,
    )?;
    let data = ArcSwap::from_pointee(LevelData::default(Seed(7526)));
    let world = World::load(
        Arc::clone(&level),
        Arc::new(data),
        Dimension::OVERWORLD,
        Arc::default(),
        std::sync::Weak::new(),
    );
    // SAFETY: both lookups borrow a valid static name; only v1 is implemented.
    let table = unsafe { crate::interfaces::get_interface(abi::SEEDED_BLOCK_BIOME.into(), 1) };
    assert_eq!(table, ptr::from_ref(&super::SEEDED_BLOCK_BIOME).cast());
    // SAFETY: the queried name is static and no table is used from the unimplemented version.
    let missing = unsafe { crate::interfaces::get_interface(abi::SEEDED_BLOCK_BIOME.into(), 2) };
    assert!(missing.is_null());
    // SAFETY: the pointer equals the immutable, process-lifetime v1 table above.
    let api = unsafe { &*table.cast::<abi::SeededBlockBiomeV1>() };
    let raw = Arc::as_ptr(&world).cast();
    let read = |pos: Pos, id: &str| {
        // SAFETY: the Arc and selector are borrowed for the whole call.
        unsafe { (api.contains)(raw, pos, id.into()) }
    };

    let origin_key = Vector2::new(64, 64);
    let west_key = Vector2::new(63, 64);
    let origin = ChunkData::empty_sync(64, 64);
    let west = ChunkData::empty_sync(63, 64);
    // Seed 7526: raw quart (257,20,257), selected quart (256,20,257).
    // Relative quart Y is offset from this Overworld chunk's -64 floor.
    let center = Pos {
        x: 1028,
        y: 80,
        z: 1028,
    };
    origin
        .section
        .set_relative_biome(1, 36, 1, Biome::PLAINS.id);
    origin
        .section
        .set_relative_biome(0, 36, 1, Biome::LUSH_CAVES.id);
    level.loaded_chunks.insert(origin_key, Arc::clone(&origin));
    assert_eq!(read(center, "minecraft:lush_caves"), 1);
    assert_eq!(read(center, "minecraft:plains"), 0);
    let outside = Pos {
        y: i32::MAX,
        ..center
    };
    assert_eq!(read(outside, "minecraft:plains"), -1);
    // SAFETY: the invalid UTF-8 byte remains readable for this call.
    let invalid = unsafe { (api.contains)(raw, center, abi::Str::new(&[0xff])) };
    assert_eq!(invalid, -1);
    let raw_plains = |pos| {
        // SAFETY: the same world and the static selector live through the raw-quart call.
        unsafe { in_biome(raw, pos, "minecraft:plains".into()) }
    };
    assert_eq!(raw_plains(center), 1);
    assert_eq!(raw_plains(outside), -1);

    // A second fixed point is in the loaded origin but selects the quart
    // containing (1020,200,1028), in the chunk immediately to its west.
    let edge = Pos {
        x: 1024,
        y: 200,
        z: 1030,
    };
    origin
        .section
        .set_relative_biome(0, 66, 1, Biome::PLAINS.id);
    west.section.set_relative_biome(3, 66, 1, Biome::DESERT.id);
    assert_eq!(raw_plains(edge), 1);
    assert_eq!(read(edge, "minecraft:desert"), -1);
    assert!(!level.loaded_chunks.contains_key(&west_key));
    level.loaded_chunks.insert(west_key, Arc::clone(&west));
    assert_eq!(raw_plains(edge), 1);
    assert_eq!(read(edge, "minecraft:desert"), 1);
    assert_eq!(read(edge, "minecraft:plains"), 0);
    level.loaded_chunks.remove(&west_key);
    assert_eq!(read(edge, "minecraft:desert"), -1);
    assert!(!level.loaded_chunks.contains_key(&west_key));

    level.loaded_chunks.remove(&origin_key);
    level.loaded_chunks.insert(west_key, west);
    assert_eq!(raw_plains(edge), -1);
    assert_eq!(read(edge, "minecraft:desert"), -1);
    assert!(!level.loaded_chunks.contains_key(&origin_key));
    Ok(())
}
