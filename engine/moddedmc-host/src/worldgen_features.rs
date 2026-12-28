//! Native decoration registrations are committed with their owning mod, then
//! frozen before worlds load. Generation callbacks have no live world handle.
use std::{
    ffi::c_void,
    sync::{Arc, Mutex},
};

use moddedmc_api::abi::{self, Pos, Reg, Str, code};
use pumpkin_data::structure_registry::full_id;
use pumpkin_util::math::vector3::Vector3;
use pumpkin_world::generation::{
    native_features::{self, Feature, Handler, Placement, Region, Source},
    structure::structures::jigsaw::{self, PiecePlacement, PoolAddition},
};

static PENDING: Mutex<Vec<Feature>> = Mutex::new(Vec::new());
static POOLS: Mutex<Vec<PoolAddition>> = Mutex::new(Vec::new());

pub static TABLE: abi::WorldgenFeaturesV1Generator = abi::WorldgenFeaturesV1Generator {
    base: abi::WorldgenFeaturesV1Terrain {
        base: abi::WorldgenFeaturesV1FilteredPools {
            base: abi::WorldgenFeaturesV1Pools {
                base: abi::WorldgenFeaturesV1 {
                    size: size_of::<abi::WorldgenFeaturesV1Generator>(),
                    register,
                    read,
                    replace,
                    surface_height,
                },
                ocean_floor_height,
                add_pool_template,
            },
            add_filtered_pool_template,
        },
        motion_blocking_height,
        biome_at,
    },
    noise_biome_at,
};

struct Callbacks {
    tag: u64,
    sources: abi::WorldgenSourcesFn,
    generate: abi::WorldgenGenerateFn,
}

impl Callbacks {
    const fn source(&self, source: Source) -> abi::WorldgenSource {
        abi::WorldgenSource {
            world_seed: source.world_seed,
            seed: source.seed,
            chunk_x: source.chunk_x,
            chunk_z: source.chunk_z,
            bottom_y: source.bottom_y,
            top_y: source.top_y,
            tag: self.tag,
        }
    }
}

impl Handler for Callbacks {
    fn sources(&self, source: Source) -> Vec<Vector3<i32>> {
        let mut out = Vec::new();
        self.sources_into(source, &mut out);
        out
    }

    fn sources_into(&self, source: Source, out: &mut Vec<Vector3<i32>>) {
        out.clear();
        let mut anchors = [Pos::default(); native_features::MAX_SOURCES];
        // SAFETY: the registered mod remains loaded and the output array is live.
        let count =
            unsafe { (self.sources)(self.source(source), anchors.as_mut_ptr(), anchors.len()) };
        if let Some(slice) = anchors.get(..count) {
            out.extend(slice.iter().copied().map(vector));
        }
    }

    fn generate(&self, region: &mut Region<'_>, placement: Placement) {
        let context = abi::WorldgenPlacement {
            source: self.source(placement.source),
            anchor: Pos {
                x: placement.anchor.x,
                y: placement.anchor.y,
                z: placement.anchor.z,
            },
            target_seed: placement.target_seed,
            chunk_x: placement.chunk_x,
            chunk_z: placement.chunk_z,
        };
        // SAFETY: region is exclusive, live for this synchronous callback, and
        // the mod library stays loaded for the process lifetime.
        unsafe { (self.generate)(std::ptr::from_mut(region).cast(), context) };
    }
}

const fn vector(pos: Pos) -> Vector3<i32> {
    Vector3::new(pos.x, pos.y, pos.z)
}

fn resource_id(id: &str) -> bool {
    id.len() <= 256
        && id.split_once(':').is_some_and(|(ns, path)| {
            !ns.is_empty()
                && !path.is_empty()
                && ns
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c))
                && path
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-/".contains(&c))
        })
}

pub unsafe fn identifiers(ptr: *const Str, len: usize) -> Option<Vec<String>> {
    // SAFETY: the slice is borrowed from the supplied registrar.
    unsafe { selectors(ptr, len, false) }
}

