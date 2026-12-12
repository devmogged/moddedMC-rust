//! Stock pack server, shared by every pack.

#[cfg(not(feature = "perf-allocations"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(feature = "perf-allocations")]
const _KEEP_MIMALLOC_USED: usize = std::mem::size_of::<mimalloc::MiMalloc>();

#[cfg(all(target_os = "linux", target_env = "gnu", feature = "perf-allocations"))]
fn configure_allocator() {
    const M_TRIM_THRESHOLD: std::ffi::c_int = -1;
    const M_MMAP_THRESHOLD: std::ffi::c_int = -3;
    const M_ARENA_MAX: std::ffi::c_int = -8;
    unsafe extern "C" {
        fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
    }
    // SAFETY: Called once on the main thread before spawning worker threads; glibc `mallopt`
    // safely bounds per-thread arena proliferation and disables dynamic mmap-threshold growth
    // so large transient boot and chunk-generation buffers return directly to the OS on drop.
    unsafe {
        let _ = mallopt(M_ARENA_MAX, 4);
        let _ = mallopt(M_TRIM_THRESHOLD, 128 * 1024);
        let _ = mallopt(M_MMAP_THRESHOLD, 128 * 1024);
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu", feature = "perf-allocations"))]
fn trim_allocator() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> std::ffi::c_int;
    }
    // SAFETY: `malloc_trim(0)` is thread-safe in glibc and releases free top-of-arena pages
    // back to the kernel without invalidating any live allocations.
    unsafe {
        let _ = malloc_trim(0);
    }
}

fn main() {
    #[cfg(all(target_os = "linux", target_env = "gnu", feature = "perf-allocations"))]
    configure_allocator();

    let launch = pumpkin::Launch::default()
        .before_world_open(moddedmc_host::open_world)
        .on_server_created(|server| {
            if std::env::var_os("MODDEDMC_HARNESS_START_FROZEN").is_some_and(|value| value == "1") {
                server.tick_rate_manager.set_frozen(server, true);
            }
            moddedmc_host::attach(server);
            #[cfg(all(target_os = "linux", target_env = "gnu", feature = "perf-allocations"))]
            trim_allocator();
        });
    pumpkin::run(launch);
}
