//! Implement datapack configured features using the host's placement modifiers and random stream.
use std::{ffi::c_void, marker::PhantomData, sync::OnceLock};

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, guard, require_interface, s,
};

pub use abi::WorldgenFluidState as FluidState;

static TABLE: OnceLock<&'static abi::WorldgenConfiguredFeaturesV1> = OnceLock::new();
static PLACE: OnceLock<Place> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct ConfiguredFeatures(&'static abi::WorldgenConfiguredFeaturesV1);

pub struct Context<'a> {
    pub origin: Pos,
    pub bottom_y: i32,
    pub tag: u64,
    pub config: &'a str,
}

pub type Place = fn(&mut Region<'_>, Context<'_>) -> bool;

pub fn require() -> Result<ConfiguredFeatures, InterfaceUnavailable> {
    // SAFETY: the named interface publishes this version and layout.
    let table = unsafe { require_interface(abi::WORLDGEN_CONFIGURED_FEATURES, 1)? };
    let _ = TABLE.set(table);
    Ok(ConfiguredFeatures(table))
}

#[derive(Clone, Copy)]
pub struct PlacementFilters(&'static abi::WorldgenConfiguredFeaturesV1PlacementFilters);

pub fn require_placement_filters() -> Result<PlacementFilters, InterfaceUnavailable> {
    // SAFETY: the size-checked extension preserves the v1 prefix.
    unsafe { require_interface(abi::WORLDGEN_CONFIGURED_FEATURES, 1) }.map(PlacementFilters)
}

#[derive(Clone, Copy)]
pub struct SpringFilters(&'static abi::WorldgenSpringFiltersV1);

pub fn require_spring_filters() -> Result<SpringFilters, InterfaceUnavailable> {
    // SAFETY: this name publishes the immutable v1 spring table.
    unsafe { require_interface(abi::WORLDGEN_SPRING_FILTERS, 1) }.map(SpringFilters)
}

impl SpringFilters {
    /// Exclude named and inline springs with both of these configuration properties.
    pub fn exclude(
        self,
        registry: &mut Registry<'_>,
        fluid_tag: &str,
        requires_block_below: bool,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration and the tag are borrowed only for this call.
        RegistrationError::from_code(unsafe {
            (self.0.exclude)(registry.reg, s(fluid_tag), requires_block_below)
        })
    }
}

impl PlacementFilters {
    /// Register a fixed placement filter in this mod's namespace before load.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        id: &str,
        allowed: bool,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and id are borrowed only during this call.
        RegistrationError::from_code(unsafe {
            (self.0.register_placement_filter)(registry.reg, s(id), allowed)
        })
    }
}

impl ConfiguredFeatures {
    /// Require exact fluid state and solid block queries in the placement region.
    pub fn require_region_queries(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: the named size-checked extension preserves the published v1 prefix.
        unsafe {
            require_interface::<abi::WorldgenConfiguredFeaturesV1Queries>(
                abi::WORLDGEN_CONFIGURED_FEATURES,
                1,
            )
        }
        .map(|_| ())
    }

    /// Require the bounded full-collision-cube query for configured features.
    pub fn require_region_collision(self) -> Result<(), InterfaceUnavailable> {
        collision_table().map(|_| ())
    }

    /// Require initialization of fresh template entities and full-width loot seeds.
    pub fn require_region_block_entities(self) -> Result<(), InterfaceUnavailable> {
        entity_table().map(|_| ())
    }

    /// Register a codec type in this mod's namespace. The callback may run concurrently.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        id: &str,
        radius: u16,
        tag: u64,
        place: Place,
    ) -> Result<(), RegistrationError> {
        if !std::ptr::fn_addr_eq(*PLACE.get_or_init(|| place), place) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: the registration and id are borrowed only during this call.
        RegistrationError::from_code(unsafe {
            (self.0.register)(registry.reg, s(id), radius, tag, place_callback)
        })
    }
}

fn collision_table()
-> Result<&'static abi::WorldgenConfiguredFeaturesV1Collision, InterfaceUnavailable> {
    static COLLISION: OnceLock<&'static abi::WorldgenConfiguredFeaturesV1Collision> =
        OnceLock::new();
    if let Some(table) = COLLISION.get() {
        return Ok(table);
    }
    // SAFETY: the named extension is checked for the complete append-only table.
    let table = unsafe { require_interface(abi::WORLDGEN_CONFIGURED_FEATURES, 1) }?;
    Ok(COLLISION.get_or_init(|| table))
}

fn entity_table() -> Result<&'static abi::WorldgenConfiguredFeaturesV1Entities, InterfaceUnavailable>
{
    static ENTITIES: OnceLock<&'static abi::WorldgenConfiguredFeaturesV1Entities> = OnceLock::new();
    if let Some(table) = ENTITIES.get() {
        return Ok(table);
    }
    // SAFETY: the named suffix is size checked before using either appended callback.
    let table = unsafe { require_interface(abi::WORLDGEN_CONFIGURED_FEATURES, 1) }?;
    Ok(ENTITIES.get_or_init(|| table))
}

unsafe extern "C" fn place_callback(
    raw: *mut c_void,
    context: abi::ConfiguredFeaturePlacement,
) -> bool {
    guard("native configured feature placement", false, || {
        let (Some(&table), Some(callback)) = (TABLE.get(), PLACE.get()) else {
            return false;
        };
        if raw.is_null() {
            return false;
        }
        callback(
            &mut Region {
                raw,
                table,
                scope: PhantomData,
            },
            Context {
                origin: context.origin,
                bottom_y: context.bottom_y,
                tag: context.tag,
                // SAFETY: the host owns the config for this synchronous callback.
                config: unsafe { context.config.str() },
            },
        )
    })
}

