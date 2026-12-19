//! Native starts and bounded generation pieces in datapack structure sets.
use std::{ffi::c_void, marker::PhantomData, sync::OnceLock};

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, guard, require_interface, s,
};

#[derive(Clone, Copy)]
pub struct Structures(&'static abi::WorldgenProceduralStructuresV1);

static TABLE: OnceLock<&'static abi::WorldgenProceduralStructuresV1> = OnceLock::new();
static BIOME_SECTIONS: OnceLock<&'static abi::WorldgenProceduralStructuresV1BiomeSections> =
    OnceLock::new();
static TERRAIN: OnceLock<&'static abi::WorldgenStructureTerrainV1> = OnceLock::new();
static ENTITIES: OnceLock<&'static abi::WorldgenProceduralStructuresV2> = OnceLock::new();
static START: OnceLock<FindStart> = OnceLock::new();
static PLACE: OnceLock<PlacePiece> = OnceLock::new();
static PREPARED: OnceLock<&'static abi::WorldgenPreparedFloorsV1> = OnceLock::new();
static PREPARE: OnceLock<PrepareFloor> = OnceLock::new();

pub type FindStart = fn(&mut Start<'_>, abi::ProceduralStructureStart) -> Option<Pos>;
pub type PlacePiece = fn(&mut Piece<'_>, PieceContext<'_>);
pub type PrepareFloor = fn(&mut FloorPlan<'_>, FloorContext<'_>) -> Option<i32>;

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

    fn bind(self, find: FindStart, place: PlacePiece) -> Result<(), RegistrationError> {
        TABLE.get_or_init(|| self.0);
        let registered = START.get_or_init(|| find);
        let placer = PLACE.get_or_init(|| place);
        if !std::ptr::fn_addr_eq(*registered, find) || !std::ptr::fn_addr_eq(*placer, place) {
            return Err(RegistrationError::InvalidDefinition);
        }
        Ok(())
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
        self.bind(find, place)?;
        // SAFETY: registration and the ID are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.register)(registry.reg, s(id), tag, find_start, place_piece)
        })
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
        self.0.bind(find, place)?;
        PREPARED.get_or_init(|| self.1);
        // SAFETY: registration and the definition name are live throughout this call.
        RegistrationError::from_code(unsafe {
            (self.1.register_raw_terrain)(registry.reg, s(id), tag, find_start, place_piece)
        })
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
        self.0.bind(find, place)?;
        PREPARED.get_or_init(|| self.1);
        if !std::ptr::fn_addr_eq(*PREPARE.get_or_init(|| prepare), prepare) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: registration and the ID remain live throughout the call.
        RegistrationError::from_code(unsafe {
            (self.1.register)(
                registry.reg,
                s(id),
                tag,
                find_start,
                place_piece,
                prepare_floor,
            )
        })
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
        let Some((&table, callback)) = PREPARED.get().zip(PREPARE.get()) else {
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
                tag: args.tag,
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
        let Some((&table, callback)) = TABLE.get().zip(START.get()) else {
            return false;
        };
        // SAFETY: the caller supplies writable storage for this synchronous dispatch.
        let Some(output) = (unsafe { output.as_mut() }) else {
            return false;
        };
        let Some(pos) = callback(
            &mut Start {
                raw,
                table,
                scope: PhantomData,
            },
            context,
        ) else {
            return false;
        };
        *output = pos;
        true
    })
}

unsafe extern "C" fn place_piece(raw: *mut c_void, context: abi::ProceduralStructurePiece) {
    guard("native structure piece", (), || {
        if let Some((&table, callback)) = TABLE.get().zip(PLACE.get()) {
            callback(
                &mut Piece {
                    raw,
                    table,
                    scope: PhantomData,
                },
                PieceContext {
                    seed: context.seed,
                    bounds: context.bounds,
                    chunk_bounds: context.chunk_bounds,
                    tag: context.tag,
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
