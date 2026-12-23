//! Native starts and bounded generation pieces in datapack structure sets.
use std::{
    collections::BTreeMap,
    ffi::c_void,
    marker::PhantomData,
    sync::{OnceLock, PoisonError, RwLock},
};

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, guard, require_interface, s,
};

#[derive(Clone, Copy)]
pub struct Structures(&'static abi::WorldgenProceduralStructuresV1);

static TABLE: OnceLock<&'static abi::WorldgenProceduralStructuresV1> = OnceLock::new();
static BIOME_SECTIONS: OnceLock<&'static abi::WorldgenProceduralStructuresV1BiomeSections> =
    OnceLock::new();
static TERRAIN: OnceLock<&'static abi::WorldgenStructureTerrainV1> = OnceLock::new();
static TERRAIN_SOLID: OnceLock<&'static abi::WorldgenStructureTerrainV1Solid> = OnceLock::new();
static ENTITIES: OnceLock<&'static abi::WorldgenProceduralStructuresV2> = OnceLock::new();
static PREPARED: OnceLock<&'static abi::WorldgenPreparedFloorsV1> = OnceLock::new();
static CALLBACKS: Bindings<Handlers> = Bindings::new();

pub type FindStart = fn(&mut Start<'_>, abi::ProceduralStructureStart) -> Option<Pos>;
pub type PlacePiece = fn(&mut Piece<'_>, PieceContext<'_>);
pub type PrepareFloor = fn(&mut FloorPlan<'_>, FloorContext<'_>) -> Option<i32>;

#[derive(Clone, Copy)]
struct Handlers {
    tag: u64,
    find: FindStart,
    place: PlacePiece,
    prepare: Option<PrepareFloor>,
}

// The host echoes its registration cookie in all three callbacks. Distinct structures
// can reuse a caller tag, or even different callbacks with that tag. Cookies are
// process-local: saved pieces are keyed by the structure ID, never a code address.
struct Bindings<T>(RwLock<BindingState<T>>);
struct BindingState<T> {
    next: u64,
    entries: BTreeMap<u64, T>,
}

impl<T: Copy> Bindings<T> {
    const fn new() -> Self {
        Self(RwLock::new(BindingState {
            next: 0,
            entries: BTreeMap::new(),
        }))
    }

    fn register(
        &self,
        handler: T,
        install: impl FnOnce(u64) -> Result<(), RegistrationError>,
    ) -> Result<(), RegistrationError> {
        let cookie = {
            let mut state = self.0.write().unwrap_or_else(PoisonError::into_inner);
            let cookie = state.next;
            state.next = cookie
                .checked_add(1)
                .ok_or(RegistrationError::InvalidDefinition)?;
            state.entries.insert(cookie, handler);
            cookie
        };
        // Neither the host registration nor a mod callback executes under this lock.
        let result = install(cookie);
        if result.is_err() {
            self.0
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .entries
                .remove(&cookie);
        }
        result
    }

    fn get(&self, cookie: u64) -> Option<T> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .get(&cookie)
            .copied()
    }
}

#[derive(Clone, Copy)]
pub struct PreparedFloors(Structures, &'static abi::WorldgenPreparedFloorsV1);

pub fn require() -> Result<Structures, InterfaceUnavailable> {
    // SAFETY: this named interface publishes the complete v1 table.
    unsafe { require_interface(abi::WORLDGEN_PROCEDURAL_STRUCTURES, 1) }.map(Structures)
}

impl Structures {
    pub fn require_biome_sections(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: the host checks the full appended table before lending an immutable reference.
        let table = unsafe {
            require_interface::<abi::WorldgenProceduralStructuresV1BiomeSections>(
                abi::WORLDGEN_PROCEDURAL_STRUCTURES,
                1,
            )
        }?;
        BIOME_SECTIONS.get_or_init(|| table);
        Ok(())
    }

    pub fn require_terrain(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: this interface publishes the immutable terrain table.
        let table = unsafe { require_interface(abi::WORLDGEN_STRUCTURE_TERRAIN, 1) }?;
        TERRAIN.get_or_init(|| table);
        Ok(())
    }

    /// Require the exact solid-material test on procedural generation terrain.
    pub fn require_terrain_solid(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: the full append-only suffix is checked before lending the reference.
        let table = unsafe {
            require_interface::<abi::WorldgenStructureTerrainV1Solid>(
                abi::WORLDGEN_STRUCTURE_TERRAIN,
                1,
            )
        }?;
        TERRAIN.get_or_init(|| &table.base);
        TERRAIN_SOLID.get_or_init(|| table);
        Ok(())
    }

    pub fn require_block_entities(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: v2 extends the full biome-section table with two piece operations.
        let table = unsafe {
            require_interface::<abi::WorldgenProceduralStructuresV2>(
                abi::WORLDGEN_PROCEDURAL_STRUCTURES,
                2,
            )
        }?;
        ENTITIES.get_or_init(|| table);
        Ok(())
    }

    /// Require bounded whole-footprint reads for opt-in floor preparation.
    pub fn require_prepared_floors(self) -> Result<PreparedFloors, InterfaceUnavailable> {
        // SAFETY: negotiated size and version cover the complete preparation table.
        unsafe { require_interface(abi::WORLDGEN_PREPARED_FLOORS, 1) }
            .map(|table| PreparedFloors(self, table))
    }

    fn bind(
        self,
        handler: Handlers,
        install: impl FnOnce(u64) -> i32,
    ) -> Result<(), RegistrationError> {
        TABLE.get_or_init(|| self.0);
        CALLBACKS.register(handler, |cookie| {
            RegistrationError::from_code(install(cookie))
        })
    }

    /// Bind one staged handler to a configured datapack structure ID.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        id: &str,
        tag: u64,
        find: FindStart,
        place: PlacePiece,
    ) -> Result<(), RegistrationError> {
        self.bind(
            Handlers {
                tag,
                find,
                place,
                prepare: None,
            },
            |cookie| {
                // SAFETY: registration and the ID are borrowed for this call.
                unsafe { (self.0.register)(registry.reg, s(id), cookie, find_start, place_piece) }
            },
        )
    }
}

impl PreparedFloors {
    /// Bind a chunk-clipped RAW writer that can satisfy named terrain dependencies.
    /// When no nearby prepared reader asks for it, it stays in the normal RAW stage.
    pub fn register_raw_terrain(
        self,
        registry: &mut Registry<'_>,
        id: &str,
        tag: u64,
        find: FindStart,
        place: PlacePiece,
    ) -> Result<(), RegistrationError> {
        PREPARED.get_or_init(|| self.1);
        self.0.bind(
            Handlers {
                tag,
                find,
                place,
                prepare: None,
            },
            |cookie| {
                // SAFETY: registration and the definition name are live throughout this call.
                unsafe {
                    (self.1.register_raw_terrain)(
                        registry.reg,
                        s(id),
                        cookie,
                        find_start,
                        place_piece,
                    )
                }
            },
        )
    }

    /// Bind a native piece planner. All preparation callbacks in a mod may dispatch by tag.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        id: &str,
        tag: u64,
        find: FindStart,
        place: PlacePiece,
        prepare: PrepareFloor,
    ) -> Result<(), RegistrationError> {
        PREPARED.get_or_init(|| self.1);
        self.0.bind(
            Handlers {
                tag,
                find,
                place,
                prepare: Some(prepare),
            },
            |cookie| {
                // SAFETY: registration and the ID remain live throughout this call.
                unsafe {
                    (self.1.register)(
                        registry.reg,
                        s(id),
                        cookie,
                        find_start,
                        place_piece,
                        prepare_floor,
                    )
                }
            },
        )
    }
}