/// The exclusive, synchronous borrow of the generation region and placement random stream.
pub struct Region<'a> {
    raw: *mut c_void,
    table: &'static abi::WorldgenConfiguredFeaturesV1,
    scope: PhantomData<&'a mut c_void>,
}

impl Region<'_> {
    /// Return the exact fluid registry ID and state at an available position.
    ///
    /// Dry positions report `minecraft:empty`. Out-of-radius and unavailable positions
    /// report `None`. Requires `ConfiguredFeatures::require_region_queries()`.
    pub fn fluid_at(&self, pos: Pos) -> Option<(String, FluidState)> {
        // SAFETY: the named v1 extension is size checked before access.
        let table = unsafe {
            require_interface::<abi::WorldgenConfiguredFeaturesV1Queries>(
                abi::WORLDGEN_CONFIGURED_FEATURES,
                1,
            )
        }
        .ok()?;
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: crate::content::bytes,
        };
        let mut state = FluidState::default();
        // SAFETY: the region and both output buffers are borrowed for this synchronous call.
        if !unsafe { (table.fluid_at)(self.raw, pos, sink, &raw mut state) } {
            return None;
        }
        Some((String::from_utf8(bytes).ok()?, state))
    }

    /// Return vanilla `BlockState.isSolid` for an available position.
    /// Requires `ConfiguredFeatures::require_region_queries()`.
    pub fn block_solid(&self, pos: Pos) -> Option<bool> {
        // SAFETY: the named v1 extension is size checked before access.
        let table = unsafe {
            require_interface::<abi::WorldgenConfiguredFeaturesV1Queries>(
                abi::WORLDGEN_CONFIGURED_FEATURES,
                1,
            )
        }
        .ok()?;
        // SAFETY: the region is borrowed for the synchronous call.
        match unsafe { (table.block_solid)(self.raw, pos) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Native `isCollisionShapeFullBlock`, distinct from solidity and opacity.
    /// Returns `None` for an unavailable or out-of-radius generation cell.
    pub fn collision_full(&self, pos: Pos) -> Option<bool> {
        let table = collision_table().ok()?;
        // SAFETY: the region is borrowed for the duration of the read.
        match unsafe { (table.collision_full)(self.raw, pos) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub fn read(&self, pos: Pos) -> Option<u32> {
        // SAFETY: the placement callback lends this region for the lifetime of self.
        let state = unsafe { (self.table.read)(self.raw, pos) };
        (state != abi::UNLOADED_STATE).then_some(state)
    }

    pub fn replace(&mut self, pos: Pos, expected: u32, next: u32) -> bool {
        // SAFETY: the mutable borrow grants exclusive access to the live placement region.
        unsafe { (self.table.replace)(self.raw, pos, expected, next) }
    }

    /// Replace the exact cell and initialize its new entity with an NBT compound.
    /// The selected state supplies the entity type. Existing entities are not writable.
    pub fn replace_with_block_entity(
        &mut self,
        pos: Pos,
        expected: u32,
        next: u32,
        payload: &[u8],
    ) -> bool {
        entity_table().is_ok_and(|table| {
            // SAFETY: the placement region and payload are borrowed for this call.
            unsafe {
                (table.replace_with_block_entity)(
                    self.raw,
                    pos,
                    expected,
                    next,
                    abi::Str::new(payload),
                )
            }
        })
    }

    pub fn replaceable(&self, pos: Pos) -> bool {
        // SAFETY: the callback's region is live and the host only reads it here.
        unsafe { (self.table.replaceable)(self.raw, pos) }
    }

    pub fn has_water(&self, pos: Pos) -> bool {
        // SAFETY: the fluid query only reads the region the current callback lent.
        unsafe { (self.table.has_water)(self.raw, pos) }
    }

    pub fn face_sturdy(&self, pos: Pos, face: u8) -> bool {
        // SAFETY: the region is borrowed for the query and the host checks the face index.
        unsafe { (self.table.face_sturdy)(self.raw, pos, face) }
    }

    pub fn ocean_floor_height(&self, x: i32, z: i32) -> Option<i32> {
        // SAFETY: the region and its height data stay live throughout this callback.
        let height = unsafe { (self.table.ocean_floor_height)(self.raw, x, z) };
        (height != i32::MIN).then_some(height)
    }

    pub fn next_int(&mut self, exclusive: i32) -> Option<i32> {
        // SAFETY: this borrow owns access to the live stream and the host checks the bound.
        let value = unsafe { (self.table.next_int)(self.raw, exclusive) };
        (value >= 0).then_some(value)
    }

    /// Consume a full-width seed from this placement's original random stream.
    pub fn next_i64(&mut self) -> Option<i64> {
        let table = entity_table().ok()?;
        let mut value = 0;
        // SAFETY: only this callback owns the placement and output value during the call.
        unsafe { (table.next_i64)(self.raw, &raw mut value) }.then_some(value)
    }

    pub fn next_float(&mut self) -> f32 {
        // SAFETY: the mutable region borrow grants exclusive access to its random stream.
        unsafe { (self.table.next_float)(self.raw) }
    }
}
