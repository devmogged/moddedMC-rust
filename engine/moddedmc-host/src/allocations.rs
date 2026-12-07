//! Count heap traffic routed through the server executable's Rust allocator.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

static REQUESTS: AtomicU64 = AtomicU64::new(0);
static REQUESTED_BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE_BYTES: AtomicU64 = AtomicU64::new(0);

struct CountingAllocator;

// SAFETY: Each operation delegates to System with the caller's layout, pointers and sizes.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: The caller supplies a valid layout for the allocation.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            record(layout.size(), 0);
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: The caller supplies a valid layout for the allocation.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            record(layout.size(), 0);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size() as u64, Relaxed);
        // SAFETY: The caller supplies a live pointer and the layout used to allocate it.
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: The caller supplies a live pointer, its layout and a valid new size.
        let resized = unsafe { System.realloc(ptr, layout, new_size) };
        if !resized.is_null() {
            record(new_size, layout.size());
        }
        resized
    }
}

fn record(new_size: usize, old_size: usize) {
    REQUESTS.fetch_add(1, Relaxed);
    REQUESTED_BYTES.fetch_add(new_size as u64, Relaxed);
    if let Some(growth) = new_size.checked_sub(old_size) {
        LIVE_BYTES.fetch_add(growth as u64, Relaxed);
    } else {
        LIVE_BYTES.fetch_sub((old_size - new_size) as u64, Relaxed);
    }
}

pub fn report(ticks: usize) {
    let requests = REQUESTS.swap(0, Relaxed);
    let requested_bytes = REQUESTED_BYTES.swap(0, Relaxed);
    let live_bytes = LIVE_BYTES.load(Relaxed);
    tracing::info!(
        "alloc-stats ticks={ticks} requests={requests} requested_bytes={requested_bytes} live_bytes={live_bytes}"
    );
}

pub fn stage(name: &str) {
    let live_bytes = LIVE_BYTES.load(Relaxed);
    tracing::info!("alloc-stage name={name} live_bytes={live_bytes}");
}
