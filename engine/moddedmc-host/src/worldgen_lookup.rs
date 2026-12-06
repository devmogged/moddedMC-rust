//! Read the active generator, including datapack biome sources, without chunk tickets.
use moddedmc_api::abi::{self, Pos, Sink, Str, WorldRef};
use pumpkin_data::{
    biome::Biome,
    structures::{Structure, StructureKeys, StructurePlacementType, StructureSet},
};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::math::vector2::Vector2;
use pumpkin_world::{
    biome::BiomeSupplier,
    generation::{
        generator::{
            VanillaGenerator, WorldGenerator,
            structure_finder::{locate_pos, structure_start_at},
        },
        noise::router::multi_noise_sampler::MultiNoiseSampler,
        structure::placement::{RingLayout, get_structure_chunk_in_region},
        structure::structure_biome_ids,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::{Arc, LazyLock, Mutex},
};
use tokio::sync::Semaphore;
use uuid::Uuid;

pub static LOOKUP: abi::WorldgenLookupRegistry = abi::WorldgenLookupRegistry {
    base: abi::WorldgenLookupV1 {
        size: size_of::<abi::WorldgenLookupRegistry>(),
        biomes,
        noise_biomes,
        height_bounds,
    },
    registry_snapshot,
};

pub static STRUCTURES: abi::WorldgenStructuresV1 = abi::WorldgenStructuresV1 {
    size: size_of::<abi::WorldgenStructuresV1>(),
    structures,
    placements,
    spread_candidate,
    ring_chunks,
    structure_start,
};

fn emit(out: &Sink, key: u64, name: &str) {
    let id = full_id(name);
    // SAFETY: identifier bytes remain live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, key, Str::from(id.as_str())) };
}

type Catalog = BTreeMap<String, BTreeSet<String>>;

fn full_id(name: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    }
}

fn catalog_snapshot<'a>(
    dimensions: impl IntoIterator<Item = (&'a str, &'a WorldGenerator)>,
    structure_names: &[&str],
) -> Option<(Catalog, Catalog)> {
    let mut biomes = Catalog::new();
    let mut structures = Catalog::new();
    let mut biome_names = BTreeMap::new();
    for id in 0..Biome::registry_size() {
        let id = u8::try_from(id).ok()?;
        let biome = Biome::from_id(id)?;
        let name = full_id(biome.registry_id);
        if biomes.insert(name.clone(), BTreeSet::new()).is_some() {
            return None;
        }
        biome_names.insert(u16::from(id), name);
    }
    let mut structure_biomes = Vec::new();
    for name in structure_names {
        let key = StructureKeys::from_name(name)?;
        let name = full_id(name);
        if structures.insert(name.clone(), BTreeSet::new()).is_some() {
            return None;
        }
        structure_biomes.push((name, structure_biome_ids(key, Structure::get(&key))?));
    }
    let mut seen_dimensions = BTreeSet::new();
    for (dimension, generator) in dimensions {
        let dimension = full_id(dimension);
        if !seen_dimensions.insert(dimension.clone()) {
            return None;
        }
        let possible: BTreeSet<u16> = match generator {
            WorldGenerator::Noise(generator) => generator.possible_biomes.iter().copied().collect(),
            WorldGenerator::Flat(generator) => {
                [u16::from(Biome::from_name(&generator.biome)?.id)].into()
            }
            WorldGenerator::Custom(_) => return None,
        };
        for id in &possible {
            biomes
                .get_mut(biome_names.get(id)?)?
                .insert(dimension.clone());
        }
        // Eligibility is based on the structure's biome holder set, independent
        // of whether a placement is enabled or even registered for that structure.
        for (name, allowed) in &structure_biomes {
            if allowed.iter().any(|id| possible.contains(id)) {
                structures.get_mut(name)?.insert(dimension.clone());
            }
        }
    }
    if seen_dimensions.is_empty() {
        return None;
    }
    Some((biomes, structures))
}

fn emit_catalog(out: &Sink, entries: Catalog) {
    for (key, (id, dimensions)) in entries.into_iter().enumerate() {
        emit(out, key as u64, &id);
        for dimension in dimensions {
            emit(out, key as u64, &dimension);
        }
    }
}