/// Start-seeded floor-plan data. Bounds are still unaligned at this point.
pub struct FloorContext<'a> {
    pub seed: u64,
    pub bounds: [Pos; 2],
    pub tag: u64,
    pub payload: &'a [u8],
}

/// Samples immutable Carvers terrain, optionally including the named completed RAW writer.
pub struct FloorPlan<'a> {
    raw: *mut c_void,
    table: &'static abi::WorldgenPreparedFloorsV1,
    scope: PhantomData<&'a mut c_void>,
}

impl FloorPlan<'_> {
    /// Exact state and flags inside the declared inclusive sample band.
    pub fn terrain(&self, pos: Pos) -> Option<abi::StructureTerrainCell> {
        let mut cell = abi::StructureTerrainCell::default();
        // SAFETY: only the synchronous planning callback owns the opaque loan.
        unsafe { (self.table.sample)(self.raw, pos, &raw mut cell) }.then_some(cell)
    }

    /// Pre-decoration exclusive ocean-floor Y for a declared X/Z column.
    pub fn ocean_floor(&self, x: i32, z: i32) -> Option<i32> {
        // SAFETY: the planning view lives through this call.
        let y = unsafe { (self.table.ocean_floor)(self.raw, x, z) };
        (y != i32::MIN).then_some(y)
    }

    pub fn next_int(&mut self, exclusive: i32) -> Option<i32> {
        // SAFETY: only the active planning callback can draw from its stream.
        let n = unsafe { (self.table.next_int)(self.raw, exclusive) };
        (n >= 0).then_some(n)
    }
}

