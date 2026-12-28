use std::{ffi::c_void, sync::Mutex};

use moddedmc_api::abi::{self, Pos, Reg, Str, code};
use pumpkin_util::{
    math::{block_box::BlockBox, position::BlockPos, vector3::Vector3},
    random::RandomImpl,
};
use pumpkin_world::generation::structure::native::{
    self, Context, FloorPlan, Handler, Pieces, Region,
};

pub static TERRAIN: abi::WorldgenStructureTerrainV1Solid = abi::WorldgenStructureTerrainV1Solid {
    base: abi::WorldgenStructureTerrainV1 {
        size: size_of::<abi::WorldgenStructureTerrainV1Solid>(),
        sample,
        ocean_floor,
        floor,
        align_floor,
    },
    solid,
};

unsafe extern "C" fn solid(raw: *mut c_void, pos: Pos) -> i32 {
    // SAFETY: this bounded read borrows the same active piece as sample.
    unsafe { raw.cast::<Region<'_>>().as_ref() }
        .and_then(|region| region.terrain(vector(pos)))
        .map_or(-1, |id| i32::from(id.to_state().is_solid()))
}

unsafe extern "C" fn sample(
    raw: *mut c_void,
    pos: Pos,
    out: *mut abi::StructureTerrainCell,
) -> bool {
    // SAFETY: the caller lends the active region and writable output during the query.
    let Some((region, cell)) = (unsafe { raw.cast::<Region<'_>>().as_ref().zip(out.as_mut()) })
    else {
        return false;
    };
    let Some(id) = region.terrain(vector(pos)) else {
        return false;
    };
    *cell = terrain_cell(id);
    true
}

fn terrain_cell(id: pumpkin_data::BlockStateId) -> abi::StructureTerrainCell {
    use pumpkin_data::fluid::Fluid;
    let state = id.to_state();
    let (fluid, _) = Fluid::fluid_state_of(id);
    abi::StructureTerrainCell {
        state: id.as_u32(),
        air: state.is_air(),
        replaceable: state.replaceable(),
        water: fluid.matches_type(&Fluid::WATER),
        lava: fluid.matches_type(&Fluid::LAVA),
    }
}

unsafe extern "C" fn ocean_floor(raw: *mut c_void, x: i32, z: i32) -> i32 {
    // SAFETY: this callback borrows the active placement region.
    unsafe { raw.cast::<Region<'_>>().as_ref() }
        .and_then(|region| region.ocean_floor(x, z))
        .unwrap_or(i32::MIN)
}

unsafe extern "C" fn floor(raw: *mut c_void) -> i32 {
    // SAFETY: this callback borrows the active placement region.
    unsafe { raw.cast::<Region<'_>>().as_ref() }
        .and_then(Region::floor)
        .unwrap_or(i32::MIN)
}

unsafe extern "C" fn align_floor(raw: *mut c_void, y: i32) -> bool {
    // SAFETY: the placement callback owns the region exclusively.
    unsafe { raw.cast::<Region<'_>>().as_mut() }.is_some_and(|region| region.align_floor(y))
}

pub static TABLE: abi::WorldgenProceduralStructuresV2 = abi::WorldgenProceduralStructuresV2 {
    base: abi::WorldgenProceduralStructuresV1BiomeSections {
        base: abi::WorldgenProceduralStructuresV1 {
            size: size_of::<abi::WorldgenProceduralStructuresV2>(),
            register,
            start_biome,
            start_ocean_floor,
            start_next_int,
            add_piece,
            read,
            replace,
            has_fluid,
            next_int,
        },
        fill_biome_sections,
    },
    replace_with_block_entity,
    next_i64,
};

unsafe extern "C" fn replace_with_block_entity(
    raw: *mut c_void,
    pos: Pos,
    expected: u32,
    next: u32,
    payload: Str,
) -> bool {
    // SAFETY: the engine lends the region exclusively to this piece callback.
    let Some(region) = (unsafe { raw.cast::<Region<'_>>().as_mut() }) else {
        return false;
    };
    // SAFETY: the caller borrows the payload throughout this call.
    let Some(data) = (unsafe { crate::worldgen_block_entities::read_payload(payload) }) else {
        return false;
    };
    region.replace_with_block_entity(vector(pos), expected, next, data)
}

unsafe extern "C" fn next_i64(raw: *mut c_void) -> i64 {
    // SAFETY: the engine lends the placement region for this synchronous call.
    unsafe { raw.cast::<Region<'_>>().as_mut() }.map_or(0, Region::next_i64)
}

unsafe extern "C" fn fill_biome_sections(
    raw: *mut c_void,
    min_y: i32,
    max_y: i32,
    biome: Str,
) -> bool {
    // SAFETY: the engine lends the placement region and the mod borrows the registered name.
    let (Some(region), name) = (unsafe { (raw.cast::<Region<'_>>().as_mut(), biome.str()) }) else {
        return false;
    };
    pumpkin_data::chunk::Biome::from_name(name.strip_prefix("minecraft:").unwrap_or(name))
        .is_some_and(|biome| region.fill_biome_sections(min_y, max_y, biome))
}

pub static PREPARED: abi::WorldgenPreparedFloorsV1 = abi::WorldgenPreparedFloorsV1 {
    size: size_of::<abi::WorldgenPreparedFloorsV1>(),
    register: register_prepared,
    add_piece: add_prepared_piece,
    sample: sample_prepared,
    ocean_floor: ocean_floor_prepared,
    next_int: next_int_prepared,
    register_raw_terrain,
    add_piece_after_raw,
};

unsafe extern "C" fn register_prepared(
    reg: Reg,
    id: Str,
    tag: u64,
    find: abi::FindProceduralStructureFn,
    place: abi::PlaceProceduralStructureFn,
    prepare: abi::PrepareProceduralFloorFn,
) -> i32 {
    // SAFETY: identical staged registration and borrowing contract as the original table.
    unsafe {
        register_inner(
            reg,
            id,
            Callback {
                tag,
                find,
                place,
                prepare: Some(prepare),
                raw_terrain: false,
            },
        )
    }
}

unsafe extern "C" fn register_raw_terrain(
    reg: Reg,
    id: Str,
    tag: u64,
    find: abi::FindProceduralStructureFn,
    place: abi::PlaceProceduralStructureFn,
) -> i32 {
    // SAFETY: identical startup stage ownership and string lifetimes as regular registration.
    unsafe {
        register_inner(
            reg,
            id,
            Callback {
                tag,
                find,
                place,
                prepare: None,
                raw_terrain: true,
            },
        )
    }
}

unsafe extern "C" fn add_piece_after_raw(
    raw: *mut c_void,
    min: Pos,
    max: Pos,
    bottom: i32,
    top: i32,
    revision: u16,
    payload: Str,
    producer: Str,
) -> bool {
    if payload.len > 4096
        || (payload.len != 0 && payload.ptr.is_null())
        || !(1..=256).contains(&producer.len)
        || producer.ptr.is_null()
    {
        return false;
    }
    // SAFETY: the start and both byte ranges stay live during this call.
    let (Some(start), name, payload) = (unsafe {
        (
            raw.cast::<Start<'_, '_, '_>>().as_mut(),
            producer.str(),
            payload.bytes(),
        )
    }) else {
        return false;
    };
    let Some(key) = pumpkin_data::structures::StructureKeys::from_name(name) else {
        return false;
    };
    start.pieces.add_prepared_after_raw(
        BlockBox::new(min.x, min.y, min.z, max.x, max.y, max.z),
        [bottom, top],
        revision,
        payload,
        key,
    )
}

unsafe extern "C" fn add_prepared_piece(
    raw: *mut c_void,
    min: Pos,
    max: Pos,
    bottom: i32,
    top: i32,
    revision: u16,
    payload: Str,
) -> bool {
    if payload.len > 4096 || (payload.len != 0 && payload.ptr.is_null()) {
        return false;
    }
    // SAFETY: raw borrows the start context, and these payload bytes live through the copy.
    let Some((start, bytes)) = (unsafe {
        raw.cast::<Start<'_, '_, '_>>()
            .as_mut()
            .map(|s| (s, payload.bytes()))
    }) else {
        return false;
    };
    start.pieces.add_prepared(
        BlockBox::new(min.x, min.y, min.z, max.x, max.y, max.z),
        [bottom, top],
        revision,
        bytes,
    )
}

unsafe extern "C" fn sample_prepared(
    raw: *mut c_void,
    pos: Pos,
    out: *mut abi::StructureTerrainCell,
) -> bool {
    // SAFETY: the callback provides a live read-only plan and writable output.
    let Some((plan, out)) = (unsafe { raw.cast::<FloorPlan<'_>>().as_ref().zip(out.as_mut()) })
    else {
        return false;
    };
    let Some(id) = plan.terrain(vector(pos)) else {
        return false;
    };
    *out = terrain_cell(id);
    true
}

unsafe extern "C" fn ocean_floor_prepared(raw: *mut c_void, x: i32, z: i32) -> i32 {
    // SAFETY: this call borrows the active immutable terrain view.
    unsafe { raw.cast::<FloorPlan<'_>>().as_ref() }
        .and_then(|plan| plan.ocean_floor(x, z))
        .unwrap_or(i32::MIN)
}

unsafe extern "C" fn next_int_prepared(raw: *mut c_void, exclusive: i32) -> i32 {
    // SAFETY: the active callback owns the random stream.
    unsafe { raw.cast::<FloorPlan<'_>>().as_mut() }
        .and_then(|plan| plan.next_int(exclusive))
        .unwrap_or(-1)
}

static PENDING: Mutex<native::Registry> = Mutex::new(native::Registry::new());

struct Callback {
    tag: u64,
    find: abi::FindProceduralStructureFn,
    place: abi::PlaceProceduralStructureFn,
    prepare: Option<abi::PrepareProceduralFloorFn>,
    raw_terrain: bool,
}

struct Start<'a, 'generator, 'noise> {
    context: &'a mut Context<'generator, 'noise>,
    pieces: &'a mut Pieces,
}

impl Handler for Callback {
    fn prepares_floors(&self) -> bool {
        self.prepare.is_some()
    }

    fn raw_terrain_producer(&self) -> bool {
        self.raw_terrain
    }

    fn prepare_floor(&self, plan: &mut FloorPlan<'_>, payload: &[u8]) -> Option<i32> {
        let prepare = self.prepare?;
        let args = abi::ProceduralFloorContext {
            seed: plan.seed.cast_unsigned(),
            bounds: positions(plan.bounds),
            tag: self.tag,
            payload: Str::new(payload),
        };
        // SAFETY: plan and payload remain live through the synchronous callback.
        let floor = unsafe { prepare(std::ptr::from_mut(plan).cast(), args) };
        (floor != i32::MIN).then_some(floor)
    }

    fn start(&self, context: &mut Context<'_, '_>, pieces: &mut Pieces) -> Option<BlockPos> {
        let g = &context.generation;
        let args = abi::ProceduralStructureStart {
            seed: g.seed.cast_unsigned(),
            chunk_x: g.chunk_x,
            chunk_z: g.chunk_z,
            bottom_y: g.min_y,
            top_y: g.min_y + i32::from(g.height),
            sea_level: g.sea_level,
            tag: self.tag,
        };
        let mut output = Pos { x: 0, y: 0, z: 0 };
        let mut borrowed = Start { context, pieces };
        // SAFETY: the context and output stay live throughout the callback.
        unsafe {
            (self.find)(
                std::ptr::from_mut(&mut borrowed).cast(),
                args,
                &raw mut output,
            )
        }
        .then(|| BlockPos(vector(output)))
    }

    fn place(&self, region: &mut Region<'_>, payload: &[u8]) {
        let args = abi::ProceduralStructurePiece {
            seed: region.seed.cast_unsigned(),
            bounds: positions(region.bounds),
            chunk_bounds: positions(region.chunk_box),
            tag: self.tag,
            payload: Str::new(payload),
        };
        // SAFETY: the region and payload stay live throughout the callback.
        unsafe { (self.place)(std::ptr::from_mut(region).cast(), args) }
    }
}

pub fn commit(structures: native::Registry) {
    crate::lock(&PENDING).extend(structures);
}

pub fn install() {
    let structures = std::mem::take(&mut *crate::lock(&PENDING));
    if let Err(error) = native::install(structures) {
        tracing::error!("moddedmc: could not install procedural structure handlers: {error}");
    }
}

unsafe extern "C" fn register(
    reg: Reg,
    id: Str,
    tag: u64,
    find: abi::FindProceduralStructureFn,
    place: abi::PlaceProceduralStructureFn,
) -> i32 {
    // SAFETY: called with a live staged registry and borrowed definition.
    unsafe {
        register_inner(
            reg,
            id,
            Callback {
                tag,
                find,
                place,
                prepare: None,
                raw_terrain: false,
            },
        )
    }
}

unsafe fn register_inner(reg: Reg, id: Str, callback: Callback) -> i32 {
    if crate::native::SERVER.get().is_some() || id.len > 256 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: staging and ID are borrowed from a live registration.
    let (staging, id) = unsafe { (crate::native::staging(reg), id.str()) };
    if !crate::valid_id(id)
        || !id.split_once(':').is_some_and(|(ns, _)| {
            ns != "minecraft"
                && crate::module(staging.mod_idx).is_some_and(|module| module.id == ns)
        })
    {
        return code::INVALID_DEFINITION;
    }
    if staging.procedural_structures.contains_key(id) || crate::lock(&PENDING).contains_key(id) {
        return code::DUPLICATE_ID;
    }
    staging
        .procedural_structures
        .insert(id.to_owned(), Box::new(callback));
    code::OK
}

const fn vector(pos: Pos) -> Vector3<i32> {
    Vector3::new(pos.x, pos.y, pos.z)
}

fn positions(bounds: BlockBox) -> [Pos; 2] {
    [bounds.min, bounds.max].map(|p| Pos {
        x: p.x,
        y: p.y,
        z: p.z,
    })
}

const BIOME_L1_SLOTS: usize = 4096;
const BIOME_L2_SHARDS: usize = 64;
const BIOME_L2_SLOTS_PER_SHARD: usize = 1024;

#[derive(Clone, Copy)]
struct BiomeCacheEntry {
    seed: i64,
    dim_tag: u64,
    quart: [i32; 3],
    biome: &'static str,
    valid: bool,
}

impl BiomeCacheEntry {
    const EMPTY: Self = Self {
        seed: 0,
        dim_tag: 0,
        quart: [0; 3],
        biome: "",
        valid: false,
    };

    #[inline]
    const fn matches(&self, seed: i64, dim_tag: u64, quart: [i32; 3]) -> bool {
        self.valid
            && self.seed == seed
            && self.dim_tag == dim_tag
            && self.quart[0] == quart[0]
            && self.quart[1] == quart[1]
            && self.quart[2] == quart[2]
    }
}

thread_local! {
    static START_BIOME_CACHE: std::cell::RefCell<Box<[BiomeCacheEntry]>> =
        std::cell::RefCell::new(vec![BiomeCacheEntry::EMPTY; BIOME_L1_SLOTS].into_boxed_slice());
}

type BiomeL2Shard = std::sync::RwLock<Box<[BiomeCacheEntry]>>;

fn shared_biome_cache() -> &'static [BiomeL2Shard; BIOME_L2_SHARDS] {
    static SHARED: std::sync::OnceLock<Box<[BiomeL2Shard; BIOME_L2_SHARDS]>> =
        std::sync::OnceLock::new();
    SHARED.get_or_init(|| {
        Box::new(std::array::from_fn(|_| {
            std::sync::RwLock::new(
                vec![BiomeCacheEntry::EMPTY; BIOME_L2_SLOTS_PER_SHARD].into_boxed_slice(),
            )
        }))
    })
}

#[inline]
const fn biome_cache_hash(seed: i64, dim_tag: u64, quart: [i32; 3]) -> usize {
    let mut h = (seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ dim_tag;
    h = h.wrapping_mul(0x517C_C1B7_2722_0A95) ^ (quart[0] as u32 as u64);
    h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (quart[1] as u32 as u64);
    h = h.wrapping_mul(0x517C_C1B7_2722_0A95) ^ (quart[2] as u32 as u64);
    (h ^ (h >> 32)) as usize
}

unsafe extern "C" fn start_biome(raw: *mut c_void, pos: Pos) -> Str {
    // SAFETY: this call borrows the start context.
    let Some(start) = (unsafe { raw.cast::<Start<'_, '_, '_>>().as_mut() }) else {
        return Str::EMPTY;
    };
    let quart = [pos.x, pos.y, pos.z];
    let generation = &start.context.generation;
    let seed = generation.seed;
    let dim_tag = ((generation.min_y as u32 as u64) << 32)
        | ((u64::from(generation.height)) << 16)
        | ((generation.sea_level as u16) as u64);
    let hash = biome_cache_hash(seed, dim_tag, quart);
    let l1_slot = hash & (BIOME_L1_SLOTS - 1);
    let cached = START_BIOME_CACHE.with(|cell| {
        let entry = cell.borrow()[l1_slot];
        entry.matches(seed, dim_tag, quart).then_some(entry.biome)
    });
    if let Some(biome) = cached {
        return if biome.is_empty() {
            Str::EMPTY
        } else {
            Str::from(biome)
        };
    }

    let l2_shard = (hash >> 12) & (BIOME_L2_SHARDS - 1);
    let l2_slot = hash & (BIOME_L2_SLOTS_PER_SHARD - 1);
    let shared = &shared_biome_cache()[l2_shard];
    let l2_hit = shared.try_read().ok().and_then(|guard| {
        let entry = guard[l2_slot];
        entry.matches(seed, dim_tag, quart).then_some(entry.biome)
    });
    if let Some(biome) = l2_hit {
        START_BIOME_CACHE.with(|cell| {
            cell.borrow_mut()[l1_slot] = BiomeCacheEntry {
                seed,
                dim_tag,
                quart,
                biome,
                valid: true,
            };
        });
        return if biome.is_empty() {
            Str::EMPTY
        } else {
            Str::from(biome)
        };
    }

    let biome_id = start
        .context
        .biome_at(quart)
        .map_or("", |biome| biome.registry_id);
    let entry = BiomeCacheEntry {
        seed,
        dim_tag,
        quart,
        biome: biome_id,
        valid: true,
    };
    START_BIOME_CACHE.with(|cell| {
        cell.borrow_mut()[l1_slot] = entry;
    });
    if let Ok(mut guard) = shared.try_write() {
        guard[l2_slot] = entry;
    }
    if biome_id.is_empty() {
        Str::EMPTY
    } else {
        Str::from(biome_id)
    }
}

unsafe extern "C" fn start_ocean_floor(raw: *mut c_void, x: i32, z: i32) -> i32 {
    const MAX_SAMPLE_RADIUS: u32 = 128;
    // SAFETY: this call borrows the start context.
    let Some(start) = (unsafe { raw.cast::<Start<'_, '_, '_>>().as_mut() }) else {
        return i32::MIN;
    };
    let generation = &mut start.context.generation;
    if x.abs_diff(generation.chunk_x << 4) > MAX_SAMPLE_RADIUS
        || z.abs_diff(generation.chunk_z << 4) > MAX_SAMPLE_RADIUS
    {
        return i32::MIN;
    }
    generation
        .height_sampler
        .as_deref_mut()
        .map_or(i32::MIN, |sampler| {
            sampler.estimate_ocean_floor_height(x, z)
        })
}

unsafe extern "C" fn start_next_int(raw: *mut c_void, exclusive: i32) -> i32 {
    if exclusive <= 0 {
        return -1;
    }
    // SAFETY: this call borrows the start context.
    unsafe { raw.cast::<Start<'_, '_, '_>>().as_mut() }.map_or(-1, |start| {
        start.context.generation.random.next_bounded_i32(exclusive)
    })
}

unsafe extern "C" fn add_piece(raw: *mut c_void, min: Pos, max: Pos, payload: Str) -> bool {
    if payload.len > 4096 || (payload.len != 0 && payload.ptr.is_null()) {
        return false;
    }
    // SAFETY: the engine lends the start context for this callback.
    let Some(start) = (unsafe { raw.cast::<Start<'_, '_, '_>>().as_mut() }) else {
        return false;
    };
    let bounds = BlockBox::new(min.x, min.y, min.z, max.x, max.y, max.z);
    // SAFETY: the caller supplies payload bytes valid through this copying call.
    let payload = unsafe { payload.bytes() };
    start.pieces.add(bounds, payload)
}

unsafe extern "C" fn read(raw: *mut c_void, pos: Pos) -> u32 {
    // SAFETY: this call borrows the placement region.
    unsafe { raw.cast::<Region<'_>>().as_ref() }
        .and_then(|region| region.read(vector(pos)))
        .map_or(abi::UNLOADED_STATE, pumpkin_data::BlockStateId::as_u32)
}

unsafe extern "C" fn replace(raw: *mut c_void, pos: Pos, expected: u32, next: u32) -> bool {
    // SAFETY: this call borrows the placement region.
    unsafe { raw.cast::<Region<'_>>().as_mut() }
        .is_some_and(|region| region.replace(vector(pos), expected, next))
}

unsafe extern "C" fn has_fluid(raw: *mut c_void, pos: Pos) -> bool {
    // SAFETY: this call borrows the placement region.
    unsafe { raw.cast::<Region<'_>>().as_ref() }.is_some_and(|region| region.has_fluid(vector(pos)))
}

unsafe extern "C" fn next_int(raw: *mut c_void, exclusive: i32) -> i32 {
    // SAFETY: this call borrows the placement region.
    unsafe { raw.cast::<Region<'_>>().as_mut() }
        .and_then(|region| region.next_int(exclusive))
        .unwrap_or(-1)
}
