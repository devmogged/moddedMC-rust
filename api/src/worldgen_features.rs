//! Deterministic native decoration in freshly generated noise-world chunks.
//! Callbacks can execute concurrently on generation threads; keep source
//! selection pure and do not use live-world APIs from either callback.
use std::{ffi::c_void, marker::PhantomData, sync::OnceLock};

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, guard, require_interface, s,
};

pub use abi::{WorldgenPlacement as Placement, WorldgenSource as Source};

pub const MAX_RADIUS: u16 = 128;
pub const MAX_SOURCES: usize = 64;

#[repr(u8)]
#[derive(Clone, Copy, Debug)]
pub enum Step {
    RawGeneration = 0,
    Lakes = 1,
    LocalModifications = 2,
    UndergroundStructures = 3,
    SurfaceStructures = 4,
    Strongholds = 5,
    UndergroundOres = 6,
    UndergroundDecoration = 7,
    FluidSprings = 8,
    VegetalDecoration = 9,
    TopLayerModification = 10,
}

pub struct Feature<'a> {
    pub id: &'a str,
    pub dimensions: &'a [&'a str],
    /// Optional biome allowlist checked at the anchor Y, or at the top of the
    /// dimension when `column_biome` is set. Empty matches every biome.
    /// Entries beginning with `#` match runtime biome tags and require
    /// `Features::require_generator_biomes()`.
    pub biomes: &'a [&'a str],
    pub tag: u64,
    pub order: i32,
    pub radius: u16,
    pub step: Step,
    /// Check the biome at the anchor column's top-of-dimension Y instead of the anchor Y.
    /// For a biome check at a resolved heightmap, leave `biomes` empty and use
    /// `Region::biome_at` after resolving `Region::motion_blocking_height`.
    pub column_biome: bool,
    pub below_base_surface: bool,
}