unsafe extern "C" fn prepare_floor(raw: *mut c_void, args: abi::ProceduralFloorContext) -> i32 {
    guard("native structure floor", i32::MIN, || {
        let Some((&table, handler)) = PREPARED.get().zip(CALLBACKS.get(args.tag)) else {
            return i32::MIN;
        };
        let Some(callback) = handler.prepare else {
            return i32::MIN;
        };
        callback(
            &mut FloorPlan {
                raw,
                table,
                scope: PhantomData,
            },
            FloorContext {
                seed: args.seed,
                bounds: args.bounds,
                tag: handler.tag,
                // SAFETY: the engine owns these bytes throughout the call.
                payload: unsafe { args.payload.bytes() },
            },
        )
        .unwrap_or(i32::MIN)
    })
}

unsafe extern "C" fn find_start(
    raw: *mut c_void,
    context: abi::ProceduralStructureStart,
    output: *mut Pos,
) -> bool {
    guard("native structure start", false, || {
        let Some((&table, handler)) = TABLE.get().zip(CALLBACKS.get(context.tag)) else {
            return false;
        };
        // SAFETY: the caller supplies writable storage for this synchronous dispatch.
        let Some(output) = (unsafe { output.as_mut() }) else {
            return false;
        };
        let Some(pos) = (handler.find)(
            &mut Start {
                raw,
                table,
                scope: PhantomData,
            },
            abi::ProceduralStructureStart {
                tag: handler.tag,
                ..context
            },
        ) else {
            return false;
        };
        *output = pos;
        true
    })
}

unsafe extern "C" fn place_piece(raw: *mut c_void, context: abi::ProceduralStructurePiece) {
    guard("native structure piece", (), || {
        if let Some((&table, handler)) = TABLE.get().zip(CALLBACKS.get(context.tag)) {
            (handler.place)(
                &mut Piece {
                    raw,
                    table,
                    scope: PhantomData,
                },
                PieceContext {
                    seed: context.seed,
                    bounds: context.bounds,
                    chunk_bounds: context.chunk_bounds,
                    tag: handler.tag,
                    // SAFETY: the engine owns these bytes throughout the callback.
                    payload: unsafe { context.payload.bytes() },
                },
            );
        }
    });
}

pub struct Start<'a> {
    raw: *mut c_void,
    table: &'static abi::WorldgenProceduralStructuresV1,
    scope: PhantomData<&'a mut c_void>,
}