unsafe extern "C" fn registry_snapshot(biomes: Sink, structures: Sink) -> bool {
    let Some(server) = crate::native::SERVER.get() else {
        return false;
    };
    let worlds = server.worlds.load_full();
    if server.stop_token.is_cancelled()
        || worlds
            .iter()
            .any(|world| world.level.cancel_token.is_cancelled())
    {
        return false;
    }
    let generators: Vec<_> = worlds
        .iter()
        .map(|world| world.level.world_gen.load_full())
        .collect();
    let names = StructureKeys::all_names();
    let Some((biome_entries, structure_entries)) = catalog_snapshot(
        worlds
            .iter()
            .zip(&generators)
            .map(|(world, generator)| (world.dimension.minecraft_name, generator.as_ref())),
        names,
    ) else {
        return false;
    };
    // Reject a snapshot if any of its source registries or generators changed while reading.
    if !std::ptr::eq(names, StructureKeys::all_names())
        || !Arc::ptr_eq(&worlds, &server.worlds.load_full())
        || worlds.iter().zip(&generators).any(|(world, generator)| {
            world.level.cancel_token.is_cancelled()
                || !Arc::ptr_eq(generator, &world.level.world_gen.load_full())
        })
        || server.stop_token.is_cancelled()
    {
        return false;
    }
    emit_catalog(&biomes, biome_entries);
    emit_catalog(&structures, structure_entries);
    true
}

unsafe extern "C" fn biomes(raw: WorldRef, out: Sink) -> bool {
    // SAFETY: the world is borrowed by the caller for this callback.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let generator = world.level.world_gen.load_full();
    match generator.as_ref() {
        WorldGenerator::Noise(generator) => {
            let mut ids: Vec<_> = generator.possible_biomes.iter().copied().collect();
            ids.sort_unstable();
            for id in ids {
                let Some(biome) = u8::try_from(id).ok().and_then(Biome::from_id) else {
                    return false;
                };
                emit(&out, u64::from(id), biome.registry_id);
            }
        }
        WorldGenerator::Flat(generator) => emit(&out, 0, &generator.biome),
        WorldGenerator::Custom(_) => return false,
    }
    true
}

unsafe extern "C" fn height_bounds(raw: WorldRef, bottom: *mut i32, top: *mut i32) -> bool {
    // SAFETY: the caller borrows the world and writable outputs.
    let (Some(world), Some(bottom), Some(top)) = (
        unsafe { crate::content::world(raw) },
        unsafe { bottom.as_mut() },
        unsafe { top.as_mut() },
    ) else {
        return false;
    };
    let generator = world.level.world_gen.load_full();
    let dimension = generator.dimension();
    *bottom = dimension.min_y;
    *top = dimension.min_y.saturating_add(dimension.height);
    *top > *bottom
}

fn enabled_set(generator: &VanillaGenerator, index: u32) -> Option<&'static StructureSet> {
    let index = usize::try_from(index).ok()?;
    generator
        .enabled_structure_sets
        .contains(&index)
        .then_some(())?;
    StructureSet::all().get(index).copied()
}

unsafe extern "C" fn structures(raw: WorldRef, out: Sink) -> bool {
    // SAFETY: the caller borrows the world.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let generator = world.level.world_gen.load_full();
    match generator.as_ref() {
        WorldGenerator::Flat(_) => true,
        WorldGenerator::Custom(_) => false,
        WorldGenerator::Noise(_) => {
            for name in StructureKeys::all_names() {
                let Some(key) = StructureKeys::from_name(name) else {
                    continue;
                };
                if StructureSet::all().iter().enumerate().any(|(index, set)| {
                    set.structures.iter().any(|e| e.structure == key)
                        && generator.can_locate_structure(index, key)
                }) {
                    emit(&out, 0, name);
                }
            }
            true
        }
    }
}

