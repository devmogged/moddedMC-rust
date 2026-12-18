//! Count heap traffic routed through the server executable's Rust allocator.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicI64, AtomicU64, Ordering::Relaxed},
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const SHARD_COUNT: usize = 128;

#[repr(align(64))]
struct CounterShard {
    requests: AtomicU64,
    requested_bytes: AtomicU64,
    live_bytes: AtomicI64,
}

impl CounterShard {
    const fn new() -> Self {
        Self {
            requests: AtomicU64::new(0),
            requested_bytes: AtomicU64::new(0),
            live_bytes: AtomicI64::new(0),
        }
    }
}

static SHARDS: [CounterShard; SHARD_COUNT] = [const { CounterShard::new() }; SHARD_COUNT];

#[inline]
fn shard_for_current_thread(stack_probe: *const Layout) -> &'static CounterShard {
    // Each OS thread has its own stack region; hashing the 256 KiB stack band keeps a thread
    // on a single exclusive cache line without TLS initialization or allocator re-entrancy.
    let band = ((stack_probe as usize) >> 18) as u64;
    let idx = ((band.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 57) as usize) & (SHARD_COUNT - 1);
    &SHARDS[idx]
}

struct CountingAllocator;

// SAFETY: Each operation delegates to System with the caller's layout, pointers and sizes.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: The caller supplies a valid layout for the allocation.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            record(
                shard_for_current_thread(&raw const layout),
                layout.size(),
                0,
            );
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: The caller supplies a valid layout for the allocation.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            record(
                shard_for_current_thread(&raw const layout),
                layout.size(),
                0,
            );
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let shard = shard_for_current_thread(&raw const layout);
        shard.live_bytes.fetch_sub(layout.size() as i64, Relaxed);
        // SAFETY: The caller supplies a live pointer and the layout used to allocate it.
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: The caller supplies a live pointer, its layout and a valid new size.
        let resized = unsafe { System.realloc(ptr, layout, new_size) };
        if !resized.is_null() {
            record(
                shard_for_current_thread(&raw const layout),
                new_size,
                layout.size(),
            );
        }
        resized
    }
}

#[inline]
fn record(shard: &CounterShard, new_size: usize, old_size: usize) {
    shard.requests.fetch_add(1, Relaxed);
    shard.requested_bytes.fetch_add(new_size as u64, Relaxed);
    let delta = (new_size as i64).wrapping_sub(old_size as i64);
    shard.live_bytes.fetch_add(delta, Relaxed);
}

pub fn report(ticks: usize) {
    let mut requests = 0u64;
    let mut requested_bytes = 0u64;
    let mut live_bytes = 0i64;
    for shard in &SHARDS {
        requests = requests.wrapping_add(shard.requests.swap(0, Relaxed));
        requested_bytes = requested_bytes.wrapping_add(shard.requested_bytes.swap(0, Relaxed));
        live_bytes = live_bytes.wrapping_add(shard.live_bytes.load(Relaxed));
    }
    let live_bytes = live_bytes.max(0) as u64;
    tracing::info!(
        "alloc-stats ticks={ticks} requests={requests} requested_bytes={requested_bytes} live_bytes={live_bytes}"
    );
}