pub type Sources = fn(Source) -> Vec<Pos>;
pub type Generate = fn(&mut Region<'_>, Placement);
pub type PoolPlacement = fn(Pos, u64) -> bool;

static TABLE: OnceLock<&'static abi::WorldgenFeaturesV1> = OnceLock::new();
static SOURCES: OnceLock<Sources> = OnceLock::new();
static GENERATE: OnceLock<Generate> = OnceLock::new();
static POOL_PLACEMENT: OnceLock<PoolPlacement> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct Features(&'static abi::WorldgenFeaturesV1);

pub fn require() -> Result<Features, InterfaceUnavailable> {
    // SAFETY: this is the named version-one interface.
    let table = unsafe { require_interface(abi::WORLDGEN_FEATURES, 1)? };
    let _ = TABLE.set(table);
    Ok(Features(table))
}

impl Features {
    /// Require generator biome sampling and biome tag selectors in feature definitions.
    pub fn require_generator_biomes(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: the named size-checked extension preserves the published v1 prefix.
        unsafe { require_interface::<abi::WorldgenFeaturesV1Generator>(abi::WORLDGEN_FEATURES, 1) }
            .map(|_| ())
    }

    /// Require live motion-blocking height and terrain-generation biome accessors.
    pub fn require_terrain(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: this is the published append-only terrain table.
        unsafe { require_interface::<abi::WorldgenFeaturesV1Terrain>(abi::WORLDGEN_FEATURES, 1) }
            .map(|_| ())
    }

    /// Require frozen ocean-floor height and jigsaw pool-template accessors.
    pub fn require_pool_templates(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: the named v1 extension uses the same table prefix.
        unsafe { require_interface::<abi::WorldgenFeaturesV1Pools>(abi::WORLDGEN_FEATURES, 1) }
            .map(|_| ())
    }

    /// Append one mod-provided template to an existing pool before worlds load.
    pub fn add_pool_template(
        self,
        registry: &mut Registry<'_>,
        pool: &str,
        template: &str,
        weight: u32,
        prefer_once: bool,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the named v1 extension has the published table layout.
        let api =
            unsafe { require_interface::<abi::WorldgenFeaturesV1Pools>(abi::WORLDGEN_FEATURES, 1) }
                .map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the registration and both IDs are borrowed for the synchronous call.
        RegistrationError::from_code(unsafe {
            (api.add_pool_template)(registry.reg, s(pool), s(template), weight, prefer_once)
        })
    }

    /// Require template placement callbacks in addition to the original pool operations.
    pub fn require_pool_placement(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: this is a size-gated extension of the published version-one table.
        unsafe {
            require_interface::<abi::WorldgenFeaturesV1FilteredPools>(abi::WORLDGEN_FEATURES, 1)
        }
        .map(|_| ())
    }

    /// Append a template whose placement may be rejected by a generation-thread callback.
    /// Use one callback per mod and a tag to distinguish registrations.
    pub fn add_filtered_pool_template(
        self,
        registry: &mut Registry<'_>,
        pool: &str,
        template: &str,
        weight: u32,
        prefer_once: bool,
        placement: (u64, PoolPlacement),
    ) -> Result<(), RegistrationError> {
        let (tag, filter) = placement;
        if !std::ptr::fn_addr_eq(*POOL_PLACEMENT.get_or_init(|| filter), filter) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: this is a size-gated extension of the published version-one table.
        let api = unsafe {
            require_interface::<abi::WorldgenFeaturesV1FilteredPools>(abi::WORLDGEN_FEATURES, 1)
        }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the registration and identifiers are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (api.add_filtered_pool_template)(
                registry.reg,
                s(pool),
                s(template),
                weight,
                prefer_once,
                tag,
                pool_placement_callback,
            )
        })
    }

    /// Register a feature and its callback pair. One pair per mod; dispatch on tag.
    /// The radius is a horizontal maximum extent in blocks (0..=128).
    /// Empty dimension/biome lists match all. Call require in Mod::start.
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        feature: &Feature<'_>,
        sources: Sources,
        generate: Generate,
    ) -> Result<(), RegistrationError> {
        if !std::ptr::fn_addr_eq(*SOURCES.get_or_init(|| sources), sources)
            || !std::ptr::fn_addr_eq(*GENERATE.get_or_init(|| generate), generate)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        let dimensions: Vec<_> = feature.dimensions.iter().map(|id| s(id)).collect();
        let biomes: Vec<_> = feature.biomes.iter().map(|id| s(id)).collect();
        let definition = abi::WorldgenFeatureDefinition {
            id: s(feature.id),
            dimensions: dimensions.as_ptr(),
            dimension_count: dimensions.len(),
            biomes: biomes.as_ptr(),
            biome_count: biomes.len(),
            tag: feature.tag,
            order: feature.order,
            radius: feature.radius,
            step: feature.step as u8,
            flags: u8::from(feature.column_biome) | (u8::from(feature.below_base_surface) << 1),
            sources: source_callback,
            generate: generate_callback,
        };
        // SAFETY: definition and its borrowed strings live for this call.
        RegistrationError::from_code(unsafe { (self.0.register)(reg.reg, &raw const definition) })
    }
}

unsafe extern "C" fn pool_placement_callback(origin: Pos, tag: u64) -> bool {
    guard("jigsaw placement", false, || {
        POOL_PLACEMENT.get().is_some_and(|place| place(origin, tag))
    })
}

unsafe extern "C" fn source_callback(source: Source, out: *mut Pos, capacity: usize) -> usize {
    guard("worldgen sources", 0, || {
        let Some(callback) = SOURCES.get() else {
            return 0;
        };
        let anchors = callback(source);
        if anchors.len() > capacity || anchors.is_empty() || out.is_null() {
            return 0;
        }
        // SAFETY: host provides capacity writable positions; vectors do not overlap.
        unsafe { std::ptr::copy_nonoverlapping(anchors.as_ptr(), out, anchors.len()) };
        anchors.len()
    })
}

unsafe extern "C" fn generate_callback(raw: *mut c_void, placement: Placement) {
    guard("worldgen feature", (), || {
        if let (Some(table), Some(callback)) = (TABLE.get(), GENERATE.get())
            && !raw.is_null()
        {
            let mut region = Region {
                raw,
                table,
                scope: PhantomData,
            };
            callback(&mut region, placement);
        }
    });
}