unsafe extern "C" fn placements(raw: WorldRef, target: Str, out: Sink) -> bool {
    // SAFETY: the caller borrows the world and target.
    let (Some(world), Some(key)) = (
        unsafe { crate::content::world(raw) },
        StructureKeys::from_name(unsafe { target.str() }),
    ) else {
        return false;
    };
    let generator = world.level.world_gen.load_full();
    if !matches!(generator.as_ref(), WorldGenerator::Noise(_)) {
        return matches!(generator.as_ref(), WorldGenerator::Flat(_));
    }
    for (index, set) in StructureSet::all().iter().enumerate() {
        if !set.structures.iter().any(|e| e.structure == key)
            || !generator.can_locate_structure(index, key)
        {
            continue;
        }
        let spacing = match &set.placement.placement_type {
            StructurePlacementType::RandomSpread(p) => p.spacing,
            StructurePlacementType::ConcentricRings(_) => 0,
        };
        let bytes = spacing.to_le_bytes();
        // SAFETY: the sink copies bytes synchronously.
        unsafe { (out.put)(out.ctx, index as u64, Str::new(&bytes)) };
    }
    true
}

const CHUNK_LIMIT: u32 = 1_875_000;
const fn valid_chunk(x: i32, z: i32) -> bool {
    x.unsigned_abs() <= CHUNK_LIMIT && z.unsigned_abs() <= CHUNK_LIMIT
}

unsafe extern "C" fn spread_candidate(
    raw: WorldRef,
    placement: u32,
    x: i32,
    z: i32,
    out: *mut Pos,
) -> bool {
    if !valid_chunk(x, z) {
        return false;
    }
    // SAFETY: the caller borrows the world and writable output.
    let (Some(world), Some(out)) = (unsafe { crate::content::world(raw) }, unsafe {
        out.as_mut()
    }) else {
        return false;
    };
    let generator = world.level.world_gen.load_full();
    let WorldGenerator::Noise(generator) = generator.as_ref() else {
        return false;
    };
    let Some(set) = enabled_set(generator, placement) else {
        return false;
    };
    let StructurePlacementType::RandomSpread(p) = &set.placement.placement_type else {
        return false;
    };
    if p.spacing <= 0
        || p.spacing > CHUNK_LIMIT as i32
        || p.separation < 0
        || p.separation >= p.spacing
    {
        return false;
    }
    let (x, z) = get_structure_chunk_in_region(
        p,
        generator.random_config.seed as i64,
        x.div_euclid(p.spacing),
        z.div_euclid(p.spacing),
        set.placement.salt,
    );
    if !valid_chunk(x, z) {
        return false;
    }
    *out = Pos { x, y: 0, z };
    true
}

unsafe extern "C" fn ring_chunks(raw: WorldRef, placement: u32, out: Sink) -> i32 {
    // SAFETY: the caller borrows the world.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return -1;
    };
    let generator = world.level.world_gen.load_full();
    let WorldGenerator::Noise(generator) = generator.as_ref() else {
        return -1;
    };
    let Some(set) = enabled_set(generator, placement) else {
        return -1;
    };
    let StructurePlacementType::ConcentricRings(rings) = &set.placement.placement_type else {
        return -1;
    };
    match generator
        .global_structure_cache
        .try_get_ring_chunks(generator.random_config.seed as i64, rings)
    {
        RingLayout::Pending => 2,
        RingLayout::Failed => -1,
        RingLayout::Ready(chunks) => {
            for (index, &(x, z)) in chunks.iter().enumerate() {
                let mut bytes = [0; 8];
                bytes[..4].copy_from_slice(&x.to_le_bytes());
                bytes[4..].copy_from_slice(&z.to_le_bytes());
                // SAFETY: bytes are live until the sink returns.
                unsafe { (out.put)(out.ctx, index as u64, Str::new(&bytes)) };
            }
            1
        }
    }
}

const SAVED_START_LIMIT: usize = 4096;
const SAVED_START_CONCURRENCY: usize = 16;
type ChunkKey = (Uuid, i32, i32);

#[derive(Default)]
struct SavedStarts {
    ready: HashMap<ChunkKey, ChunkStarts>,
    order: VecDeque<ChunkKey>,
    pending: BTreeSet<ChunkKey>,
    invalidated: BTreeSet<ChunkKey>,
}

enum ChunkStarts {
    Known(Vec<StructureKeys>),
    Unrecorded,
    ReadFailed,
}

#[derive(Clone, Copy)]
enum SavedStart {
    Pending,
    Found,
    Absent,
    Unrecorded,
    ReadFailed,
}

