//! Asynchronous chunk checks and generation on the server's runtime.

use std::{ffi::c_void, mem::offset_of};

use crate::{InterfacePrefix, InterfaceUnavailable, abi, guard, require_interface, s};

pub use abi::ChunkTrim;

#[derive(Clone, Copy)]
pub struct Chunks(InterfacePrefix<abi::ChunksV1>);

pub fn require() -> Result<Chunks, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:chunks v1.
    unsafe { InterfacePrefix::require(abi::CHUNKS, 1, offset_of!(abi::ChunksV1, saved_regions)) }
        .map(Chunks)
}

impl Chunks {
    pub fn supports_saved_trim(self) -> bool {
        self.0.upto(offset_of!(abi::ChunksV1, trim_saved)).is_some()
    }

    pub fn trim_saved<F: FnOnce(bool) + Send + 'static>(
        self,
        dimension: &str,
        x: i32,
        z: i32,
        bounds: ChunkTrim,
        complete: F,
    ) -> bool {
        let Some(table) = self.0.upto(offset_of!(abi::ChunksV1, trim_saved)) else {
            return false;
        };
        unsafe extern "C" fn done<F: FnOnce(bool) + Send + 'static>(
            ctx: *mut c_void,
            removed: bool,
        ) {
            // SAFETY: accepted requests own the callback and complete exactly once.
            let complete = unsafe { Box::from_raw(ctx.cast::<F>()) };
            guard("saved chunk trim", (), || complete(removed));
        }
        let ctx = Box::into_raw(Box::new(complete));
        // SAFETY: the negotiated field exists and an accepted request owns the callback.
        let accepted = unsafe {
            ((&raw const (*table).trim_saved).read())(
                s(dimension),
                x,
                z,
                bounds,
                ctx.cast(),
                done::<F>,
            )
        };
        if !accepted {
            // SAFETY: rejection leaves ownership with this caller.
            drop(unsafe { Box::from_raw(ctx) });
        }
        accepted
    }

    /// Returns whether the check was accepted. Completion reports whether the chunk exists.
    pub fn is_generated(
        self,
        dimension: &str,
        x: i32,
        z: i32,
        complete: impl FnOnce(bool) + Send + 'static,
    ) -> bool {
        let Some(table) = self.0.upto(offset_of!(abi::ChunksV1, is_generated)) else {
            return false;
        };
        // SAFETY: the negotiated prefix includes the request function.
        submit(
            unsafe { (&raw const (*table).is_generated).read() },
            dimension,
            x,
            z,
            complete,
        )
    }

    /// Returns whether the request was accepted. Completion reports when the chunk is generated.
    pub fn ensure_generated(
        self,
        dimension: &str,
        x: i32,
        z: i32,
        complete: impl FnOnce(bool) + Send + 'static,
    ) -> bool {
        let Some(table) = self.0.upto(offset_of!(abi::ChunksV1, ensure_generated)) else {
            return false;
        };
        // SAFETY: the negotiated prefix includes the request function.
        submit(
            unsafe { (&raw const (*table).ensure_generated).read() },
            dimension,
            x,
            z,
            complete,
        )
    }

    pub fn require_region_status(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::ChunksV1, generate_full))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::CHUNKS,
                version: 1,
            })
    }

    pub fn require_region_metadata(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::ChunksV1, region_metadata))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::CHUNKS,
                version: 1,
            })
    }

    /// Blocking directory enumeration for a worker thread.
    pub fn saved_regions(self, dimension: &str) -> Option<Vec<(i32, i32)>> {
        let table = self.0.upto(offset_of!(abi::ChunksV1, saved_regions))?;
        unsafe extern "C" fn receive(ctx: *mut c_void, _: u64, bytes: abi::Str) {
            // SAFETY: the caller supplies a live Vec and the host borrows the payload.
            let (out, bytes) = unsafe { (&mut *ctx.cast::<Vec<(i32, i32)>>(), bytes.bytes()) };
            if let Ok([a, b, c, d, e, f, g, h]) = <[u8; 8]>::try_from(bytes) {
                out.push((
                    i32::from_le_bytes([a, b, c, d]),
                    i32::from_le_bytes([e, f, g, h]),
                ));
            }
        }
        let mut regions = Vec::<(i32, i32)>::new();
        let sink = abi::Sink {
            ctx: (&raw mut regions).cast(),
            put: receive,
        };
        // SAFETY: the negotiated field, dimension and synchronous sink are live.
        let accepted = unsafe { ((&raw const (*table).saved_regions).read())(s(dimension), sink) };
        accepted.then_some(regions)
    }

    pub fn region_status<F: FnOnce(Option<[u8; 1024]>) + Send + 'static>(
        self,
        dimension: &str,
        x: i32,
        z: i32,
        complete: F,
    ) -> bool {
        let Some(table) = self.0.upto(offset_of!(abi::ChunksV1, region_status)) else {
            return false;
        };
        // SAFETY: the negotiated prefix includes the status query.
        let query = unsafe { (&raw const (*table).region_status).read() };
        Self::query_region(query, dimension, x, z, complete)
    }

    /// Inspect saved metadata without loading chunks. Mask the low bits with
    /// `abi::REGION_STATUS_MASK` before comparing a status. A present Empty
    /// record is partial here. An absent slot has only REGION_STATUS_EMPTY.
    pub fn region_metadata(
        self,
        dimension: &str,
        x: i32,
        z: i32,
        complete: impl FnOnce(Option<[u8; 1024]>) + Send + 'static,
    ) -> bool {
        let Some(table) = self.0.upto(offset_of!(abi::ChunksV1, region_metadata)) else {
            return false;
        };
        // SAFETY: the negotiated prefix includes the metadata query.
        let query = unsafe { (&raw const (*table).region_metadata).read() };
        Self::query_region(query, dimension, x, z, complete)
    }

    fn query_region<F: FnOnce(Option<[u8; 1024]>) + Send + 'static>(
        query: abi::RegionQuery,
        dimension: &str,
        x: i32,
        z: i32,
        complete: F,
    ) -> bool {
        unsafe extern "C" fn done<F: FnOnce(Option<[u8; 1024]>) + Send + 'static>(
            ctx: *mut c_void,
            status: abi::Str,
        ) {
            // SAFETY: accepted requests complete once, with a live borrowed buffer.
            let (complete, status) = unsafe { (Box::from_raw(ctx.cast::<F>()), status.bytes()) };
            guard("region status", (), || complete(status.try_into().ok()));
        }
        let ctx = Box::into_raw(Box::new(complete));
        // SAFETY: dimension is borrowed for this call. Acceptance transfers
        // the context to the host, which invokes done exactly once.
        let accepted = unsafe { query(s(dimension), x, z, ctx.cast(), done::<F>) };
        if !accepted {
            // SAFETY: rejection leaves the context with this caller.
            drop(unsafe { Box::from_raw(ctx) });
        }
        accepted
    }

    pub fn generate_full(
        self,
        dimension: &str,
        x: i32,
        z: i32,
        complete: impl FnOnce(bool) + Send + 'static,
    ) -> bool {
        let Some(table) = self.0.upto(offset_of!(abi::ChunksV1, generate_full)) else {
            return false;
        };
        // SAFETY: the negotiated prefix includes the request function.
        submit(
            unsafe { (&raw const (*table).generate_full).read() },
            dimension,
            x,
            z,
            complete,
        )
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
        (id != 0).then(|| ChunkTicket { tickets: self, id })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_requires_the_new_field_without_moving_saved_trim() {
        let end = offset_of!(abi::ChunksV1, trim_saved) + size_of::<usize>();
        assert_eq!(offset_of!(abi::ChunksV1, region_metadata), end);
        // These size queries never call through the table.
        let prefix = |size| {
            Chunks(InterfacePrefix {
                ptr: std::ptr::null(),
                size,
            })
        };
        assert!(prefix(end).supports_saved_trim());
        assert!(prefix(end).require_region_status().is_ok());
        assert!(prefix(end).require_region_metadata().is_err());
        assert!(
            prefix(size_of::<abi::ChunksV1>())
                .require_region_metadata()
                .is_ok()
        );
    }

    #[test]
    fn region_callback_copies_exactly_one_snapshot_or_reports_interruption() {
        unsafe extern "C" fn send(
            _: abi::Str,
            x: i32,
            _: i32,
            ctx: *mut c_void,
            complete: unsafe extern "C" fn(*mut c_void, abi::Str),
        ) -> bool {
            if x < 0 {
                return false;
            }
            let bytes = [abi::REGION_STATUS_FULL | abi::REGION_LIGHT_TAG; 1024];
            let len = if x == 0 { 1024 } else { 1023 };
            // SAFETY: an accepted test request completes once with live storage.
            unsafe { complete(ctx, abi::Str::new(&bytes[..len])) };
            true
        }

        for x in [-1, 0, 1] {
            let (sender, receiver) = std::sync::mpsc::channel();
            let accepted =
                Chunks::query_region(send, "minecraft:overworld", x, 0, move |snapshot| {
                    let _ = sender.send(snapshot);
                });
            assert_eq!(accepted, x >= 0);
            let expected =
                (x == 0).then_some([abi::REGION_STATUS_FULL | abi::REGION_LIGHT_TAG; 1024]);
            if accepted {
                assert_eq!(receiver.try_recv(), Ok(expected));
            }
            assert_eq!(
                receiver.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Disconnected)
            );
        }
    }
}
