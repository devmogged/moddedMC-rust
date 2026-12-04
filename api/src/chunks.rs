//! Asynchronous chunk checks and generation on the server's runtime.

use std::ffi::c_void;

use crate::{InterfaceUnavailable, abi, guard, require_interface, s};

#[derive(Clone, Copy)]
pub struct Chunks(&'static abi::ChunksV1);

pub fn require() -> Result<Chunks, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:chunks v1.
    unsafe { require_interface(abi::CHUNKS, 1) }.map(Chunks)
}

impl Chunks {
    /// Returns whether the check was accepted. Completion reports whether the chunk exists.
    pub fn is_generated(
        self,
        dimension: &str,
        x: i32,
        z: i32,
        complete: impl FnOnce(bool) + Send + 'static,
    ) -> bool {
        submit(self.0.is_generated, dimension, x, z, complete)
    }

    /// Returns whether the request was accepted. Completion reports when the chunk is generated.
    pub fn ensure_generated(
        self,
        dimension: &str,
        x: i32,
        z: i32,
        complete: impl FnOnce(bool) + Send + 'static,
    ) -> bool {
        submit(self.0.ensure_generated, dimension, x, z, complete)
    }
}

#[derive(Clone, Copy)]
pub struct ChunkTickets {
    table: &'static abi::ChunkTicketsV1,
    owner: &'static str,
}

pub fn require_tickets(owner: &'static str) -> Result<ChunkTickets, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:chunk_tickets v1.
    let table = unsafe { require_interface(abi::CHUNK_TICKETS, 1)? };
    Ok(ChunkTickets { table, owner })
}

impl ChunkTickets {
    /// Retain a square of chunks (radius 0 through 8). Loading is asynchronous.
    pub fn acquire(
        self,
        dimension: &str,
        x: i32,
        z: i32,
        radius: u8,
        ticking: bool,
    ) -> Option<ChunkTicket> {
        // SAFETY: both strings are borrowed for this call.
        let id =
            unsafe { (self.table.acquire)(s(self.owner), s(dimension), x, z, radius, ticking) };
        (id != 0).then_some(ChunkTicket { tickets: self, id })
    }

    pub fn count(self) -> usize {
        // SAFETY: the owner string is borrowed for this call.
        unsafe { (self.table.count)(s(self.owner)) }
    }
}

/// An owned lease, released automatically when dropped.
pub struct ChunkTicket {
    tickets: ChunkTickets,
    id: u64,
}

impl Drop for ChunkTicket {
    fn drop(&mut self) {
        // SAFETY: the owner string is borrowed for this call.
        unsafe { (self.tickets.table.release)(s(self.tickets.owner), self.id) };
    }
}

fn submit<F: FnOnce(bool) + Send + 'static>(
    request: abi::ChunkRequest,
    dimension: &str,
    x: i32,
    z: i32,
    complete: F,
) -> bool {
    unsafe extern "C" fn done<F: FnOnce(bool) + Send + 'static>(ctx: *mut c_void, result: bool) {
        // SAFETY: an accepted request returns its own context exactly once.
        let complete = unsafe { Box::from_raw(ctx.cast::<F>()) };
        guard("chunk completion", (), || complete(result));
    }

    let ctx = Box::into_raw(Box::new(complete));
    // SAFETY: the world name is borrowed, and ctx can be returned once to done.
    let accepted = unsafe { request(s(dimension), x, z, ctx.cast(), done::<F>) };
    if !accepted {
        // SAFETY: a rejected request never calls back, so the SDK still owns ctx.
        drop(unsafe { Box::from_raw(ctx) });
    }
    accepted
}

/// A read-only result for one block in a loaded or saved chunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavedCellStatus {
    /// The data could not be established authoritatively. Do not infer air.
    Unknown,
    /// No saved or loaded chunk exists at this position.
    Missing,
    Present {
        /// Named-root canonical block state NBT (Name and Properties).
        state: Vec<u8>,
        /// Complete native block entity NBT, when the state has one.
        entity: Option<Vec<u8>>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedCell {
    pub pos: abi::Pos,
    pub status: SavedCellStatus,
}

#[derive(Clone, Copy)]
pub struct SavedChunkSnapshots(&'static abi::SavedChunkSnapshotsV1);

pub fn require_saved_snapshots() -> Result<SavedChunkSnapshots, InterfaceUnavailable> {
    // SAFETY: the published table for moddedmc:saved_chunk_snapshots v1.
    unsafe { require_interface(abi::SAVED_CHUNK_SNAPSHOTS, 1) }.map(SavedChunkSnapshots)
}

impl SavedChunkSnapshots {
    /// Submit up to 256 positions from one chunk. At most 16 requests may be
    /// in flight globally. False means no callback; retry later if saturated.
    /// The callback receives owned snapshots in input order on a runtime thread.
    pub fn request<F>(self, dimension: &str, positions: &[abi::Pos], complete: F) -> bool
    where
        F: FnOnce(String, Vec<SavedCell>) + Send + 'static,
    {
        unsafe extern "C" fn done<F>(
            ctx: *mut c_void,
            dimension: abi::Str,
            cells: *const abi::SavedChunkCell,
            count: usize,
        ) where
            F: FnOnce(String, Vec<SavedCell>) + Send + 'static,
        {
            // SAFETY: the host returns the accepted context exactly once.
            let complete = unsafe { Box::from_raw(ctx.cast::<F>()) };
            guard("saved chunk completion", (), || {
                // SAFETY: the dimension and cells are borrowed during completion.
                let dimension = unsafe { dimension.str() }.to_owned();
                let cells = unsafe { std::slice::from_raw_parts(cells, count) };
                let cells = cells
                    .iter()
                    .map(|cell| {
                        let status = match cell.status {
                            abi::SAVED_CHUNK_MISSING => SavedCellStatus::Missing,
                            abi::SAVED_CHUNK_PRESENT => {
                                // SAFETY: the host borrows the NBT through this callback.
                                let state = unsafe { cell.state.bytes() }.to_vec();
                                let entity = (cell.entity.len != 0)
                                    .then(|| unsafe { cell.entity.bytes() }.to_vec());
                                SavedCellStatus::Present { state, entity }
                            }
                            _ => SavedCellStatus::Unknown,
                        };
                        SavedCell {
                            pos: cell.pos,
                            status,
                        }
                    })
                    .collect();
                complete(dimension, cells);
            });
        }
        let ctx = Box::into_raw(Box::new(complete));
        // SAFETY: the host copies positions and dimension before returning.
        let accepted = unsafe {
            (self.0.request)(
                s(dimension),
                positions.as_ptr(),
                positions.len(),
                ctx.cast(),
                done::<F>,
            )
        };
        if !accepted {
            // SAFETY: the host does not call completion for a rejected request.
            drop(unsafe { Box::from_raw(ctx) });
        }
        accepted
    }
}