static SAVED_STARTS: LazyLock<Mutex<SavedStarts>> = LazyLock::new(Mutex::default);
static SAVED_START_IO: Semaphore = Semaphore::const_new(SAVED_START_CONCURRENCY);

pub(crate) fn invalidate_saved_starts(world: Uuid, x: i32, z: i32) {
    let key = (world, x, z);
    let mut cache = crate::lock(&SAVED_STARTS);
    cache.ready.remove(&key);
    cache.order.retain(|entry| *entry != key);
    if cache.pending.contains(&key) {
        cache.invalidated.insert(key);
    }
}

fn imported_starts(tags: &NbtCompound, x: i32, z: i32) -> Option<Vec<StructureKeys>> {
    let structures = tags
        .get_compound("structures")
        .or_else(|| tags.get_compound("Structures"))?;
    let starts = structures
        .get_compound("starts")
        .or_else(|| structures.get_compound("Starts"))?;
    Some(
        starts
            .child_tags
            .keys()
            .filter_map(|name| {
                let key = StructureKeys::from_name(name)?;
                let start = starts.get_compound(name)?;
                let registered = StructureKeys::from_name(start.get_string("id")?)?;
                (registered == key
                    && start.get_int("ChunkX") == Some(x)
                    && start.get_int("ChunkZ") == Some(z)
                    && start
                        .get_list("Children")
                        .is_some_and(|children| !children.is_empty()))
                .then_some(key)
            })
            .collect(),
    )
}

fn saved_start(
    world: &pumpkin_core::world::World,
    key: StructureKeys,
    x: i32,
    z: i32,
) -> SavedStart {
    let index = (world.uuid, x, z);
    let mut cache = crate::lock(&SAVED_STARTS);
    if let Some(result) = cache.ready.get(&index) {
        return match result {
            ChunkStarts::Known(starts) if starts.contains(&key) => SavedStart::Found,
            ChunkStarts::Known(_) => SavedStart::Absent,
            ChunkStarts::Unrecorded => SavedStart::Unrecorded,
            ChunkStarts::ReadFailed => {
                cache.ready.remove(&index);
                cache.order.retain(|key| *key != index);
                SavedStart::ReadFailed
            }
        };
    }
    if cache.pending.contains(&index) {
        return SavedStart::Pending;
    }
    let (Some(server), Some(world)) = (world.server.upgrade(), crate::content::shared(world))
    else {
        return SavedStart::ReadFailed;
    };
    let Ok(permit) = SAVED_START_IO.try_acquire() else {
        return SavedStart::Pending;
    };
    cache.pending.insert(index);
    drop(cache);
    server.spawn_task(async move {
        let _permit = permit;
        let starts = match world
            .level
            .read_chunk_snapshot(Vector2::new(x, z), |chunk, _| {
                imported_starts(&crate::lock(&chunk.preserved_tags), x, z)
            })
            .await
        {
            Ok(Some(Some(starts))) => ChunkStarts::Known(starts),
            Ok(Some(None) | None) => ChunkStarts::Unrecorded,
            Err(error) => {
                tracing::warn!(?error, x, z, "could not read saved structure starts");
                ChunkStarts::ReadFailed
            }
        };
        let mut cache = crate::lock(&SAVED_STARTS);
        cache.pending.remove(&index);
        if cache.invalidated.remove(&index) {
            return;
        }
        if cache.ready.len() == SAVED_START_LIMIT
            && let Some(old) = cache.order.pop_front()
        {
            cache.ready.remove(&old);
        }
        cache.order.push_back(index);
        cache.ready.insert(index, starts);
    });
    SavedStart::Pending
}

