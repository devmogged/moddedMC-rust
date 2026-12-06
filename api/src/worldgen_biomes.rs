//! Native biome selection and surface rules for freshly generated terrain.

use std::{ffi::c_void, marker::PhantomData, sync::OnceLock};

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, guard, require_interface, s,
};

pub use abi::WorldgenClimate as ClimatePoint;

#[derive(Clone, Copy)]
pub struct Biomes(&'static abi::WorldgenBiomesV1);

static TABLE: OnceLock<&'static abi::WorldgenBiomesV1> = OnceLock::new();
static SELECT: OnceLock<SelectBiome> = OnceLock::new();
static SURFACE: OnceLock<ReplaceSurface> = OnceLock::new();

pub fn require() -> Result<Biomes, InterfaceUnavailable> {
    // SAFETY: the named interface publishes this version and layout.
    let table = unsafe { require_interface(abi::WORLDGEN_BIOMES, 1)? };
    let _ = TABLE.set(table);
    Ok(Biomes(table))
}

pub struct Selector<'a> {
    pub id: &'a str,
    pub dimensions: &'a [&'a str],
    /// Biomes supplied by vanilla or a datapack. The callback returns an index into this list.
    pub candidates: &'a [&'a str],
    pub tag: u64,
}

pub struct SurfaceRule<'a> {
    pub id: &'a str,
    pub dimensions: &'a [&'a str],
    pub biomes: &'a [&'a str],
    pub tag: u64,
}

pub struct BiomeQuery<'a> {
    pub seed: u64,
    pub dimension: &'a str,
    pub quart: Pos,
    pub climate: ClimatePoint,
    pub original_biome: &'a str,
    pub tag: u64,
}

pub struct SurfaceQuery<'a> {
    pub seed: u64,
    pub dimension: &'a str,
    pub biome: &'a str,
    pub position: Pos,
    pub original_state: u32,
    pub minimum_y: i32,
    pub maximum_y_exclusive: i32,
    pub sea_level: i32,
    pub stone_depth_above: i32,
    pub stone_depth_below: i32,
    pub surface_depth: i32,
    pub fluid_height: Option<i32>,
    pub preliminary_surface: i32,
    pub tag: u64,
}

pub type SelectBiome = fn(&mut ClimateSampler<'_>, BiomeQuery<'_>) -> Option<u32>;
pub type ReplaceSurface = fn(SurfaceQuery<'_>) -> Option<u32>;

/// A synchronous, non-Send borrow of the generation climate sampler.
pub struct ClimateSampler<'a> {
    raw: *mut c_void,
    table: &'static abi::WorldgenBiomesV1,
    scope: PhantomData<&'a mut c_void>,
}

impl ClimateSampler<'_> {
    /// Sample a second quart position with the current generator's router.
    pub fn sample(&mut self, quart: Pos) -> Option<ClimatePoint> {
        let mut result = ClimatePoint::default();
        // SAFETY: raw is the exclusive climate borrow from this synchronous callback.
        unsafe { (self.table.sample_climate)(self.raw, quart, &raw mut result) }.then_some(result)
    }
}

impl Biomes {
    /// Stage a selector. Register one callback per mod and dispatch on tag.
    pub fn register_selector(
        self,
        reg: &mut Registry<'_>,
        definition: &Selector<'_>,
        select: SelectBiome,
    ) -> Result<(), RegistrationError> {
        if !std::ptr::fn_addr_eq(*SELECT.get_or_init(|| select), select) {
            return Err(RegistrationError::InvalidDefinition);
        }
        let dimensions: Vec<_> = definition.dimensions.iter().map(|id| s(id)).collect();
        let candidates: Vec<_> = definition.candidates.iter().map(|id| s(id)).collect();
        let selector = abi::WorldgenBiomeSelector {
            id: s(definition.id),
            dimensions: dimensions.as_ptr(),
            dimension_count: dimensions.len(),
            candidates: candidates.as_ptr(),
            candidate_count: candidates.len(),
            tag: definition.tag,
            select: select_callback,
        };
        // SAFETY: the host copies the borrowed registration inputs during this call.
        RegistrationError::from_code(unsafe {
            (self.0.register_selector)(reg.reg, &raw const selector)
        })
    }

    /// Stage a surface rule. An empty dimension or biome filter matches all.
    pub fn register_surface(
        self,
        reg: &mut Registry<'_>,
        definition: &SurfaceRule<'_>,
        replace: ReplaceSurface,
    ) -> Result<(), RegistrationError> {
        if !std::ptr::fn_addr_eq(*SURFACE.get_or_init(|| replace), replace) {
            return Err(RegistrationError::InvalidDefinition);
        }
        let dimensions: Vec<_> = definition.dimensions.iter().map(|id| s(id)).collect();
        let biomes: Vec<_> = definition.biomes.iter().map(|id| s(id)).collect();
        let rule = abi::WorldgenSurfaceRule {
            id: s(definition.id),
            dimensions: dimensions.as_ptr(),
            dimension_count: dimensions.len(),
            biomes: biomes.as_ptr(),
            biome_count: biomes.len(),
            tag: definition.tag,
            replace: surface_callback,
        };
        // SAFETY: the host copies the borrowed registration inputs during this call.
        RegistrationError::from_code(unsafe { (self.0.register_surface)(reg.reg, &raw const rule) })
    }
}

unsafe extern "C" fn select_callback(raw: *mut c_void, query: abi::WorldgenBiomeQuery) -> u32 {
    guard("worldgen biome selector", abi::NO_BIOME_CANDIDATE, || {
        let (Some(table), Some(select)) = (TABLE.get(), SELECT.get()) else {
            return abi::NO_BIOME_CANDIDATE;
        };
        if raw.is_null() {
            return abi::NO_BIOME_CANDIDATE;
        }
        let mut sampler = ClimateSampler {
            raw,
            table,
            scope: PhantomData,
        };
        // SAFETY: the host borrows the query strings for the duration of this callback.
        let (dimension, original_biome) =
            unsafe { (query.dimension.str(), query.original_biome.str()) };
        select(
            &mut sampler,
            BiomeQuery {
                seed: query.seed,
                dimension,
                quart: query.quart,
                climate: query.climate,
                original_biome,
                tag: query.tag,
            },
        )
        .unwrap_or(abi::NO_BIOME_CANDIDATE)
    })
}

unsafe extern "C" fn surface_callback(query: abi::WorldgenSurfaceQuery) -> u32 {
    guard("worldgen surface rule", abi::UNLOADED_STATE, || {
        let Some(replace) = SURFACE.get() else {
            return abi::UNLOADED_STATE;
        };
        // SAFETY: the host borrows the query strings for the duration of this callback.
        let (dimension, biome) = unsafe { (query.dimension.str(), query.biome.str()) };
        replace(SurfaceQuery {
            seed: query.seed,
            dimension,
            biome,
            position: query.position,
            original_state: query.original_state,
            minimum_y: query.minimum_y,
            maximum_y_exclusive: query.maximum_y_exclusive,
            sea_level: query.sea_level,
            stone_depth_above: query.stone_depth_above,
            stone_depth_below: query.stone_depth_below,
            surface_depth: query.surface_depth,
            fluid_height: (query.fluid_height != i32::MIN).then_some(query.fluid_height),
            preliminary_surface: query.preliminary_surface,
            tag: query.tag,
        })
        .unwrap_or(abi::UNLOADED_STATE)
    })
}
