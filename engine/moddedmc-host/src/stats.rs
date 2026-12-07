//! Tick-time percentiles and content-host stage timings for benchmarks.
//! Enabled by `MODDEDMC_TICK_STATS=<window ticks>`; logs one `tick-stats` and one
//! `host-stats` line per window.

use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Instant,
};

use pumpkin_core::{
    plugin::{
        BoxFuture, EventPriority, EventRwHandler, server::server_tick_end::ServerTickEndEvent,
    },
    server::Server,
};

/// Time spent in each content-host stage since the last report.
pub struct Timing {
    discover_ns: AtomicU64,
    collect_ns: AtomicU64,
    call_ns: AtomicU64,
    apply_ns: AtomicU64,
    entries: AtomicU64,
}

pub static TIMING: Timing = Timing {
    discover_ns: AtomicU64::new(0),
    collect_ns: AtomicU64::new(0),
    call_ns: AtomicU64::new(0),
    apply_ns: AtomicU64::new(0),
    entries: AtomicU64::new(0),
};

static MOD_TICKS: OnceLock<Vec<(&'static str, AtomicU64)>> = OnceLock::new();
static OVERLAY_NS: AtomicU64 = AtomicU64::new(0);

fn measure(counter: Option<&AtomicU64>, run: impl FnOnce()) {
    let Some(counter) = counter else { return run() };
    let start = Instant::now();
    run();
    counter.fetch_add(elapsed_ns(start), Relaxed);
}

pub fn mod_tick(owner: usize, run: impl FnOnce()) {
    measure(
        MOD_TICKS
            .get()
            .and_then(|mods| mods.get(owner))
            .map(|(_, ns)| ns),
        run,
    );
}

pub fn overlay_tick(run: impl FnOnce()) {
    measure(MOD_TICKS.get().map(|_| &OVERLAY_NS), run);
}

fn elapsed_ns(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

impl Timing {
    pub fn add_discover(&self, started: Instant) {
        self.discover_ns.fetch_add(elapsed_ns(started), Relaxed);
    }
    pub fn add_collect(&self, started: Instant, entries: usize) {
        self.collect_ns.fetch_add(elapsed_ns(started), Relaxed);
        self.entries.fetch_add(entries as u64, Relaxed);
    }
    pub fn add_call(&self, started: Instant) {
        self.call_ns.fetch_add(elapsed_ns(started), Relaxed);
    }
    pub fn add_apply(&self, started: Instant) {
        self.apply_ns.fetch_add(elapsed_ns(started), Relaxed);
    }
}

struct StatsHandler {
    window: usize,
    mods: &'static [(&'static str, AtomicU64)],
    samples: Mutex<Vec<i64>>,
}

pub fn attach(server: &Arc<Server>) {
    let Some(window) = std::env::var("MODDEDMC_TICK_STATS")
        .ok()
        .and_then(|v| v.parse().ok())
    else {
        return;
    };
    let mods = MOD_TICKS.get_or_init(|| {
        crate::lock(&crate::HOST.mods)
            .iter()
            .map(|entry| (entry.module.id, AtomicU64::new(0)))
            .collect()
    });
    let handler = StatsHandler {
        window,
        mods,
        samples: Mutex::new(Vec::with_capacity(window)),
    };
    server
        .plugin_manager
        .register_blocking::<ServerTickEndEvent, _>(Arc::new(handler), EventPriority::Lowest, None);
}

impl EventRwHandler<ServerTickEndEvent> for StatsHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut ServerTickEndEvent,
    ) -> BoxFuture<'a, ()> {
        let mut samples = self
            .samples
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        samples.push(event.duration_nanos);
        if samples.len() >= self.window {
            samples.sort_unstable();
            let ms = |percentile: usize| {
                let i = (samples.len() * percentile / 100).min(samples.len() - 1);
                samples[i] as f64 / 1e6
            };
            let mean = samples.iter().sum::<i64>() as f64 / samples.len() as f64 / 1e6;
            let per_tick = |ns: &AtomicU64| ns.swap(0, Relaxed) as f64 / samples.len() as f64 / 1e6;
            let callbacks: std::collections::BTreeMap<_, _> = self
                .mods
                .iter()
                .map(|(name, ns)| (*name, per_tick(ns)))
                .filter(|(_, ms)| *ms > 0.0)
                .collect();
            let content = serde_json::json!({
                "callbacks_ms_per_tick": callbacks,
                "overlays_ms_per_tick": per_tick(&OVERLAY_NS),
            });
            tracing::info!(
                "tick-stats ticks={} mean_ms={mean:.3} p50_ms={:.3} p95_ms={:.3} p99_ms={:.3} max_ms={:.3} content={content}",
                samples.len(),
                ms(50),
                ms(95),
                ms(99),
                ms(100)
            );
            let loaded_chunks: usize = server
                .worlds
                .load()
                .iter()
                .map(|world| world.level.loaded_chunk_count())
                .sum();
            tracing::info!(
                "host-stats per_tick_ms discover={:.3} collect={:.3} call={:.3} apply={:.3} entries_per_tick={:.0} loaded_chunks={loaded_chunks}",
                per_tick(&TIMING.discover_ns),
                per_tick(&TIMING.collect_ns),
                per_tick(&TIMING.call_ns),
                per_tick(&TIMING.apply_ns),
                TIMING.entries.swap(0, Relaxed) as f64 / samples.len() as f64
            );
            #[cfg(feature = "perf-allocations")]
            crate::allocations::report(samples.len());
            samples.clear();
        }
        Box::pin(async {})
    }
}