impl Start<'_> {
    /// Sample the generation ocean floor at absolute block coordinates.
    pub fn ocean_floor(&mut self, x: i32, z: i32) -> Option<i32> {
        // SAFETY: the start context is live during discovery.
        let y = unsafe { (self.table.start_ocean_floor)(self.raw, x, z) };
        (y != i32::MIN).then_some(y)
    }

    /// Query a noise biome at quart coordinates.
    pub fn biome(&mut self, quart: Pos) -> Option<&str> {
        // SAFETY: the opaque borrow stays valid throughout start discovery.
        let name = unsafe { (self.table.start_biome)(self.raw, quart).str() };
        (!name.is_empty()).then_some(name)
    }

    pub fn next_int(&mut self, exclusive: i32) -> Option<i32> {
        // SAFETY: the opaque borrow stays valid throughout start discovery.
        let value = unsafe { (self.table.start_next_int)(self.raw, exclusive) };
        (value >= 0).then_some(value)
    }

    /// Emit a piece with an inclusive vertical band of original terrain reads.
    ///
    /// Preparation may inspect only the declared X/Z extent and this Y band; chunk
    /// placement sees the resolved floor and remains clipped to its original write chunk.
    /// Change the revision if changing the meaning of a payload or the floor algorithm.
    pub fn add_prepared_piece(
        &mut self,
        min: Pos,
        max: Pos,
        sample_y: [i32; 2],
        revision: u16,
        payload: &[u8],
    ) -> bool {
        let Some(table) = PREPARED.get() else {
            return false;
        };
        // SAFETY: the start context and payload bytes remain live for this synchronous call.
        unsafe {
            (table.add_piece)(
                self.raw,
                min,
                max,
                sample_y[0],
                sample_y[1],
                revision,
                abi::Str::new(payload),
            )
        }
    }

    /// Emit a prepared piece that reads a real, earlier chunk-local RAW writer
    /// in this mod's namespace instead of reading the Carvers blocks alone.
    pub fn add_prepared_piece_with_terrain(
        &mut self,
        min: Pos,
        max: Pos,
        sample_y: [i32; 2],
        revision: u16,
        payload: &[u8],
        producer: &str,
    ) -> bool {
        let Some(table) = PREPARED.get() else {
            return false;
        };
        // SAFETY: the start context and both input strings live through this call.
        unsafe {
            (table.add_piece_after_raw)(
                self.raw,
                min,
                max,
                sample_y[0],
                sample_y[1],
                revision,
                abi::Str::new(payload),
                s(producer),
            )
        }
    }

    /// Emit inclusive bounds and bytes copied for this piece.
    pub fn add_piece(&mut self, min: Pos, max: Pos, payload: &[u8]) -> bool {
        // SAFETY: the payload is borrowed through the call and the context is live.
        unsafe { (self.table.add_piece)(self.raw, min, max, abi::Str::new(payload)) }
    }
}

pub struct PieceContext<'a> {
    pub seed: u64,
    pub bounds: [Pos; 2],
    pub chunk_bounds: [Pos; 2],
    pub tag: u64,
    pub payload: &'a [u8],
}

pub struct Piece<'a> {
    raw: *mut c_void,
    table: &'static abi::WorldgenProceduralStructuresV1,
    scope: PhantomData<&'a mut c_void>,
}