unsafe fn selectors(ptr: *const Str, len: usize, allow_tags: bool) -> Option<Vec<String>> {
    if len > 256 || (len != 0 && ptr.is_null()) {
        return None;
    }
    if len == 0 {
        return Some(Vec::new());
    }
    // SAFETY: registration caller supplies len readable strings.
    let entries = unsafe { std::slice::from_raw_parts(ptr, len) };
    let mut result = Vec::with_capacity(len);
    for entry in entries {
        // SAFETY: the strings are borrowed for the registration call.
        let id = unsafe { entry.str() };
        let resource = if allow_tags {
            id.strip_prefix('#').unwrap_or(id)
        } else {
            id
        };
        if !resource_id(resource) || result.iter().any(|value| value == id) {
            return None;
        }
        result.push(id.to_owned());
    }
    Some(result)
}

unsafe extern "C" fn register(reg: Reg, raw: *const abi::WorldgenFeatureDefinition) -> i32 {
    if crate::native::SERVER.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the definition and registration handle are live for the call.
    let Some(def) = (unsafe { raw.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the definition's identifier is borrowed for this registration call.
    let id = unsafe { def.id.str() };
    if id.len() > 256
        || !crate::valid_id(id)
        || def.flags & !3 != 0
        || usize::from(def.step) >= native_features::STEPS
        || def.radius > native_features::MAX_RADIUS
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar refers to the current mod's live staging context.
    let staging = unsafe { crate::native::staging(reg) };
    if staging.worldgen_features.iter().any(|f| f.id == id)
        || crate::lock(&PENDING).iter().any(|f| f.id == id)
    {
        return code::DUPLICATE_ID;
    }
    // SAFETY: both arrays are supplied by the caller for this registration.
    let (Some(dimensions), Some(biomes)) = (
        unsafe { identifiers(def.dimensions, def.dimension_count) },
        unsafe { selectors(def.biomes, def.biome_count, true) },
    ) else {
        return code::INVALID_DEFINITION;
    };
    staging.worldgen_features.push(Feature {
        id: id.to_owned(),
        step: def.step,
        order: def.order,
        radius: def.radius,
        dimensions,
        biomes,
        column_biome: def.flags & 1 != 0,
        below_base_surface: def.flags & 2 != 0,
        handler: Box::new(Callbacks {
            tag: def.tag,
            sources: def.sources,
            generate: def.generate,
        }),
    });
    code::OK
}

unsafe extern "C" fn add_pool_template(
    reg: Reg,
    pool: Str,
    template: Str,
    weight: u32,
    prefer_once: bool,
) -> i32 {
    stage_pool_template(reg, pool, template, weight, prefer_once, None)
}

unsafe extern "C" fn add_filtered_pool_template(
    reg: Reg,
    pool: Str,
    template: Str,
    weight: u32,
    prefer_once: bool,
    tag: u64,
    filter: abi::WorldgenPoolPlacement,
) -> i32 {
    let placement: PiecePlacement = Arc::new(move |origin| {
        let Vector3 { x, y, z } = origin.0;
        // SAFETY: the accepted mod remains loaded while world generation can invoke the filter.
        unsafe { filter(Pos { x, y, z }, tag) }
    });
    stage_pool_template(reg, pool, template, weight, prefer_once, Some(placement))
}

fn stage_pool_template(
    reg: Reg,
    pool: Str,
    template: Str,
    weight: u32,
    prefer_once: bool,
    placement: Option<PiecePlacement>,
) -> i32 {
    if crate::native::SERVER.get().is_some()
        || pool.len > 256
        || template.len > 256
        || !(1..=150).contains(&weight)
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration and resource identifiers are borrowed for this call.
    let (staging, pool, template) =
        unsafe { (crate::native::staging(reg), pool.str(), template.str()) };
    if !resource_id(pool) || !resource_id(template) {
        return code::INVALID_DEFINITION;
    }
    let duplicate =
        |existing: &PoolAddition| existing.pool == pool && existing.template == template;
    if staging.worldgen_pools.iter().any(duplicate) || crate::lock(&POOLS).iter().any(duplicate) {
        return code::DUPLICATE_ID;
    }
    staging.worldgen_pools.push(PoolAddition {
        pool: pool.to_owned(),
        template: template.to_owned(),
        weight,
        prefer_once,
        placement,
    });
    code::OK
}

pub fn commit(features: Vec<Feature>, pools: Vec<PoolAddition>) {
    crate::lock(&PENDING).extend(features);
    crate::lock(&POOLS).extend(pools);
}

pub fn install() {
    let pools = std::mem::take(&mut *crate::lock(&POOLS));
    if let Err(error) = jigsaw::install_pool_additions(pools) {
        tracing::error!("moddedmc: could not install native jigsaw pool additions: {error}");
    }
    let features = std::mem::take(&mut *crate::lock(&PENDING));
    if let Err(error) = native_features::install(features) {
        tracing::error!("moddedmc: could not install native worldgen features: {error}");
    }
}

unsafe extern "C" fn read(raw: *mut c_void, pos: Pos) -> u32 {
    // SAFETY: caller borrows the region supplied to its generation callback.
    unsafe { raw.cast::<Region<'_>>().as_ref() }
        .and_then(|region| region.read(vector(pos)))
        .map_or(abi::UNLOADED_STATE, pumpkin_data::BlockStateId::as_u32)
}

unsafe extern "C" fn replace(raw: *mut c_void, pos: Pos, expected: u32, next: u32) -> bool {
    // SAFETY: region is an exclusive synchronous generation borrow.
    unsafe { raw.cast::<Region<'_>>().as_mut() }
        .is_some_and(|region| region.replace(vector(pos), expected, next))
}

unsafe extern "C" fn motion_blocking_height(raw: *mut c_void, x: i32, z: i32) -> i32 {
    // SAFETY: the region is borrowed during the synchronous callback.
    unsafe { raw.cast::<Region<'_>>().as_ref() }
        .and_then(|region| region.motion_blocking_height(x, z))
        .unwrap_or(i32::MIN)
}

#[inline]
unsafe fn emit_full_id(id: &str, out: &abi::Sink) {
    const PREFIX: &[u8] = b"minecraft:";
    if id.contains(':') {
        // SAFETY: the sink copies the identifier synchronously.
        unsafe { (out.put)(out.ctx, 0, Str::from(id)) };
        return;
    }
    let total = PREFIX.len() + id.len();
    if total <= 160 {
        let mut buf = [0u8; 160];
        buf[..PREFIX.len()].copy_from_slice(PREFIX);
        buf[PREFIX.len()..total].copy_from_slice(id.as_bytes());
        // SAFETY: both `PREFIX` and `id` are valid UTF-8, and the sink copies synchronously.
        unsafe { (out.put)(out.ctx, 0, Str::new(&buf[..total])) };
    } else {
        let name = full_id(id);
        // SAFETY: the sink copies the identifier synchronously.
        unsafe { (out.put)(out.ctx, 0, Str::from(name.as_str())) };
    }
}

unsafe extern "C" fn biome_at(raw: *mut c_void, pos: Pos, out: abi::Sink) -> bool {
    // SAFETY: the region and sink are borrowed during the synchronous callback.
    let Some(biome) = (unsafe { raw.cast::<Region<'_>>().as_ref() })
        .and_then(|region| region.biome_at(Vector3::new(pos.x, pos.y, pos.z)))
    else {
        return false;
    };
    // SAFETY: the sink copies the biome name synchronously.
    unsafe { emit_full_id(biome.registry_id, &out) };
    true
}

unsafe extern "C" fn noise_biome_at(raw: *mut c_void, pos: Pos, out: abi::Sink) -> bool {
    // SAFETY: the region and sink are borrowed during the synchronous callback.
    let Some(biome) = (unsafe { raw.cast::<Region<'_>>().as_mut() })
        .and_then(|region| region.noise_biome_at(Vector3::new(pos.x, pos.y, pos.z)))
    else {
        return false;
    };
    // SAFETY: the sink copies the biome name synchronously.
    unsafe { emit_full_id(biome.registry_id, &out) };
    true
}

unsafe extern "C" fn ocean_floor_height(raw: *mut c_void, x: i32, z: i32) -> i32 {
    // SAFETY: the generation region is borrowed for the duration of the callback.
    unsafe { raw.cast::<Region<'_>>().as_ref() }
        .and_then(|region| region.ocean_floor_height(x, z))
        .unwrap_or(i32::MIN)
}

unsafe extern "C" fn surface_height(raw: *mut c_void, x: i32, z: i32) -> i32 {
    // SAFETY: caller borrows the region supplied to its generation callback.
    unsafe { raw.cast::<Region<'_>>().as_ref() }
        .and_then(|region| region.surface_height(x, z))
        .unwrap_or(i32::MIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORLD_SEED: u64 = 918_272_645;
    const TAG: u64 = 97;

    unsafe extern "C" fn normal_sources(
        source: abi::WorldgenSource,
        out: *mut Pos,
        capacity: usize,
    ) -> usize {
        if source.world_seed != WORLD_SEED
            || source.tag != TAG
            || source.bottom_y != -64
            || source.top_y != 320
        {
            return 0;
        }
        let anchors: &[Pos] = match (source.seed, source.chunk_x, source.chunk_z) {
            (41, -3, 5) => &[
                Pos {
                    x: -47,
                    y: 70,
                    z: 82,
                },
                Pos {
                    x: -34,
                    y: 73,
                    z: 94,
                },
            ],
            (42, -2, 5) => &[Pos {
                x: -31,
                y: 80,
                z: 84,
            }],
            _ => &[],
        };
        if anchors.is_empty() || anchors.len() > capacity {
            return 0;
        }
        // SAFETY: Callbacks supplies a live output array with at least this capacity.
        unsafe { std::ptr::copy_nonoverlapping(anchors.as_ptr(), out, anchors.len()) };
        anchors.len()
    }

    unsafe extern "C" fn unused_generate(_: *mut c_void, _: abi::WorldgenPlacement) {}

    #[test]
    fn worldgen_source_buffer_reuse_preserves_normal_anchor_order_and_context() {
        let callbacks = Callbacks {
            tag: TAG,
            sources: normal_sources,
            generate: unused_generate,
        };
        let source = |seed, chunk_x, chunk_z| Source {
            world_seed: WORLD_SEED,
            seed,
            chunk_x,
            chunk_z,
            bottom_y: -64,
            top_y: 320,
        };
        let cases = [
            (
                source(41, -3, 5),
                vec![Vector3::new(-47, 70, 82), Vector3::new(-34, 73, 94)],
            ),
            (source(42, -2, 5), vec![Vector3::new(-31, 80, 84)]),
            (source(43, -2, 6), vec![]),
        ];
        let mut reused = Vec::with_capacity(4);
        let allocation = reused.as_ptr();
        let capacity = reused.capacity();
        for (source, expected) in cases {
            let forwarded = callbacks.source(source);
            assert_eq!(forwarded.world_seed, source.world_seed);
            assert_eq!(forwarded.seed, source.seed);
            assert_eq!(forwarded.chunk_x, source.chunk_x);
            assert_eq!(forwarded.chunk_z, source.chunk_z);
            assert_eq!(forwarded.bottom_y, source.bottom_y);
            assert_eq!(forwarded.top_y, source.top_y);
            assert_eq!(forwarded.tag, TAG);

            callbacks.sources_into(source, &mut reused);
            assert_eq!(reused, expected);
            assert_eq!(callbacks.sources(source), expected);
            assert_eq!(reused.as_ptr(), allocation);
            assert_eq!(reused.capacity(), capacity);
        }
    }
}
