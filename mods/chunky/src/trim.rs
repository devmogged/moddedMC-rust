use std::{
    collections::HashMap,
    io,
    sync::{
        Arc, Condvar, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use moddedmc_api::{
    abi::{REGION_STATUS_FULL, REGION_STATUS_PARTIAL},
    chunks::{ChunkTrim, Chunks},
};

use crate::{ChunkPos, Selection, lock, patterns};

static ACTIVE: LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = LazyLock::new(Default::default);
static DRAINED: Condvar = Condvar::new();

pub(super) fn active(world: &str) -> Option<Arc<AtomicBool>> {
    lock(&ACTIVE).get(world).cloned()
}

pub(super) fn stop_all() {
    let active = lock(&ACTIVE);
    for cancelled in active.values() {
        cancelled.store(true, Ordering::Relaxed);
    }
    drop(DRAINED.wait_while(active, |active| !active.is_empty()));
}

pub(super) fn start(
    chunks: Chunks,
    world: String,
    selection: Selection,
    inside: bool,
    bounds: ChunkTrim,
) -> io::Result<()> {
    let mut active = lock(&ACTIVE);
    if active.contains_key(&world) {
        return Err(io::Error::other("Trim is already active in that world."));
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    let job = Arc::clone(&cancelled);
    let dimension = world.clone();
    thread::Builder::new()
        .name("chunky-trim".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(|| {
                run(chunks, &dimension, selection, inside, bounds, &job)
            });
            match result {
                Ok(Ok(removed)) => moddedmc_api::info(&format!(
                    "[Chunky] Trim removed {removed} chunks in {dimension}."
                )),
                Ok(Err(error)) => {
                    moddedmc_api::warn(&format!("[Chunky] Trim stopped in {dimension}: {error}"))
                }
                Err(_) => moddedmc_api::error(&format!("[Chunky] Trim failed in {dimension}.")),
            }
            lock(&ACTIVE).remove(&dimension);
            DRAINED.notify_all();
        })?;
    active.insert(world, cancelled);
    Ok(())
}

fn run(
    chunks: Chunks,
    world: &str,
    selection: Selection,
    inside: bool,
    bounds: ChunkTrim,
    cancelled: &AtomicBool,
) -> io::Result<u64> {
    let regions = chunks
        .saved_regions(world)
        .ok_or_else(|| io::Error::other("region list unavailable"))?;
    let mut removed = 0;
    for (x, z) in regions {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let status = patterns::region_status(chunks, world, ChunkPos(x, z))
            .ok_or_else(|| io::Error::other("region status unavailable"))?;
        for (index, status) in status.into_iter().enumerate() {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(removed);
            }
            if !matches!(status, REGION_STATUS_FULL | REGION_STATUS_PARTIAL) {
                continue;
            }
            let pos = ChunkPos(x * 32 + (index % 32) as i32, z * 32 + (index / 32) as i32);
            if selection.contains(pos) != inside {
                continue;
            }
            let (send, recv) = mpsc::channel();
            if !chunks.trim_saved(world, pos.0, pos.1, bounds, move |deleted| {
                let _ = send.send(deleted);
            }) {
                return Err(io::Error::other(format!(
                    "world is busy or unavailable after removing {removed} chunks"
                )));
            }
            if recv.recv().map_err(io::Error::other)? {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

fn timed_amount(value: &str, units_per_second: u64) -> Option<u64> {
    let seconds = match value.as_bytes().last()?.to_ascii_lowercase() {
        b's' => 1,
        b'm' => 60,
        b'h' => 3600,
        b'd' => 86_400,
        _ if units_per_second != 1 => return unsigned_amount(value, 1),
        _ => return None,
    };
    unsigned_amount(&value[..value.len() - 1], seconds * units_per_second)
}

fn unsigned_amount(value: &str, scale: u64) -> Option<u64> {
    // TrimFilters.parseAmount requires a final digit. Rust would otherwise
    // accept "0." and arm an immediate trim for a mistyped "unmodified=0.s".
    if !value.as_bytes().last()?.is_ascii_digit() {
        return None;
    }
    let count = value.parse::<f64>().ok()? * scale as f64;
    (count.is_finite() && (0.0..=i64::MAX as f64).contains(&count)).then(|| count.round() as u64)
}

pub(super) fn filters(input: &str, now: SystemTime) -> Option<ChunkTrim> {
    let mut inhabited = None;
    let mut cutoff = None;
    for (index, token) in input.split_whitespace().enumerate() {
        match token.split_once('=') {
            Some((key, range)) if key.eq_ignore_ascii_case("inhabited") && inhabited.is_none() => {
                inhabited = Some(match range.split_once("..") {
                    Some(("", "")) => return None,
                    Some((min, max)) => (
                        if min.is_empty() {
                            0
                        } else {
                            timed_amount(min, 20)?
                        },
                        if max.is_empty() {
                            u64::MAX
                        } else {
                            timed_amount(max, 20)?
                        },
                    ),
                    None => (0, timed_amount(range, 20)?),
                });
            }
            Some((key, age)) if key.eq_ignore_ascii_case("unmodified") && cutoff.is_none() => {
                let now = now.duration_since(UNIX_EPOCH).ok()?.as_secs();
                cutoff = Some(now.saturating_sub(timed_amount(age, 1)?).max(1));
            }
            None if index == 0 => {
                let scale = match token.as_bytes().last()?.to_ascii_lowercase() {
                    b'c' => 16,
                    b'r' => 512,
                    b'k' => 1000,
                    _ => 1,
                };
                let digits = if scale == 1 {
                    token
                } else {
                    &token[..token.len() - 1]
                };
                // The shorthand uses Input.tryIntegerSuffixed, not the long
                // tick parser. Reject overflow rather than wrapping a bound
                // or silently widening the set of eligible chunks.
                let ticks = digits.parse::<i32>().ok()?.checked_mul(scale)?;
                inhabited = Some((0, u64::try_from(ticks).ok()?));
            }
            _ => return None,
        }
    }
    let (min_inhabited_ticks, max_inhabited_ticks) = inhabited.unwrap_or((0, u64::MAX));
    (min_inhabited_ticks <= max_inhabited_ticks).then_some(ChunkTrim {
        min_inhabited_ticks,
        max_inhabited_ticks,
        modified_at_or_before: cutoff.unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_fractional_durations_but_not_a_missing_final_digit() {
        let now = UNIX_EPOCH + std::time::Duration::from_secs(100);
        let trim = filters("inhabited=.5S..1.5m unmodified=1.5s", now).unwrap();
        assert_eq!(trim.min_inhabited_ticks, 10);
        assert_eq!(trim.max_inhabited_ticks, 1800);
        assert_eq!(trim.modified_at_or_before, 98);
        for malformed in ["inhabited=0.", "inhabited=..0.s", "unmodified=0.s"] {
            assert!(filters(malformed, now).is_none(), "{malformed}");
        }
    }

    #[test]
    fn distinguishes_legacy_integer_thresholds_from_explicit_long_ticks() {
        let legacy = filters("4194303r", UNIX_EPOCH).unwrap();
        assert_eq!(legacy.max_inhabited_ticks, 2_147_483_136);
        for overflow in ["4194304r", "2147483648", "-1"] {
            assert!(filters(overflow, UNIX_EPOCH).is_none(), "{overflow}");
        }
        let explicit = filters("inhabited=2147483648", UNIX_EPOCH).unwrap();
        assert_eq!(explicit.max_inhabited_ticks, 2_147_483_648);
    }
}