impl Piece<'_> {
    /// Fill biome sections in the current generation chunk. The Y range is inclusive.
    pub fn fill_biome_sections(&mut self, min_y: i32, max_y: i32, biome: &str) -> bool {
        let Some(table) = BIOME_SECTIONS.get() else {
            return false;
        };
        // SAFETY: this piece borrows the active chunk and the biome name lives through the call.
        unsafe { (table.fill_biome_sections)(self.raw, min_y, max_y, s(biome)) }
    }

    pub fn read(&self, pos: Pos) -> Option<u32> {
        // SAFETY: the opaque borrow stays valid throughout piece placement.
        let id = unsafe { (self.table.read)(self.raw, pos) };
        (id != abi::UNLOADED_STATE).then_some(id)
    }

    pub fn replace(&mut self, pos: Pos, expected: u32, next: u32) -> bool {
        // SAFETY: the opaque borrow stays valid throughout piece placement.
        unsafe { (self.table.replace)(self.raw, pos, expected, next) }
    }

    /// Inspect generated terrain anywhere in the horizontal footprint.
    pub fn terrain(&self, pos: Pos) -> Option<abi::StructureTerrainCell> {
        let table = TERRAIN.get()?;
        let mut cell = abi::StructureTerrainCell::default();
        // SAFETY: the output and callback region are live during the query.
        unsafe { (table.sample)(self.raw, pos, &raw mut cell) }.then_some(cell)
    }

    /// Native material solidity, not inferred from collision or replaceability.
    /// This uses the same owned terrain footprint and availability rules as terrain().
    pub fn block_solid(&self, pos: Pos) -> Option<bool> {
        let table = TERRAIN_SOLID.get()?;
        // SAFETY: this piece borrows the live callback region for the bounded query.
        match unsafe { (table.solid)(self.raw, pos) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub fn ocean_floor(&self, x: i32, z: i32) -> Option<i32> {
        let table = TERRAIN.get()?;
        // SAFETY: this callback borrows the active generation cache.
        let height = unsafe { (table.ocean_floor)(self.raw, x, z) };
        (height != i32::MIN).then_some(height)
    }

    /// Read the floor resolved by the first placement callback for this piece.
    pub fn floor(&self) -> Option<i32> {
        let table = TERRAIN.get()?;
        // SAFETY: this callback borrows the active piece.
        let height = unsafe { (table.floor)(self.raw) };
        (height != i32::MIN).then_some(height)
    }

    /// Align the piece to an absolute floor before placing its first block.
    pub fn align_floor(&mut self, y: i32) -> bool {
        let Some(table) = TERRAIN.get() else {
            return false;
        };
        // SAFETY: only the active callback owns this piece.
        unsafe { (table.align_floor)(self.raw, y) }
    }

    /// Place one fresh entity from a Java NBT compound with a named root.
    pub fn replace_with_block_entity(
        &mut self,
        pos: Pos,
        expected: u32,
        next: u32,
        payload: &[u8],
    ) -> bool {
        let Some(table) = ENTITIES.get() else {
            return false;
        };
        // SAFETY: the piece and payload remain live until the host returns.
        unsafe {
            (table.replace_with_block_entity)(self.raw, pos, expected, next, abi::Str::new(payload))
        }
    }

    pub fn next_i64(&mut self) -> Option<i64> {
        let table = ENTITIES.get()?;
        // SAFETY: only the synchronous piece callback owns this stream.
        Some(unsafe { (table.next_i64)(self.raw) })
    }

    pub fn has_fluid(&self, pos: Pos) -> bool {
        // SAFETY: the opaque borrow stays valid throughout piece placement.
        unsafe { (self.table.has_fluid)(self.raw, pos) }
    }

    pub fn next_int(&mut self, exclusive: i32) -> Option<i32> {
        // SAFETY: the opaque borrow stays valid throughout piece placement.
        let value = unsafe { (self.table.next_int)(self.raw, exclusive) };
        (value >= 0).then_some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::{Bindings, RegistrationError};

    #[test]
    fn repeated_caller_tags_dispatch_independently_and_rejected_slots_stay_invalid() {
        let callbacks = Bindings::new();
        let mut cookies = Vec::new();
        let mut add = |handler: fn(u64) -> u64, ok| {
            callbacks.register((17_u64, handler), |cookie| {
                cookies.push(cookie);
                if ok {
                    Ok(())
                } else {
                    Err(RegistrationError::InvalidDefinition)
                }
            })
        };
        add(|tag| tag + 3, true).expect("first registration");
        assert!(add(|tag| tag + 5, false).is_err());
        add(|tag| tag + 8, true).expect("second registered structure");
        let dispatch = |cookie| {
            callbacks
                .get(cookie)
                .map(|(tag, callback)| (tag, callback(tag)))
        };
        assert_eq!(dispatch(cookies[0]), Some((17, 20)));
        assert_eq!(dispatch(cookies[1]), None);
        assert_eq!(dispatch(cookies[2]), Some((17, 25)));
        assert_eq!(dispatch(u64::MAX), None);
    }
}