/// A synchronous, non-Send generation borrow, distinct from the live world.
pub struct Region<'a> {
    raw: *mut c_void,
    table: &'static abi::WorldgenFeaturesV1,
    scope: PhantomData<&'a mut c_void>,
}

impl Region<'_> {
    pub(crate) const fn raw(&mut self) -> *mut c_void {
        self.raw
    }

    /// Read the noise biome without loading or reading the source chunk.
    ///
    /// The position must be in the dimension and inside the feature's horizontal reach of
    /// the target chunk. Requires `Features::require_generator_biomes()`.
    pub fn noise_biome_at(&mut self, pos: Pos) -> Option<String> {
        // SAFETY: the named v1 extension is size checked before access.
        let table = unsafe {
            require_interface::<abi::WorldgenFeaturesV1Generator>(abi::WORLDGEN_FEATURES, 1)
        }
        .ok()?;
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the region is exclusively borrowed and the sink copies the biome ID.
        unsafe { (table.noise_biome_at)(self.raw, pos, sink) }
            .then(|| String::from_utf8(bytes).ok())
            .flatten()
    }

    /// The first Y above the frozen `OCEAN_FLOOR_WG` heightmap.
    ///
    /// Requires `Features::require_pool_templates()`. Returns `None` when the
    /// column is outside the bounded generation region or its frozen worldgen
    /// heightmap is unavailable.
    pub fn ocean_floor_height(&self, x: i32, z: i32) -> Option<i32> {
        // SAFETY: the named v1 extension uses the original table prefix.
        let table =
            unsafe { require_interface::<abi::WorldgenFeaturesV1Pools>(abi::WORLDGEN_FEATURES, 1) }
                .ok()?;
        // SAFETY: the region is live only for the synchronous callback.
        let height = unsafe { (table.ocean_floor_height)(self.raw, x, z) };
        (height != i32::MIN).then_some(height)
    }

    /// Return the live exclusive `MOTION_BLOCKING` height for an available generation column.
    ///
    /// Requires `Features::require_terrain()`.
    /// Returns `None` when the column is outside the bounded generation region or unavailable.
    pub fn motion_blocking_height(&self, x: i32, z: i32) -> Option<i32> {
        // SAFETY: the table prefix is checked and the region is borrowed for the call.
        let table = unsafe {
            require_interface::<abi::WorldgenFeaturesV1Terrain>(abi::WORLDGEN_FEATURES, 1)
        }
        .ok()?;
        // SAFETY: the region lives through the synchronous call.
        let height = unsafe { (table.motion_blocking_height)(self.raw, x, z) };
        (height != i32::MIN).then_some(height)
    }

    /// Return the biome used to generate the block at this position.
    ///
    /// Requires `Features::require_terrain()`.
    /// Returns `None` when the position is outside the bounded generation region or unavailable.
    pub fn biome_at(&self, pos: Pos) -> Option<String> {
        // SAFETY: the table prefix is checked and the region is borrowed for the call.
        let table = unsafe {
            require_interface::<abi::WorldgenFeaturesV1Terrain>(abi::WORLDGEN_FEATURES, 1)
        }
        .ok()?;
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the sink copies the borrowed biome ID during this call.
        unsafe { (table.biome_at)(self.raw, pos, sink) }
            .then(|| String::from_utf8(bytes).ok())
            .flatten()
    }

    pub fn read(&self, pos: Pos) -> Option<u32> {
        // SAFETY: the region is live only for the synchronous callback.
        let state = unsafe { (self.table.read)(self.raw, pos) };
        (state != abi::UNLOADED_STATE).then_some(state)
    }

    pub fn replace(&mut self, pos: Pos, expected: u32, next: u32) -> bool {
        // SAFETY: the region is exclusively borrowed during this callback.
        unsafe { (self.table.replace)(self.raw, pos, expected, next) }
    }

    /// The first Y above the frozen `WORLD_SURFACE_WG` heightmap.
    pub fn surface_height(&self, x: i32, z: i32) -> Option<i32> {
        // SAFETY: the region is live only for the synchronous callback.
        let height = unsafe { (self.table.surface_height)(self.raw, x, z) };
        (height != i32::MIN).then_some(height)
    }
}
