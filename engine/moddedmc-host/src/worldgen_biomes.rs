//! Freeze native biome registrations before the server creates its worlds.

use std::{ffi::c_void, sync::Mutex};

use moddedmc_api::abi::{self, Pos, Reg, Str, code};
use pumpkin_data::{BlockStateId, chunk::TargetPoint};
use pumpkin_world::generation::native_biomes::{
    self, Handler, Sample, Selector, SurfaceHandler, SurfaceRule, SurfaceSample,
};

use crate::worldgen_features::identifiers;

static SELECTORS: Mutex<Vec<Selector>> = Mutex::new(Vec::new());
static SURFACES: Mutex<Vec<SurfaceRule>> = Mutex::new(Vec::new());

pub static TABLE: abi::WorldgenBiomesV1 = abi::WorldgenBiomesV1 {
    size: size_of::<abi::WorldgenBiomesV1>(),
    register_selector,
    register_surface,
    sample_climate,
};

struct BiomeCallback {
    tag: u64,
    select: unsafe extern "C" fn(*mut c_void, abi::WorldgenBiomeQuery) -> u32,
}

impl Handler for BiomeCallback {
    fn select(&self, sample: &mut Sample<'_, '_>) -> Option<usize> {
        let [x, y, z] = sample.quart;
        let query = abi::WorldgenBiomeQuery {
            seed: sample.seed,
            dimension: Str::new(sample.dimension.as_bytes()),
            quart: Pos { x, y, z },
            climate: climate(sample.climate),
            original_biome: Str::new(sample.original.registry_id.as_bytes()),
            tag: self.tag,
        };
        // SAFETY: the sampler and strings are live for this synchronous call.
        let candidate = unsafe { (self.select)(std::ptr::from_mut(sample).cast(), query) };
        (candidate != abi::NO_BIOME_CANDIDATE).then_some(candidate as usize)
    }
}

struct SurfaceCallback {
    tag: u64,
    replace: unsafe extern "C" fn(abi::WorldgenSurfaceQuery) -> u32,
}

impl SurfaceHandler for SurfaceCallback {
    fn replace(&self, sample: SurfaceSample) -> Option<BlockStateId> {
        let [x, y, z] = sample.position;
        let query = abi::WorldgenSurfaceQuery {
            seed: sample.seed,
            dimension: Str::new(sample.dimension.as_bytes()),
            biome: Str::new(sample.biome.registry_id.as_bytes()),
            position: Pos { x, y, z },
            original_state: sample.original.as_u32(),
            minimum_y: sample.minimum_y,
            maximum_y_exclusive: sample.maximum_y_exclusive,
            sea_level: sample.sea_level,
            stone_depth_above: sample.stone_depth_above,
            stone_depth_below: sample.stone_depth_below,
            surface_depth: sample.surface_depth,
            fluid_height: sample.fluid_height.unwrap_or(i32::MIN),
            preliminary_surface: sample.preliminary_surface,
            tag: self.tag,
        };
        // SAFETY: the registered mod and borrowed query strings are live.
        BlockStateId::from_runtime_id(unsafe { (self.replace)(query) })
    }
}

const fn climate(point: TargetPoint) -> abi::WorldgenClimate {
    abi::WorldgenClimate {
        temperature: point.temperature,
        humidity: point.humidity,
        continentalness: point.continentalness,
        erosion: point.erosion,
        depth: point.depth,
        weirdness: point.weirdness,
    }
}

unsafe extern "C" fn sample_climate(
    raw: *mut c_void,
    pos: Pos,
    out: *mut abi::WorldgenClimate,
) -> bool {
    // SAFETY: the synchronous mod callback supplies the live exclusive sample and writable out pointer.
    let (Some(sample), Some(out)) =
        (unsafe { (raw.cast::<Sample<'_, '_>>().as_mut(), out.as_mut()) })
    else {
        return false;
    };
    let Some(point) = sample.climate_at([pos.x, pos.y, pos.z]) else {
        return false;
    };
    *out = climate(point);
    true
}

unsafe extern "C" fn register_selector(reg: Reg, raw: *const abi::WorldgenBiomeSelector) -> i32 {
    // SAFETY: the definition and its strings are borrowed from the registration call.
    let Some(def) = (unsafe { raw.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the definition borrows its identifier for registration.
    let id = unsafe { def.id.str() };
    if crate::native::SERVER.get().is_some() || id.len() > 256 || !crate::valid_id(id) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: borrowed arrays have the declared lengths and the registration is live.
    let (Some(dimensions), Some(candidates)) = (unsafe {
        (
            identifiers(def.dimensions, def.dimension_count),
            identifiers(def.candidates, def.candidate_count),
        )
    }) else {
        return code::INVALID_DEFINITION;
    };
    if candidates.is_empty() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: reg is the live registration for this mod.
    let staged = &mut unsafe { crate::native::staging(reg) }.worldgen_biome_selectors;
    if staged.iter().any(|entry| entry.id == id)
        || crate::lock(&SELECTORS).iter().any(|entry| entry.id == id)
    {
        return code::DUPLICATE_ID;
    }
    staged.push(Selector::new(
        id.to_owned(),
        dimensions,
        candidates,
        Box::new(BiomeCallback {
            tag: def.tag,
            select: def.select,
        }),
    ));
    code::OK
}

unsafe extern "C" fn register_surface(reg: Reg, raw: *const abi::WorldgenSurfaceRule) -> i32 {
    // SAFETY: the definition and its strings are borrowed from the registration call.
    let Some(def) = (unsafe { raw.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the definition borrows its identifier for registration.
    let id = unsafe { def.id.str() };
    if crate::native::SERVER.get().is_some() || id.len() > 256 || !crate::valid_id(id) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: borrowed arrays have the declared lengths and the registration is live.
    let (Some(dimensions), Some(biomes)) = (unsafe {
        (
            identifiers(def.dimensions, def.dimension_count),
            identifiers(def.biomes, def.biome_count),
        )
    }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: reg is the live registration for this mod.
    let staged = &mut unsafe { crate::native::staging(reg) }.worldgen_surface_rules;
    if staged.iter().any(|entry| entry.id == id)
        || crate::lock(&SURFACES).iter().any(|entry| entry.id == id)
    {
        return code::DUPLICATE_ID;
    }
    staged.push(SurfaceRule {
        id: id.to_owned(),
        dimensions,
        biomes,
        handler: Box::new(SurfaceCallback {
            tag: def.tag,
            replace: def.replace,
        }),
    });
    code::OK
}

pub fn commit(selectors: Vec<Selector>, surfaces: Vec<SurfaceRule>) {
    crate::lock(&SELECTORS).extend(selectors);
    crate::lock(&SURFACES).extend(surfaces);
}

pub fn install() {
    let selectors = std::mem::take(&mut *crate::lock(&SELECTORS));
    let surfaces = std::mem::take(&mut *crate::lock(&SURFACES));
    if let Err(error) = native_biomes::install(selectors) {
        tracing::error!("moddedmc: could not install native biome selectors: {error}");
    }
    if let Err(error) = native_biomes::install_surfaces(surfaces) {
        tracing::error!("moddedmc: could not install native surface rules: {error}");
    }
}
