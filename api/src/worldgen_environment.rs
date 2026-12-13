//! Biome settings, vegetation providers and block support without a live world.
use std::{ffi::c_void, mem::MaybeUninit, ptr::NonNull};

use crate::{InterfaceUnavailable, Pos, abi, require_interface, s};

pub use abi::BiomeWeather;

#[derive(Clone, Copy)]
pub struct Environment(&'static abi::WorldgenEnvironmentV1);

pub fn require() -> Result<Environment, InterfaceUnavailable> {
    // SAFETY: this is the published v1 environment table.
    unsafe { require_interface(abi::WORLDGEN_ENVIRONMENT, 1) }.map(Environment)
}

impl Environment {
    /// Read the active biome registry after datapacks have loaded.
    pub fn weather(self, biome: &str) -> Option<BiomeWeather> {
        let mut out = MaybeUninit::uninit();
        // SAFETY: the identifier and output are borrowed for this call.
        if unsafe { (self.0.weather)(s(biome), out.as_mut_ptr()) } {
            // SAFETY: success initializes every field.
            Some(unsafe { out.assume_init() })
        } else {
            None
        }
    }

    /// Start a Java-compatible 48-bit random source.
    pub fn legacy_random(self, seed: u64) -> Option<Random> {
        // SAFETY: no input pointers, the result belongs to this table.
        let raw = NonNull::new(unsafe { (self.0.legacy_random)(seed) })?;
        Some(Random { table: self.0, raw })
    }

    /// Reconstruct the initial Overworld WorldGenRegion stream at a chunk.
    pub fn region_random(self, seed: u64, chunk_x: i32, chunk_z: i32) -> Option<Random> {
        // SAFETY: scalar inputs, the result belongs to this table.
        let raw = NonNull::new(unsafe { (self.0.region_random)(seed, chunk_x, chunk_z) })?;
        Some(Random { table: self.0, raw })
    }

    /// The legacy material solidity check, independent of opacity and face support.
    pub fn is_solid(self, state: u32) -> bool {
        // SAFETY: the host validates the runtime ID.
        unsafe { (self.0.is_solid)(state) }
    }
}

/// A private generation stream. Sampling a plant advances this same source.
pub struct Random {
    table: &'static abi::WorldgenEnvironmentV1,
    raw: NonNull<c_void>,
}

impl Random {
    /// Draw in 0..exclusive. Nonpositive bounds fail without consuming a draw.
    pub fn next_int(&mut self, exclusive: i32) -> Option<i32> {
        // SAFETY: this mutable borrow gives the host exclusive access to its generator.
        let value = unsafe { (self.table.next_int)(self.raw.as_ptr(), exclusive) };
        (value >= 0).then_some(value)
    }

    pub fn next_float(&mut self) -> f32 {
        // SAFETY: this mutable borrow gives the host exclusive access to its generator.
        unsafe { (self.table.next_float)(self.raw.as_ptr()) }
    }

    /// Sample the biome's configured bone meal vegetation. No block is placed.
    pub fn bonemeal_plant(&mut self, biome: &str, pos: Pos) -> Option<u32> {
        // SAFETY: the generator is exclusively borrowed, the name lives through the call.
        let state = unsafe { (self.table.bonemeal_plant)(self.raw.as_ptr(), s(biome), pos) };
        (state != abi::UNLOADED_STATE).then_some(state)
    }
}

impl Drop for Random {
    fn drop(&mut self) {
        // SAFETY: this is the sole owner of a live handle allocated by this host.
        unsafe { (self.table.release_random)(self.raw.as_ptr()) }
    }
}