unsafe extern "C" fn structure_start(
    raw: WorldRef,
    placement: u32,
    target: Str,
    x: i32,
    z: i32,
    out: *mut Pos,
) -> i32 {
    if !valid_chunk(x, z) {
        return -1;
    }
    // SAFETY: the caller borrows the world, target and writable output.
    let (Some(world), Some(key), Some(out)) = (
        unsafe { crate::content::world(raw) },
        StructureKeys::from_name(unsafe { target.str() }),
        unsafe { out.as_mut() },
    ) else {
        return -1;
    };
    let generator = world.level.world_gen.load_full();
    let WorldGenerator::Noise(generator) = generator.as_ref() else {
        return -1;
    };
    let Some(set) = enabled_set(generator, placement) else {
        return -1;
    };
    if !set.structures.iter().any(|entry| entry.structure == key)
        || !generator.can_locate_structure(placement as usize, key)
    {
        return -1;
    }
    if let StructurePlacementType::ConcentricRings(rings) = &set.placement.placement_type {
        match generator
            .global_structure_cache
            .try_get_ring_chunks(generator.random_config.seed as i64, rings)
        {
            RingLayout::Pending => return 2,
            RingLayout::Failed => return -1,
            RingLayout::Ready(_) => {}
        }
    }
    match saved_start(world, key, x, z) {
        SavedStart::Pending => return 2,
        SavedStart::ReadFailed => return -1,
        SavedStart::Found => {}
        SavedStart::Unrecorded if structure_start_at(generator, set, x, z) == Some(key) => {}
        SavedStart::Absent | SavedStart::Unrecorded => return 0,
    }
    let pos = locate_pos(&set.placement, x, z);
    *out = Pos {
        x: pos.0.x,
        y: pos.0.y,
        z: pos.0.z,
    };
    1
}

unsafe extern "C" fn noise_biomes(
    raw: WorldRef,
    positions: *const Pos,
    count: usize,
    out: Sink,
) -> bool {
    if count > 256 || (count != 0 && positions.is_null()) {
        return false;
    }
    // SAFETY: the world is borrowed by the caller for this callback.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let generator = world.level.world_gen.load_full();
    let positions = if count == 0 {
        &[]
    } else {
        // SAFETY: the caller provides count readable positions.
        unsafe { std::slice::from_raw_parts(positions, count) }
    };
    // Avoid overflowing the generator's quart-to-block conversion.
    if positions
        .iter()
        .any(|p| [p.x, p.y, p.z].iter().any(|v| v.unsigned_abs() > 7_500_000))
    {
        return false;
    }
    match generator.as_ref() {
        WorldGenerator::Noise(generator) => {
            let mut sampler = MultiNoiseSampler::generate(&generator.base_router.multi_noise);
            for (index, pos) in positions.iter().enumerate() {
                let biome = generator
                    .biome_supplier
                    .biome(pos.x, pos.y, pos.z, &mut sampler);
                emit(&out, index as u64, biome.registry_id);
            }
        }
        WorldGenerator::Flat(generator) => {
            for index in 0..count {
                emit(&out, index as u64, &generator.biome);
            }
        }
        WorldGenerator::Custom(_) => return false,
    }
    true
}

#[cfg(test)]
mod registry_tests {
    use super::*;
    use pumpkin_data::dimension::Dimension;
    use pumpkin_util::world_seed::Seed;

    #[test]
    fn global_catalog_preserves_ids_and_dimension_eligibility() -> Result<(), &'static str> {
        let overworld = WorldGenerator::Noise(Box::new(VanillaGenerator::new_with_settings(
            Seed(42),
            Dimension::OVERWORLD,
            None,
        )));
        let nether = WorldGenerator::Noise(Box::new(VanillaGenerator::new_with_settings(
            Seed(42),
            Dimension::THE_NETHER,
            None,
        )));
        let (biomes, structures) = catalog_snapshot(
            [
                ("minecraft:overworld", &overworld),
                ("minecraft:the_nether", &nether),
            ],
            StructureKeys::all_names(),
        )
        .ok_or("registry snapshot unavailable")?;
        assert_eq!(biomes.len(), Biome::registry_size());
        assert_eq!(structures.len(), StructureKeys::all_names().len());
        assert!(biomes["minecraft:plains"].contains("minecraft:overworld"));
        assert_eq!(
            biomes["minecraft:nether_wastes"],
            BTreeSet::from(["minecraft:the_nether".into()])
        );
        assert!(biomes["minecraft:the_end"].is_empty());
        assert!(structures["minecraft:village_plains"].contains("minecraft:overworld"));
        assert!(!structures["minecraft:village_plains"].contains("minecraft:the_nether"));
        assert!(structures["minecraft:end_city"].is_empty());
        Ok(())
    }
}
