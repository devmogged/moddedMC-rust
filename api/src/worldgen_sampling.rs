//! Seeded octave simplex noise and immutable block state queries for worldgen.
use std::{ffi::c_void, mem::MaybeUninit, ops::RangeInclusive, ptr::NonNull};

use crate::{InterfaceUnavailable, abi, require_interface};

pub use abi::TerrainState;

#[derive(Clone, Copy)]
pub struct Sampling(&'static abi::WorldgenSamplingV1);

pub fn require() -> Result<Sampling, InterfaceUnavailable> {
    // SAFETY: the host publishes this complete v1 table under WORLDGEN_SAMPLING.
    unsafe { require_interface(abi::WORLDGEN_SAMPLING, 1) }.map(Sampling)
}

/// An immutable host-owned sampler. Create once and share across generation threads.
pub struct Simplex {
    table: &'static abi::WorldgenSamplingV1,
    raw: NonNull<c_void>,
}

// SAFETY: the v1 host permits reads and final release on any thread.
unsafe impl Send for Simplex {}
// SAFETY: sampling is immutable. Drop requires exclusive access.
unsafe impl Sync for Simplex {}

impl Sampling {
    /// Vanilla legacy random source with a contiguous octave range within -16..=16.
    pub fn simplex(self, seed: i64, octaves: RangeInclusive<i32>) -> Option<Simplex> {
        let (first, last) = octaves.into_inner();
        // SAFETY: the host validates the range and returns a new handle or null.
        let raw = NonNull::new(unsafe { (self.0.create_simplex)(seed, first, last) })?;
        Some(Simplex { table: self.0, raw })
    }

    /// Returns None for an invalid or unloaded runtime state.
    pub fn terrain_state(self, state: u32) -> Option<TerrainState> {
        let mut out = MaybeUninit::uninit();
        // SAFETY: out is live for this call, and success initializes every field.
        unsafe { (self.0.terrain_state)(state, out.as_mut_ptr()) }.then(|| {
            // SAFETY: the host reported success.
            unsafe { out.assume_init() }
        })
    }
}

impl Simplex {
    /// Sample two coordinates, optionally applying the original per-octave offsets.
    pub fn sample(&self, x: f64, y: f64, use_origin: bool) -> f64 {
        // SAFETY: this borrow keeps the immutable sampler alive for the call.
        unsafe { (self.table.sample_simplex)(self.raw.as_ptr(), x, y, use_origin) }
    }
}

impl Drop for Simplex {
    fn drop(&mut self) {
        // SAFETY: only this owner releases the handle, through its allocating host.
        unsafe { (self.table.release_simplex)(self.raw.as_ptr()) };
    }
}
