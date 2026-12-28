//! Chunky-style world pregeneration through the moddedMC interfaces.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, LazyLock, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

mod config;
mod generation_map;
mod help;
mod notices;
mod patterns;
mod saved;
mod shapes;
#[cfg(test)]
mod traversal_tests;
mod trim;

use notices::Recipient;
use patterns::{RegionCache, RegionStep, Snapshot};
use shapes::Shape;

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    chunks::{self, Chunks},
    commands::{self, Argument, Branch, Commands, Node},
    content,
    effects::{self, Effects},
    entities::{self, Entities},
    lifecycle::{self, Lifecycle},
    world::{self, World},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ChunkPos(i32, i32);

/// Chunky's defaults: a 500 block square around 0, 0.
const DEFAULT_RADIUS: f64 = 500.0;
const PROGRESS_EVERY: Duration = Duration::from_secs(5);
const PLAYER_CHECK_EVERY: Duration = Duration::from_secs(3);
/// The world border's limit; nothing generates past it.
const MAX_RADIUS: f64 = 30_000_000.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pattern {
    #[default]
    Ring,
    Loop,
    Spiral,
    Concentric,
    Strip,
    Region,
    World,
    Csv,
    Legacy,
}

impl Pattern {
    const COMMANDS: [(&str, Self); 8] = [
        ("ring", Self::Ring),
        ("loop", Self::Loop),
        ("spiral", Self::Spiral),
        ("concentric", Self::Concentric),
        ("strip", Self::Strip),
        ("region", Self::Region),
        ("world", Self::World),
        ("csv", Self::Csv),
    ];

    const fn is_list(self) -> bool {
        matches!(self, Self::Csv | Self::World)
    }

    fn checkpoint_name(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Ring => "ring-64",
            _ => {
                Self::COMMANDS
                    .iter()
                    .find(|(_, pattern)| *pattern == self)
                    .unwrap()
                    .0
            }
        }
    }

    fn from_checkpoint(name: Option<&str>) -> Option<Self> {
        match name {
            None | Some("legacy") => Some(Self::Legacy),
            Some("ring-64") => Some(Self::Ring),
            Some(name) => Self::COMMANDS
                .iter()
                .find_map(|&(label, pattern)| (label == name).then_some(pattern)),
        }
    }
}

#[derive(Clone, Copy)]
struct Selection {
    center_x: f64,
    center_z: f64,
    radius: f64,
    radius_z: Option<f64>,
    shape: Shape,
    // An old checkpoint refers to the old one-chunk ring order, not Java's
    // 64-wide rings. Continue it in that order so no saved prefix is skipped.
    pattern: Pattern,
    rate_limit: u32,
    snapshot: Option<Snapshot>,
}

impl Default for Selection {
    fn default() -> Self {
        Self {
            center_x: 0.0,
            center_z: 0.0,
            radius: DEFAULT_RADIUS,
            radius_z: None,
            shape: Shape::Square,
            pattern: Pattern::Ring,
            rate_limit: 0,
            snapshot: None,
        }
    }
}

impl Selection {
    /// Chunky's `Selection.radiusChunksX`: the radius rounded up to whole chunks.
    fn radius_chunks(self) -> i32 {
        (self.radius / 16.0).ceil() as i32
    }

    fn radius_z(self) -> f64 {
        self.radius_z.unwrap_or(self.radius)
    }

    fn depth_chunks(self) -> i32 {
        (self.radius_z() / 16.0).ceil() as i32
    }

    /// New tasks count Z only when the selected shape actually uses it.
    fn exceeds_radius_limit(self, limit: f64) -> bool {
        self.radius > limit || (self.shape.uses_both_radii() && self.radius_z() > limit)
    }

    fn center_chunk(self) -> (i32, i32) {
        (self.center_x as i32 >> 4, self.center_z as i32 >> 4)
    }

    fn set_radii(&mut self, x: f64, z: f64) {
        self.radius = x;
        self.radius_z = (x != z).then_some(z);
        self.shape = match self.shape {
            Shape::Square | Shape::Rectangle if x == z => Shape::Square,
            Shape::Square | Shape::Rectangle => Shape::Rectangle,
            Shape::Circle | Shape::Ellipse if x == z => Shape::Circle,
            Shape::Circle | Shape::Ellipse => Shape::Ellipse,
            shape => shape,
        };
    }

    fn select_vanilla_border(&mut self, center_x: f64, center_z: f64, diameter: f64) {
        self.center_x = center_x;
        self.center_z = center_z;
        self.radius = (diameter / 2.0).clamp(0.0, MAX_RADIUS);
        self.radius_z = None;
    }

    fn effective_pattern(self) -> Pattern {
        // Chunky 1.5.123 handles World first. Two-axis shapes then use
        // Loop or Strip, even when the configured pattern is CSV.
        let preserve = matches!(self.pattern, Pattern::World | Pattern::Loop);
        if self.shape.uses_both_radii() && !preserve {
            Pattern::Strip
        } else {
            self.pattern
        }
    }

    fn ring_positions(self, ring: i32) -> impl Iterator<Item = ChunkPos> {
        let (cx, cz) = self.center_chunk();
        ring_chunks(cx, cz, ring)
            .filter(move |chunk| ring <= self.radius_chunks() && self.contains(*chunk))
    }

    /// Number of selected chunks inside the square ring `ring`, using this selection's shape.
    fn count_through(self, ring: i32) -> u64 {
        let ring = ring.clamp(0, self.radius_chunks());
        if self.shape == Shape::Square {
            let width = (2 * i64::from(ring) + 1) as u64;
            return width * width;
        }

        // Count rows inside the selection's full circle but bounded by this ring.
        let radius = i64::from(self.radius_chunks());
        let ring = i64::from(ring);
        let limit = (2 * radius + 1).pow(2);
        let mut x = radius;
        let mut count = (2 * ring + 1) as u64;
        for z in 1..=ring {
            while 4 * (x * x + z * z) > limit {
                x -= 1;
            }
            let span = x.min(ring);
            count += 2 * (2 * span + 1) as u64;
        }
        count
    }

    fn ring_for_index(self, index: u64) -> i32 {
        if index == 0 {
            return 0;
        }
        let mut low = 0;
        let mut high = self.radius_chunks();
        while low < high {
            let middle = low + (high - low) / 2;
            if self.count_through(middle) > index {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    }

    /// Start directly at a saved ring/index instead of iterating over every completed chunk.
    fn chunks_from(self, start: u64, total: u64) -> impl Iterator<Item = ChunkPos> {
        if self.pattern == Pattern::Region {
            return Box::new(self.region_chunks_from(start, total))
                as Box<dyn Iterator<Item = ChunkPos>>;
        }
        if self.pattern != Pattern::Legacy {
            return Box::new((start..total).map(move |index| self.pattern_position(index)))
                as Box<dyn Iterator<Item = ChunkPos>>;
        }
        let max_ring = self.radius_chunks();
        let first_ring = if start >= total {
            max_ring + 1
        } else {
            self.ring_for_index(start)
        };
        let before = if first_ring == 0 {
            0
        } else {
            self.count_through(first_ring - 1)
        };
        let offset = usize::try_from(start.saturating_sub(before)).unwrap_or(usize::MAX);
        Box::new(
            self.ring_positions(first_ring)
                .skip(offset)
                .chain((first_ring + 1..=max_ring).flat_map(move |ring| self.ring_positions(ring))),
        )
    }

    fn pattern_position(self, index: u64) -> ChunkPos {
        let radius = i64::from(self.radius_chunks());
        let width = 2 * radius + 1;
        let depth_radius = if self.pattern == Pattern::Loop || self.shape.uses_both_radii() {
            i64::from(self.depth_chunks())
        } else {
            radius
        };
        let depth = 2 * depth_radius + 1;
        let step = index as i64;
        let (x, z) = match self.pattern {
            Pattern::Loop => (step / depth - radius, step % depth - depth_radius),
            Pattern::Strip => {
                let strip = step / (64 * depth) * 64;
                let offset = step % (64 * depth);
                let strip_width = (width - strip).min(64);
                (
                    strip + offset % strip_width - radius,
                    offset / strip_width - depth_radius,
                )
            }
            Pattern::Spiral | Pattern::Concentric => concentric_position(index),
            Pattern::Ring => return self.release_position(index),
            Pattern::Legacy | Pattern::Region | Pattern::World | Pattern::Csv => {
                unreachable!("uses a separate iterator")
            }
        };
        let (cx, cz) = self.center_chunk();
        ChunkPos(cx + x as i32, cz + z as i32)
    }

    fn region_chunks_from(self, start: u64, total: u64) -> impl Iterator<Item = ChunkPos> {
        let (cx, cz) = self.center_chunk();
        let (rx, rz) = (cx >> 5, cz >> 5);
        let radius = self.radius_chunks();
        let (min_x, max_x, min_z, max_z) = (cx - radius, cx + radius, cz - radius, cz + radius);
        let region_radius = (radius + 31) / 32;
        let area_through = |ring: i32| {
            let width =
                (max_x.min(((rx + ring) << 5) + 31) - min_x.max((rx - ring) << 5) + 1) as u64;
            let depth =
                (max_z.min(((rz + ring) << 5) + 31) - min_z.max((rz - ring) << 5) + 1) as u64;
            width * depth
        };
        let mut low = 0;
        let mut high = region_radius;
        while low < high {
            let middle = low + (high - low) / 2;
            if area_through(middle) > start {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        let mut skip = if low == 0 {
            start
        } else {
            start - area_through(low - 1)
        };
        let first = if low == 0 {
            0
        } else {
            (2 * i64::from(low) - 1).pow(2) as u64
        };
        let last = (2 * i64::from(region_radius) + 1).pow(2) as u64;
        (first..last)
            .flat_map(move |index| {
                let (dx, dz) = concentric_position(index);
                let x = (rx + dx as i32) << 5;
                let z = (rz + dz as i32) << 5;
                let (first_x, first_z) = (x.max(min_x), z.max(min_z));
                let width = ((x + 31).min(max_x) - first_x + 1).max(0) as u64;
                let depth = ((z + 31).min(max_z) - first_z + 1).max(0) as u64;
                let size = width * depth;
                let offset = skip.min(size);
                skip -= offset;
                (offset..size).map(move |index| {
                    let (dx, dz) = if size == 1024 {
                        hilbert_offset(index as i32)
                    } else {
                        ((index / depth) as i32, (index % depth) as i32)
                    };
                    ChunkPos(first_x + dx, first_z + dz)
                })
            })
            .take(usize::try_from(total - start).unwrap_or(usize::MAX))
    }

    /// Default RingChunkIterator: a row-major central square followed by
    /// 64-chunk-wide bands, each traversed in two mirrored halves.
    fn release_position(self, index: u64) -> ChunkPos {
        let radius = i64::from(self.radius_chunks());
        let index = index as i64;
        let width = |outer: i64| 2 * outer + 1;
        let central = radius.min(31);
        let center_count = width(central).pow(2);
        let (dx, dz) = if index < center_count {
            (
                index % width(central) - central,
                index / width(central) - central,
            )
        } else {
            let completed = ((index as u64).isqrt() as i64 - 1) / 2;
            let inner = 31 + ((completed - 31) / 64) * 64;
            let outer = radius.min(inner + 64);
            let length = outer - inner;
            let side = width(outer);
            let band_count = side.pow(2) - width(inner).pow(2);
            let current = index - width(inner).pow(2);
            let mirrored = current >= band_count / 2;
            let step = if mirrored {
                current - band_count / 2
            } else {
                current
            };
            let sign = if mirrored { -1 } else { 1 };
            let first_side = side * length;
            if step < first_side {
                (
                    sign * (step / length - outer),
                    sign * (-inner - 1 - step % length),
                )
            } else {
                let turn = step - first_side;
                (
                    sign * (inner + 1 + turn % length),
                    sign * (turn / length - inner),
                )
            }
        };
        let (cx, cz) = self.center_chunk();
        ChunkPos(cx + dx as i32, cz + dz as i32)
    }

    fn in_bounds(self, chunk: ChunkPos) -> bool {
        let (cx, cz) = self.center_chunk();
        chunk.0.abs_diff(cx) <= self.radius_chunks() as u32
            && chunk.1.abs_diff(cz) <= self.depth_chunks() as u32
    }

    fn contains(self, chunk: ChunkPos) -> bool {
        let (cx, cz) = self.center_chunk();
        let rx = self.radius_chunks();
        let rz = if self.shape.uses_both_radii() {
            self.depth_chunks()
        } else {
            rx
        };
        let dx = i64::from(chunk.0) - i64::from(cx);
        let dz = i64::from(chunk.1) - i64::from(cz);
        dx.abs() <= i64::from(rx)
            && dz.abs() <= i64::from(rz)
            && self.shape.contains(
                dx as f64 / (f64::from(rx) + 0.5),
                dz as f64 / (f64::from(rz) + 0.5),
            )
    }

    fn total(self) -> u64 {
        if self.pattern.is_list() {
            self.snapshot.map_or(0, |snapshot| snapshot.total)
        } else if self.pattern == Pattern::Legacy {
            self.count_through(self.radius_chunks())
        } else {
            let depth = if self.pattern == Pattern::Loop || self.shape.uses_both_radii() {
                self.depth_chunks()
            } else {
                self.radius_chunks()
            };
            ((2 * i64::from(self.radius_chunks()) + 1) * (2 * i64::from(depth) + 1)) as u64
        }
    }
}

// Both upstream center-out patterns visit the east edge first and end each
// perimeter at its southeast corner.
fn concentric_position(index: u64) -> (i64, i64) {
    if index == 0 {
        return (0, 0);
    }
    let ring = (index.isqrt() as i64 + 1) / 2;
    let side = ring * 2;
    let offset = index as i64 - (side - 1).pow(2);
    match offset / side {
        0 => (ring, ring - 1 - offset),
        1 => (ring - 1 - offset % side, -ring),
        2 => (-ring, -ring + 1 + offset % side),
        _ => (-ring + 1 + offset % side, ring),
    }
}

// Chunky's full regions use a Hilbert curve. Partial regions use loop order.
fn hilbert_offset(mut index: i32) -> (i32, i32) {
    let (mut x, mut z) = (0, 0);
    for scale in [1, 2, 4, 8, 16] {
        let rx = (index / 2) & 1;
        let rz = (index ^ rx) & 1;
        if rz == 0 {
            if rx == 1 {
                x = scale - 1 - x;
                z = scale - 1 - z;
            }
            std::mem::swap(&mut x, &mut z);
        }
        x += scale * rx;
        z += scale * rz;
        index /= 4;
    }
    (x, z)
}

/// The square ring `ring` chunks away from (cx, cz), walked once.
fn ring_chunks(cx: i32, cz: i32, ring: i32) -> Box<dyn Iterator<Item = ChunkPos> + Send> {
    if ring == 0 {
        return Box::new(std::iter::once(ChunkPos(cx, cz)));
    }
    let (lo_x, hi_x, lo_z, hi_z) = (cx - ring, cx + ring, cz - ring, cz + ring);
    let top = (lo_x..=hi_x).map(move |x| ChunkPos(x, lo_z));
    let right = (lo_z + 1..=hi_z).map(move |z| ChunkPos(hi_x, z));
    let bottom = (lo_x..hi_x).rev().map(move |x| ChunkPos(x, hi_z));
    let left = (lo_z + 1..hi_z).rev().map(move |z| ChunkPos(lo_x, z));
    Box::new(top.chain(right).chain(bottom).chain(left))
}

struct Task {
    world: String,
    selection: Selection,
    total: AtomicU64,
    rate_limit: AtomicU32,
    done: AtomicU64,
    /// Chunks a resumed task counted before the restart; not part of this run's rate.
    resumed_at: u64,
    paused: AtomicBool,
    paused_for_players: AtomicBool,
    cancelled: AtomicBool,
    /// The server is stopping: end the run but keep the saved task.
    stopping: AtomicBool,
    events: Sender<Event>,
    checkpoint: Mutex<()>,
    owner: Mutex<Option<Recipient>>,
    snapshot: OnceLock<Snapshot>,
    started: Instant,
    /// Last chunk handed out, for the progress line.
    current: Mutex<ChunkPos>,
}

impl Task {
    fn progress(&self) -> (u64, f64, f64, f64) {
        let done = self.done.load(Relaxed);
        let total = self.total.load(Relaxed);
        let percent = if total == 0 {
            100.0
        } else {
            done as f64 * 100.0 / total as f64
        };
        let elapsed = self.started.elapsed().as_secs_f64().max(0.001);
        let rate = done.saturating_sub(self.resumed_at) as f64 / elapsed;
        let eta = if rate > 0.0 {
            (total.saturating_sub(done)) as f64 / rate
        } else {
            0.0
        };
        (done, percent, eta, rate)
    }

    fn progress_line(&self, state: &str) -> String {
        let (done, percent, eta, rate) = self.progress();
        let current = *lock(&self.current);
        let limit = rate_limit_suffix(self.rate_limit.load(Relaxed));
        format!(
            "[Chunky] Task {state} for {}. Processed: {done} chunks ({percent:.2}%), ETA: {}, Rate: {rate:.1} cps, Current: {}, {}{limit}",
            self.world,
            clock(eta),
            current.0,
            current.1
        )
    }
}

fn clock(secs: f64) -> String {
    let secs = secs as u64;
    format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// One command selection, shared across dimensions as in Chunky.
#[derive(Clone, Default)]
struct CommandSelection {
    selection: Selection,
    csv_name: Option<String>,
}

static COMMAND_SELECTION: LazyLock<Mutex<CommandSelection>> = LazyLock::new(Default::default);

struct Tasks {
    stopping: bool,
    running: HashMap<String, Arc<Task>>,
}

static TASKS: LazyLock<Mutex<Tasks>> = LazyLock::new(|| {
    Mutex::new(Tasks {
        stopping: false,
        running: HashMap::new(),
    })
});
static DRAINED: Condvar = Condvar::new();

enum Event {
    Region(Option<Box<[u8; 1024]>>),
    Chunk {
        index: u64,
        pos: ChunkPos,
        generated: bool,
    },
    Checkpoint,
    Wake,
}

fn launch(chunks: Chunks, world: &str, saved: SavedTask, csv_name: Option<String>) -> bool {
    let SavedTask {
        selection,
        done: skip,
        owner,
    } = saved;
    if trim::active(world).is_some() {
        return false;
    }
    let Ok(tickets) = chunks::require_tickets(env!("CARGO_PKG_NAME")) else {
        return false;
    };
    let mut tasks = lock(&TASKS);
    if tasks.stopping || tasks.running.contains_key(world) {
        return false;
    }
    let (events, receive) = mpsc::channel();
    let task = Arc::new(Task {
        world: world.to_owned(),
        selection,
        total: AtomicU64::new(selection.total()),
        rate_limit: AtomicU32::new(selection.rate_limit),
        done: AtomicU64::new(skip),
        resumed_at: skip,
        paused: AtomicBool::new(false),
        paused_for_players: AtomicBool::new(false),
        cancelled: AtomicBool::new(false),
        stopping: AtomicBool::new(false),
        events,
        checkpoint: Mutex::new(()),
        owner: Mutex::new(owner),
        snapshot: OnceLock::new(),
        started: Instant::now(),
        current: Mutex::new({
            let (x, z) = selection.center_chunk();
            ChunkPos(x, z)
        }),
    });
    let worker = task.clone();
    if let Err(err) = thread::Builder::new().name("chunky".into()).spawn(move || {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(chunks, tickets, &worker, &receive, csv_name.as_deref())
        }))
        .is_err()
        {
            moddedmc_api::error(&format!("[Chunky] Task panicked for {}.", worker.world));
        }
        lock(&TASKS).running.remove(&worker.world);
        DRAINED.notify_all();
    }) {
        moddedmc_api::warn(&format!("[Chunky] can't start the task for {world}: {err}"));
        return false;
    }
    tasks.running.insert(world.to_owned(), task);
    true
}

#[cfg(test)]
#[test]
fn selecting_the_vanilla_border_preserves_shape_and_replaces_radii() {
    let mut selection = Selection {
        center_x: -16.,
        center_z: 32.,
        radius: 32.,
        radius_z: Some(16.),
        shape: Shape::Ellipse,
        ..Selection::default()
    };
    assert!(!selection.contains(ChunkPos(1, 4)));

    selection.select_vanilla_border(-16., 32., 64.);
    assert_eq!(selection.center_chunk(), (-1, 2));
    assert_eq!(selection.radius, 32.);
    assert!(selection.radius_z.is_none());
    assert_eq!(selection.shape, Shape::Ellipse);
    assert!(selection.contains(ChunkPos(-1, 4)));
    let mut square = Selection::default();
    square.select_vanilla_border(-16., 32., 64.);
    assert_eq!(square.shape, Shape::Square);
    for corner in [
        ChunkPos(-3, 0),
        ChunkPos(-3, 4),
        ChunkPos(1, 0),
        ChunkPos(1, 4),
    ] {
        assert!(!selection.contains(corner));
        assert!(square.contains(corner));
    }
    assert!(!selection.contains(ChunkPos(2, 4)));
    assert!(!selection.contains(ChunkPos(1, 5)));
    assert!(!square.contains(ChunkPos(2, 4)));
    assert!(!square.contains(ChunkPos(1, 5)));
    assert_eq!(square.total(), 25);
    assert_eq!(selection.total(), 25);
}

#[cfg(test)]
#[test]
fn host_radius_limit_checks_both_active_axes_only() {
    for (_, shape) in Shape::NAMES {
        let selection = Selection {
            radius: 16.,
            radius_z: Some(33.),
            shape,
            ..Selection::default()
        };
        assert_eq!(
            selection.exceeds_radius_limit(32.),
            matches!(shape, Shape::Rectangle | Shape::Ellipse),
            "{shape:?}"
        );
        assert!(
            !Selection {
                radius: 32.,
                radius_z: Some(32.),
                ..selection
            }
            .exceeds_radius_limit(32.)
        );
        assert!(
            Selection {
                radius: 33.,
                radius_z: Some(16.),
                ..selection
            }
            .exceeds_radius_limit(32.)
        );
        assert!(
            !Selection {
                radius: 32.,
                radius_z: None,
                ..selection
            }
            .exceeds_radius_limit(32.)
        );
    }
}

fn task_file_name(world: &str) -> String {
    let encoded = world
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join("");
    format!("{encoded}.properties")
}

fn task_file(world: &str) -> PathBuf {
    moddedmc_api::data_dir()
        .join("tasks")
        .join(task_file_name(world))
}

/// Older checkpoints used the dimension name with `:` replaced by `_`.
/// Accept safe legacy paths once, then move the checkpoint to its encoded name.
fn legacy_task_name(world: &str) -> Option<String> {
    if world.contains('\\')
        || world
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    if let Some((namespace, path)) = world.split_once(':')
        && (namespace.is_empty()
            || namespace.contains('/')
            || path.is_empty()
            || path.contains(':'))
    {
        return None;
    }
    let stem = world.replace(':', "_");
    // Before the first '/', any interior underscore can be the old namespace
    // separator. With no world identity in the checkpoint body, do not guess
    // which of two possible dimensions owns it (including during cancellation).
    let first = stem.split('/').next()?;
    let possible_separators = first
        .bytes()
        .enumerate()
        .filter(|&(i, byte)| byte == b'_' && i > 0 && i + 1 < first.len())
        .count();
    let expected = usize::from(world.contains(':'));
    (possible_separators == expected).then(|| format!("{stem}.properties"))
}

fn legacy_task_file(world: &str) -> Option<PathBuf> {
    let name = legacy_task_name(world)?;
    Some(moddedmc_api::data_dir().join("tasks").join(name))
}

struct SavedTask {
    selection: Selection,
    done: u64,
    owner: Option<Recipient>,
}

/// Optional recipient metadata never changes a checkpoint's completed prefix.
fn task_text(saved: SavedTask) -> String {
    let SavedTask {
        selection: s,
        done,
        owner,
    } = saved;
    let owner = owner.map_or_else(String::new, |id| {
        format!("owner-uuid={:032x}\n", u128::from_be_bytes(id))
    });
    let radius_z = s
        .radius_z
        .map_or_else(String::new, |z| format!("radius-z={z}\n"));
    let snapshot = s.snapshot.map_or_else(String::new, |snapshot| {
        format!(
            "snapshot={:016x}\nsnapshot-total={}\n",
            snapshot.id, snapshot.total
        )
    });
    format!(
        "center-x={}
center-z={}
radius={}
{radius_z}shape={}
order={}
rate-limit={}
chunks={done}
{snapshot}{owner}",
        s.center_x,
        s.center_z,
        s.radius,
        s.shape.name(),
        s.pattern.checkpoint_name(),
        s.rate_limit
    )
}

fn parse_task(text: &str) -> Option<SavedTask> {
    let mut fields = BTreeMap::new();
    for (name, value) in text.lines().filter_map(|line| line.trim().split_once('=')) {
        // Unfamiliar extension keys are harmless. Known fields must be unique.
        if matches!(
            name,
            "center-x"
                | "center-z"
                | "radius"
                | "radius-z"
                | "shape"
                | "order"
                | "rate-limit"
                | "chunks"
                | "snapshot"
                | "snapshot-total"
                | "owner-uuid"
        ) && fields.insert(name, value.trim()).is_some()
        {
            return None;
        }
    }
    let value = |key: &str| fields.get(key).copied();
    let number = |key: &str| bounded_number(value(key)?.parse().ok()?);
    let pattern = Pattern::from_checkpoint(value("order"))?;
    let shape = Shape::parse(value("shape")?)?;
    let radius_z = if value("radius-z").is_some() {
        Some(number("radius-z").filter(|value| *value >= 0.0)?)
    } else {
        None
    };
    if pattern == Pattern::Legacy
        && (radius_z.is_some() || !matches!(shape, Shape::Square | Shape::Circle))
    {
        return None;
    }
    let snapshot = if pattern.is_list() {
        Some(Snapshot {
            id: u64::from_str_radix(value("snapshot")?, 16).ok()?,
            total: value("snapshot-total")?.parse().ok()?,
        })
    } else {
        None
    };
    let selection = Selection {
        snapshot,
        center_x: number("center-x")?,
        center_z: number("center-z")?,
        radius: number("radius").filter(|value| *value >= 0.0)?,
        radius_z,
        shape,
        pattern,
        rate_limit: value("rate-limit")
            .unwrap_or("0")
            .parse()
            .ok()
            .filter(|&rate| rate <= i32::MAX as u32)?,
    };
    // These iterators traverse a square based on radius X; an unequal active
    // Z would give them a different total. New tasks use Strip instead, but
    // keep equal rounded radii and historical inactive Z values as written.
    if shape.uses_both_radii()
        && matches!(
            pattern,
            Pattern::Ring | Pattern::Spiral | Pattern::Concentric | Pattern::Region
        )
        && selection.radius_chunks() != selection.depth_chunks()
    {
        return None;
    }
    let done = value("chunks")?.parse::<u64>().ok()?;
    let owner = value("owner-uuid")
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|s| u128::from_str_radix(s, 16).ok())
        .map(u128::to_be_bytes);
    (done <= selection.total()).then_some(SavedTask {
        selection,
        done,
        owner,
    })
}

fn read_task(world: &str) -> Option<SavedTask> {
    read_task_at(&task_file(world), || legacy_task_file(world))
}

fn read_task_at(
    file: &std::path::Path,
    legacy_path: impl FnOnce() -> Option<PathBuf>,
) -> Option<SavedTask> {
    match fs::read_to_string(file) {
        Ok(text) => parse_task(&text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            read_legacy_task(file, &legacy_path()?)
        }
        Err(_) => None,
    }
}

fn read_legacy_task(file: &Path, legacy: &Path) -> Option<SavedTask> {
    let text = fs::read_to_string(legacy).ok()?;
    // Only move a checkpoint once it passes structural checks. Otherwise a
    // read-only progress query could promote a malformed legacy file.
    let saved = parse_task(&text)?;
    promote_legacy_task(file, legacy);
    Some(saved)
}

fn promote_legacy_task(file: &Path, legacy: &Path) {
    if let Some(parent) = file.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::rename(legacy, file);
}

/// Only an exact missing path is absence; refuse nonregular entries without
/// following their final symlink or confusing a read failure with no checkpoint.
fn regular_checkpoint_exists(file: &Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(file) {
        Ok(metadata) if metadata.is_file() => Ok(true),
        Ok(_) => Err(std::io::Error::other("checkpoint is not a regular file")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn read_regular_checkpoint(file: &Path) -> std::io::Result<Option<SavedTask>> {
    if !regular_checkpoint_exists(file)? {
        return Ok(None);
    }
    parse_task(&fs::read_to_string(file)?)
        .map(Some)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid checkpoint"))
}

/// START must distinguish an unreadable checkpoint from an absent checkpoint.
/// Keep the existing primary precedence and promote valid, unambiguous legacy
/// files only during capture, never during the final confirmation comparison.
fn start_checkpoint_at(
    file: &Path,
    legacy: Option<&Path>,
    promote_legacy: bool,
) -> std::io::Result<Option<String>> {
    if let Some(saved) = read_regular_checkpoint(file)? {
        return Ok(Some(task_text(saved)));
    }
    if let Some(legacy) = legacy
        && let Some(saved) = read_regular_checkpoint(legacy)?
    {
        if promote_legacy {
            promote_legacy_task(file, legacy);
        }
        return Ok(Some(task_text(saved)));
    }
    Ok(None)
}

fn start_checkpoint(dimension: &str) -> std::io::Result<Option<String>> {
    start_checkpoint_at(
        &task_file(dimension),
        legacy_task_file(dimension).as_deref(),
        true,
    )
}

fn start_checkpoint_matches(expected: Option<&str>, file: &Path, legacy: Option<&Path>) -> bool {
    // A late arrival is not the previously captured absence. Do not read or
    // migrate it while rejecting that stale start request.
    if expected.is_none() {
        return matches!(regular_checkpoint_exists(file), Ok(false))
            && legacy.is_none_or(|path| matches!(regular_checkpoint_exists(path), Ok(false)));
    }
    start_checkpoint_at(file, legacy, false).is_ok_and(|actual| actual.as_deref() == expected)
}

#[cfg(test)]
#[test]
fn legacy_checkpoint_is_only_promoted_after_validation() {
    let base = std::env::temp_dir().join(format!(
        "chunky-legacy-checkpoint-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&base).unwrap();
    let primary = base.join("encoded.properties");
    let legacy = base.join("minecraft_overworld.properties");
    let read = || read_task_at(&primary, || Some(legacy.clone()));
    fs::write(&legacy, "chunks=broken\n").unwrap();
    assert!(read().is_none());
    assert!(!primary.exists());
    assert_eq!(fs::read_to_string(&legacy).unwrap(), "chunks=broken\n");

    let valid = task_text(SavedTask {
        selection: Selection::default(),
        done: 3,
        owner: Some([9; 16]),
    });
    let ambiguous = format!("{valid}chunks=4\n");
    fs::write(&legacy, &ambiguous).unwrap();
    assert!(read().is_none());
    assert!(!primary.exists());
    assert_eq!(fs::read_to_string(&legacy).unwrap(), ambiguous);

    // An unfamiliar extension may be repeated without changing old work.
    fs::write(&legacy, format!("{valid}extension=1\nextension=2\n")).unwrap();
    let saved = read().unwrap();
    assert_eq!(saved.done, 3);
    assert!(!legacy.exists());
    fs::remove_file(&primary).unwrap();

    fs::write(&legacy, &valid).unwrap();
    fs::write(&primary, "chunks=bad-current\n").unwrap();
    assert!(read().is_none());
    assert_eq!(
        fs::read_to_string(&primary).unwrap(),
        "chunks=bad-current\n"
    );
    assert_eq!(fs::read_to_string(&legacy).unwrap(), valid);

    fs::remove_file(&primary).unwrap();
    let saved = read().unwrap();
    assert_eq!(saved.done, 3);
    assert_eq!(saved.owner, Some([9; 16]));
    assert_eq!(fs::read_to_string(&primary).unwrap(), valid);
    assert!(!legacy.exists());
    fs::remove_file(&primary).unwrap();
    fs::remove_dir(&base).unwrap();
}

#[cfg(test)]
#[test]
fn start_refuses_unverified_checkpoints_and_late_arrivals() {
    let base = std::env::temp_dir().join(format!(
        "chunky-start-checkpoint-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&base).unwrap();
    let primary = base.join(task_file_name("minecraft:overworld"));
    let legacy = base.join(legacy_task_name("minecraft:overworld").unwrap());
    let read = || start_checkpoint_at(&primary, Some(&legacy), true);
    let initial = read().unwrap();
    assert!(initial.is_none());
    assert!(start_checkpoint_matches(
        initial.as_deref(),
        &primary,
        Some(&legacy)
    ));

    // A malformed file appearing after the initial capture is not absence.
    let malformed = b"chunks=broken\n";
    fs::write(&primary, malformed).unwrap();
    assert!(read().is_err());
    assert!(!start_checkpoint_matches(
        initial.as_deref(),
        &primary,
        Some(&legacy)
    ));
    assert_eq!(fs::read(&primary).unwrap().as_slice(), malformed);

    // Primary precedence also keeps an otherwise valid legacy checkpoint
    // from being silently promoted over a malformed primary checkpoint.
    let valid = task_text(SavedTask {
        selection: Selection::default(),
        done: 3,
        owner: Some([9; 16]),
    });
    fs::write(&legacy, &valid).unwrap();
    assert!(read().is_err());
    assert_eq!(fs::read(&primary).unwrap().as_slice(), malformed);
    assert_eq!(fs::read_to_string(&legacy).unwrap(), valid);
    fs::remove_file(&primary).unwrap();
    assert!(!start_checkpoint_matches(
        initial.as_deref(),
        &primary,
        Some(&legacy)
    ));
    assert!(!primary.exists());
    assert_eq!(fs::read_to_string(&legacy).unwrap(), valid);

    // A valid legacy checkpoint retains the existing promotion and requires
    // confirmation; a newly appeared valid checkpoint fails an old capture.
    let expected = read().unwrap();
    assert_eq!(expected.as_deref(), Some(valid.as_str()));
    assert!(!legacy.exists());
    assert_eq!(fs::read_to_string(&primary).unwrap(), valid);
    assert!(start_checkpoint_matches(
        expected.as_deref(),
        &primary,
        Some(&legacy)
    ));
    assert!(!start_checkpoint_matches(
        initial.as_deref(),
        &primary,
        Some(&legacy)
    ));
    fs::remove_file(&primary).unwrap();

    // A changed valid legacy file after a previous parsed capture must not
    // be migrated as a side effect of rejecting the stale confirmation.
    let changed = task_text(SavedTask {
        selection: Selection::default(),
        done: 4,
        owner: Some([9; 16]),
    });
    fs::write(&legacy, &changed).unwrap();
    assert!(!start_checkpoint_matches(
        expected.as_deref(),
        &primary,
        Some(&legacy)
    ));
    assert!(!primary.exists());
    assert_eq!(fs::read_to_string(&legacy).unwrap(), changed);
    fs::remove_file(&legacy).unwrap();

    fs::write(&legacy, malformed).unwrap();
    assert!(read().is_err());
    assert!(!start_checkpoint_matches(
        initial.as_deref(),
        &primary,
        Some(&legacy)
    ));
    assert!(!primary.exists());
    assert_eq!(fs::read(&legacy).unwrap().as_slice(), malformed);
    fs::remove_file(&legacy).unwrap();
    fs::create_dir(&primary).unwrap();
    assert!(read().is_err());
    assert!(!start_checkpoint_matches(
        initial.as_deref(),
        &primary,
        Some(&legacy)
    ));
    fs::remove_dir(&primary).unwrap();

    #[cfg(unix)]
    {
        // Even a link to a parseable checkpoint is not a regular task file.
        let linked = base.join("linked-target");
        fs::write(&linked, &valid).unwrap();
        std::os::unix::fs::symlink(&linked, &primary).unwrap();
        assert!(read().is_err());
        assert!(!start_checkpoint_matches(
            initial.as_deref(),
            &primary,
            Some(&legacy)
        ));
        assert_eq!(fs::read_to_string(&linked).unwrap(), valid);
        assert!(fs::symlink_metadata(&primary).unwrap().is_symlink());
        fs::remove_file(&primary).unwrap();
        fs::remove_file(&linked).unwrap();

        // A broken legacy symlink is neither absence nor a valid task.
        let target = base.join("missing-target");
        std::os::unix::fs::symlink(&target, &legacy).unwrap();
        assert!(read().is_err());
        assert!(!start_checkpoint_matches(
            initial.as_deref(),
            &primary,
            Some(&legacy)
        ));
        assert!(!target.exists());
        assert!(fs::symlink_metadata(&legacy).unwrap().is_symlink());
        fs::remove_file(&legacy).unwrap();
    }
    assert!(start_checkpoint_matches(
        initial.as_deref(),
        &primary,
        Some(&legacy)
    ));
    fs::remove_dir(&base).unwrap();
}

#[cfg(test)]
#[test]
fn checkpoint_rejects_duplicate_traversal_and_list_snapshot_fields() {
    let selection = Selection {
        pattern: Pattern::Csv,
        snapshot: Some(Snapshot { id: 7, total: 9 }),
        ..Selection::default()
    };
    let text = task_text(SavedTask {
        selection,
        done: 4,
        owner: Some([9; 16]),
    });
    for conflicting in [
        "chunks=5",
        "order=world",
        "snapshot=0000000000000008",
        "snapshot-total=10",
        "owner-uuid=08080808080808080808080808080808",
        "radius-z=14\nradius-z=16",
    ] {
        assert!(parse_task(&format!("{text}{conflicting}\n")).is_none());
    }
    let saved = parse_task(&text).unwrap();
    let snapshot = saved.selection.snapshot.unwrap();
    assert_eq!((saved.done, snapshot.id, snapshot.total), (4, 7, 9));
    assert_eq!(saved.owner, Some([9; 16]));
}

#[cfg(test)]
#[test]
fn checkpoint_rejects_unequal_active_chunk_radii_for_square_traversals() {
    // At index 3969, a 31-chunk Ring has exhausted its central square.
    // The malformed 31-by-32 selection reports 4095 positions, so the old
    // reader allowed release_position(3969) to enter a zero-width band.
    let checkpoint = |selection, done| {
        task_text(SavedTask {
            selection,
            done,
            owner: None,
        })
    };
    for shape in [Shape::Rectangle, Shape::Ellipse] {
        for pattern in [
            Pattern::Ring,
            Pattern::Spiral,
            Pattern::Concentric,
            Pattern::Region,
        ] {
            let unequal = Selection {
                radius: 496.0,
                radius_z: Some(512.0),
                shape,
                pattern,
                ..Selection::default()
            };
            assert_eq!(unequal.total(), 4095);
            assert_eq!(unequal.radius_chunks(), 31);
            assert_eq!(unequal.depth_chunks(), 32);
            assert!(parse_task(&checkpoint(unequal, 3969)).is_none());
            assert!(parse_task(&checkpoint(unequal, 0)).is_none());
            let narrower = Selection {
                radius_z: Some(480.0),
                ..unequal
            };
            assert!(parse_task(&checkpoint(narrower, 0)).is_none());

            // Raw radii may differ without changing the rounded traversal.
            let equal = Selection {
                radius_z: Some(481.0),
                ..unequal
            };
            let saved = parse_task(&checkpoint(equal, 3968)).unwrap();
            assert_eq!(saved.selection.radius_z, Some(481.0));
            assert_eq!(saved.selection.pattern, pattern);
            assert_eq!(saved.selection.total(), 3969);
            let remaining: Vec<_> = saved
                .selection
                .chunks_from(saved.done, saved.selection.total())
                .collect();
            assert_eq!(remaining.len(), 1);
            assert!(saved.selection.in_bounds(remaining[0]));
        }
    }
}

#[cfg(test)]
#[test]
fn checkpoint_preserves_supported_two_axis_and_inactive_z_traversals() {
    let checkpoint = |selection| {
        parse_task(&task_text(SavedTask {
            selection,
            done: 1,
            owner: None,
        }))
        .unwrap()
    };
    let selection = Selection {
        radius: 16.0,
        radius_z: Some(32.0),
        shape: Shape::Rectangle,
        ..Selection::default()
    };
    for pattern in [Pattern::Loop, Pattern::Strip] {
        let saved = checkpoint(Selection {
            pattern,
            ..selection
        });
        let positions: std::collections::HashSet<_> = saved
            .selection
            .chunks_from(saved.done, saved.selection.total())
            .collect();
        assert_eq!(saved.selection.total(), 15);
        assert_eq!(positions.len(), 14);
        assert!(positions.iter().all(|&pos| saved.selection.contains(pos)));
    }
    for pattern in [Pattern::World, Pattern::Csv] {
        let saved = checkpoint(Selection {
            pattern,
            snapshot: Some(Snapshot { id: 7, total: 9 }),
            ..selection
        });
        assert_eq!(saved.selection.snapshot.unwrap().total, 9);
        assert_eq!(saved.done, 1);
    }
    let inactive = checkpoint(Selection {
        shape: Shape::Circle,
        pattern: Pattern::Ring,
        ..selection
    });
    assert_eq!(inactive.selection.radius_z, Some(32.0));
    assert_eq!(inactive.selection.total(), 9);
    let legacy = checkpoint(Selection {
        shape: Shape::Square,
        pattern: Pattern::Legacy,
        radius_z: None,
        ..selection
    });
    assert_eq!(legacy.selection.total(), 9);
    assert_eq!(legacy.done, 1);
}

#[cfg(test)]
#[test]
fn ambiguous_legacy_checkpoint_is_not_promoted_or_removed_by_either_world() {
    let base = std::env::temp_dir().join(format!(
        "chunky-legacy-alias-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&base).unwrap();
    let legacy = base.join("old_pack_survival.properties");
    let text = task_text(SavedTask {
        selection: Selection::default(),
        done: 3,
        owner: Some([9; 16]),
    });
    fs::write(&legacy, &text).unwrap();
    for world in ["old:pack_survival", "old_pack:survival"] {
        let primary = base.join(task_file_name(world));
        let candidate = || legacy_task_name(world).map(|name| base.join(name));
        assert!(candidate().is_none());
        assert!(read_task_at(&primary, candidate).is_none());
        assert!(!primary.exists());
        assert!(!remove_checkpoint_files(primary.clone(), candidate()).unwrap());

        // A current encoded checkpoint remains readable and cancellable.
        fs::write(&primary, &text).unwrap();
        assert_eq!(read_task_at(&primary, candidate).unwrap().done, 3);
        assert!(remove_checkpoint_files(primary.clone(), candidate()).unwrap());
        assert!(!primary.exists());
        assert_eq!(fs::read_to_string(&legacy).unwrap(), text);
    }
    assert_eq!(
        legacy_task_name("old:pack/survival_v2").as_deref(),
        Some("old_pack/survival_v2.properties")
    );
    assert_eq!(
        legacy_task_name("minecraft:overworld").as_deref(),
        Some("minecraft_overworld.properties")
    );
    assert!(legacy_task_name("minecraft:the_nether").is_none());
    assert!(legacy_task_name("minecraft:the_end").is_none());
    fs::remove_dir_all(&base).unwrap();
}

fn remove_checkpoint_files(primary: PathBuf, legacy: Option<PathBuf>) -> std::io::Result<bool> {
    let mut removed = false;
    for path in std::iter::once(primary).chain(legacy) {
        match fs::remove_file(path) {
            Ok(()) => removed = true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(removed)
}

fn remove_saved_task(world: &str) -> std::io::Result<bool> {
    let snapshot = read_task(world).and_then(|saved| saved.selection.snapshot);
    let removed = remove_checkpoint_files(task_file(world), legacy_task_file(world))?;
    if let Some(snapshot) = snapshot {
        snapshot.remove(world);
    }
    Ok(removed)
}

fn remove_task_checkpoint(task: &Task) {
    let _checkpoint = lock(&task.checkpoint);
    if let Err(error) = remove_saved_task(&task.world) {
        moddedmc_api::warn(&format!(
            "[Chunky] can't clear the task for {}: {error}",
            task.world
        ));
    }
}

fn completed_prefix(pending: &BTreeMap<u64, u64>, sent: u64, failed_at: u64) -> u64 {
    pending
        .first_key_value()
        .map_or(sent, |(&index, _)| index)
        .min(failed_at)
}

/// Chunks generating at once. Each holds a full chunk and its lower-status neighbours in memory,
/// so this bounds RAM as much as it uses the generation threads.
fn in_flight() -> usize {
    std::thread::available_parallelism()
        .map_or(4, |n| n.get() * 2)
        .clamp(4, 50)
}

fn save_task_with(
    task: &Task,
    prefix: u64,
    write: impl FnOnce(&str, SavedTask) -> std::io::Result<()>,
    report_error: impl FnOnce(&std::io::Error),
) -> bool {
    let _checkpoint = lock(&task.checkpoint);
    if task.cancelled.load(Relaxed) {
        return true;
    }
    let selection = Selection {
        rate_limit: task.rate_limit.load(Relaxed),
        snapshot: task.snapshot.get().copied().or(task.selection.snapshot),
        ..task.selection
    };
    if selection.pattern.is_list() && selection.snapshot.is_none() {
        return true;
    }
    let saved = SavedTask {
        selection,
        done: prefix,
        owner: *lock(&task.owner),
    };
    if let Err(err) = write(&task.world, saved) {
        report_error(&err);
        return false;
    }
    true
}

fn save_task(task: &Task, prefix: u64) -> bool {
    save_task_with(task, prefix, write_checkpoint, |err| {
        moddedmc_api::warn(&format!(
            "[Chunky] can't save the task for {}: {err}",
            task.world
        ));
    })
}

fn initial_checkpoint_ready(task: &Task, save: impl FnOnce() -> bool) -> bool {
    // An already-cancelled task still enters the normal drain/cleanup path;
    // it cannot submit work. Only an admitted initial write starts generation.
    save() || task.cancelled.load(Relaxed)
}

fn write_checkpoint(world: &str, saved: SavedTask) -> std::io::Result<()> {
    write_checkpoint_file(task_file(world), saved)
}

fn write_checkpoint_file(file: PathBuf, saved: SavedTask) -> std::io::Result<()> {
    let temp = file.with_extension("tmp");
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(&temp, task_text(saved))?;
    fs::rename(temp, file)
}

#[cfg(test)]
#[test]
fn initial_checkpoint_write_failure_refuses_work_and_preserves_previous_file() {
    use std::cell::Cell;

    let root = std::env::temp_dir().join(format!(
        "chunky-initial-checkpoint-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let file = root.join("task.properties");
    let previous = SavedTask {
        selection: Selection {
            radius: 64.0,
            ..Selection::default()
        },
        done: 3,
        owner: Some([4; 16]),
    };
    write_checkpoint_file(file.clone(), previous).unwrap();
    let previous_bytes = fs::read(&file).unwrap();
    let selection = Selection {
        radius: 16.0,
        ..Selection::default()
    };
    let (events, _receive) = mpsc::channel();
    let task = Task {
        world: "minecraft:overworld".to_owned(),
        selection,
        total: AtomicU64::new(selection.total()),
        rate_limit: AtomicU32::new(7),
        done: AtomicU64::new(2),
        resumed_at: 2,
        paused: AtomicBool::new(false),
        paused_for_players: AtomicBool::new(false),
        cancelled: AtomicBool::new(false),
        stopping: AtomicBool::new(false),
        events,
        checkpoint: Mutex::new(()),
        owner: Mutex::new(Some([9; 16])),
        snapshot: OnceLock::new(),
        started: Instant::now(),
        current: Mutex::new(ChunkPos(0, 0)),
    };
    let writes = Cell::new(0);
    let errors = Cell::new(0);
    let requests = Cell::new(0);
    let attempt = || {
        let ready = initial_checkpoint_ready(&task, || {
            save_task_with(
                &task,
                2,
                |world, saved| {
                    assert_eq!(world, "minecraft:overworld");
                    writes.set(writes.get() + 1);
                    write_checkpoint_file(file.clone(), saved)
                },
                |_| errors.set(errors.get() + 1),
            )
        });
        // Synthetic continuation witness, not a native generation request.
        if ready && !task.cancelled.load(Relaxed) {
            requests.set(requests.get() + 1);
        }
        ready
    };
    // The temporary path is an actual directory, not a writable checkpoint.
    // No permission assumptions or destructive changes to an existing save.
    let obstruction = file.with_extension("tmp");
    fs::create_dir(&obstruction).unwrap();
    assert!(!attempt());
    assert_eq!((writes.get(), errors.get(), requests.get()), (1, 1, 0));
    assert_eq!(fs::read(&file).unwrap(), previous_bytes);

    fs::remove_dir(&obstruction).unwrap();
    assert!(attempt());
    assert_eq!((writes.get(), errors.get(), requests.get()), (2, 1, 1));
    let saved = parse_task(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(saved.done, 2);
    assert_eq!(saved.selection.radius, 16.0);
    assert_eq!(saved.selection.rate_limit, 7);
    assert_eq!(saved.owner, Some([9; 16]));

    task.cancelled.store(true, Relaxed);
    assert!(attempt());
    assert!(initial_checkpoint_ready(&task, || false));
    assert_eq!((writes.get(), errors.get(), requests.get()), (2, 1, 1));
    fs::remove_dir_all(root).unwrap();
}

const RATE_WINDOW_MS: u64 = 30_000;
const RATE_SLOT_MS: u64 = 100;

struct CompletionRate {
    limit: u32,
    generation: u64,
    started: Instant,
    next: Instant,
    slots: VecDeque<(u64, u64)>,
    completed: u64,
}

impl CompletionRate {
    fn new(now: Instant) -> Self {
        Self {
            limit: 0,
            generation: 0,
            started: now,
            next: now,
            slots: VecDeque::new(),
            completed: 0,
        }
    }

    fn interval(&self) -> Duration {
        Duration::from_nanos(1_000_000_000_u64.div_ceil(u64::from(self.limit)))
    }

    fn update(&mut self, now: Instant, limit: u32) {
        if self.limit != limit {
            let generation = self.generation + 1;
            *self = Self::new(now);
            self.generation = generation;
            self.limit = limit;
            if limit != 0 {
                self.next = now + self.interval();
            }
        }
    }

    fn elapsed_ms(&self, now: Instant) -> u64 {
        now.duration_since(self.started).as_millis() as u64
    }

    fn prune(&mut self, slot: u64) {
        while let Some(&(index, count)) = self.slots.front() {
            if index + RATE_WINDOW_MS / RATE_SLOT_MS >= slot {
                break;
            }
            self.slots.pop_front();
            self.completed -= count;
        }
    }

    fn wake_at(&mut self, now: Instant, pending: usize) -> Instant {
        if self.limit == 0 {
            return now;
        }
        let millis = self.elapsed_ms(now);
        self.prune(millis / RATE_SLOT_MS);
        let allowance = u64::from(self.limit) * millis.min(RATE_WINDOW_MS) / 1000;
        // Reserve one in-flight slot before testing the budget, as Chunky does.
        if self.completed + pending as u64 + 1 > allowance {
            return now + self.interval().min(Duration::from_millis(10));
        }
        self.next
    }

    fn submitted(&mut self, now: Instant) -> u64 {
        if self.limit != 0 {
            let interval = self.interval();
            self.next = (self.next + interval).max(now);
        }
        self.generation
    }

    fn record(&mut self, now: Instant, generation: u64) {
        if self.limit == 0 || self.generation != generation {
            return;
        }
        let slot = self.elapsed_ms(now) / RATE_SLOT_MS;
        self.prune(slot);
        if let Some((_, count)) = self.slots.back_mut().filter(|(index, _)| *index == slot) {
            *count += 1;
        } else {
            self.slots.push_back((slot, 1));
        }
        self.completed += 1;
    }
}

fn run(
    chunks: Chunks,
    tickets: chunks::ChunkTickets,
    task: &Task,
    receive: &Receiver<Event>,
    csv_name: Option<&str>,
) {
    let ended = || task.cancelled.load(Relaxed) || task.stopping.load(Relaxed);
    let fail = |ChunkPos(x, z), reason: &str| {
        if LOG_ERRORS.load(Relaxed) && !ended() {
            moddedmc_api::warn(&format!(
                "[Chunky] {} chunk ({x}, {z}): {reason}",
                task.world
            ));
        }
        task.stopping.store(true, Relaxed);
    };
    let listed = if task.selection.pattern.is_list() {
        match patterns::prepare(chunks, task, csv_name, ended) {
            Ok((positions, snapshot)) => {
                let _ = task.snapshot.set(snapshot);
                task.total.store(snapshot.total, Relaxed);
                Some(positions)
            }
            Err(error) => {
                moddedmc_api::warn(&format!(
                    "[Chunky] Could not prepare selection for {}: {error}",
                    task.world
                ));
                return;
            }
        }
    } else {
        None
    };
    let total = task.total.load(Relaxed);
    let mut sent = task.resumed_at.min(total);
    task.done.store(sent, Relaxed);
    let positions: Box<dyn Iterator<Item = ChunkPos>> = if let Some(listed) = listed {
        Box::new(listed.into_iter().skip(sent as usize))
    } else {
        Box::new(task.selection.chunks_from(sent, total))
    };
    let mut positions = positions.peekable();
    let mut cache = RegionCache::default();
    let limit = in_flight();
    let mut pending = BTreeMap::new();
    let mut failed_at = u64::MAX;
    let world = world::require().ok();
    let mut report_at = Instant::now();
    let mut checkpoint_at = report_at + PROGRESS_EVERY;
    let mut player_check_at = report_at;
    let mut rate = CompletionRate::new(Instant::now());
    // Replace a previous selection's checkpoint before submitting new work.
    // A stop before the first periodic report must still retain this task.
    if !initial_checkpoint_ready(task, || save_task(task, sent)) {
        return;
    }
    loop {
        let now = Instant::now();
        let config = config::get();
        if now >= player_check_at {
            let paused = config.player_pause_count > 0
                && world
                    .and_then(|world| world.has_online_players(config.player_pause_count))
                    .unwrap_or(false);
            task.paused_for_players.store(paused, Relaxed);
            player_check_at = now + PLAYER_CHECK_EVERY;
        }
        let paused = || task.paused.load(Relaxed) || task.paused_for_players.load(Relaxed);
        rate.update(now, task.rate_limit.load(Relaxed));
        let active = || !paused() && !ended();
        while sent < total && pending.len() < limit && !cache.waiting() && active() {
            let Some(&pos) = positions.peek() else {
                task.stopping.store(true, Relaxed);
                break;
            };
            let index = sent;
            if !task.selection.contains(pos) {
                // Java counts out-of-shape positions as processed without
                // submitting them to the world generator.
                positions.next();
                sent += 1;
                task.done.fetch_add(1, Relaxed);
                continue;
            }
            // A cold saved region can take longer than the checkpoint interval.
            // Keep handling pause, cancel, completions and checkpoints meanwhile.
            let Some(step) = cache.poll(
                pos,
                config.force_load_existing_chunks,
                active,
                |ChunkPos(x, z)| {
                    let events = task.events.clone();
                    chunks.region_metadata(&task.world, x, z, move |status| {
                        let _ = events.send(Event::Region(
                            status.map(|slots| Box::new(slots.map(saved::rescan_status))),
                        ));
                    })
                },
            ) else {
                break;
            };
            match step {
                RegionStep::SkipFull => {
                    positions.next();
                    sent += 1;
                    task.done.fetch_add(1, Relaxed);
                    *lock(&task.current) = pos;
                    continue;
                }
                RegionStep::Stop(reason) => {
                    // Existence alone doesn't establish Full, and force-loading an
                    // unreadable slot could regenerate it. Leave this cursor unsent.
                    moddedmc_api::warn(&format!(
                        "[Chunky] {} chunk ({}, {}): {reason}; check saved terrain before continuing.",
                        task.world, pos.0, pos.1
                    ));
                    task.stopping.store(true, Relaxed);
                    break;
                }
                RegionStep::Generate => {}
            }
            let now = Instant::now();
            if rate.wake_at(now, pending.len()) > now {
                break;
            }
            positions.next();
            let generation = rate.submitted(now);
            let events = task.events.clone();
            let Some(ticket) = tickets.acquire(&task.world, pos.0, pos.1, 0, false) else {
                fail(pos, "could not acquire a chunk ticket");
                break;
            };
            let complete = move |generated| {
                drop(ticket);
                let _ = events.send(Event::Chunk {
                    index,
                    pos,
                    generated,
                });
            };
            if !chunks.generate_full(&task.world, pos.0, pos.1, complete) {
                fail(pos, "generation request refused");
                break;
            }
            *lock(&task.current) = pos;
            pending.insert(sent, generation);
            sent += 1;
        }
        // A stopped worker must drain the accepted region callback too.
        if pending.is_empty() && !cache.waiting() && (sent == total || ended()) {
            break;
        }

        let now = Instant::now();
        if now >= report_at {
            if !config.silent && !paused() && !ended() {
                moddedmc_api::info(&task.progress_line("running"));
            }
            report_at = now + Duration::from_secs(u64::from(config.update_interval.max(1)));
        }
        if now >= checkpoint_at {
            // Only a completed prefix can be skipped on resume.
            let _ = save_task(task, completed_prefix(&pending, sent, failed_at));
            checkpoint_at = now + PROGRESS_EVERY;
        }
        let next_periodic = checkpoint_at.min(report_at).min(player_check_at);
        let next_wake = if sent < total
            && pending.len() < limit
            && !cache.waiting()
            && active()
            && rate.limit > 0
        {
            next_periodic.min(rate.wake_at(now, pending.len()))
        } else {
            next_periodic
        };
        match receive.recv_timeout(next_wake.saturating_duration_since(Instant::now())) {
            Ok(Event::Region(status)) => cache.complete(status),
            Ok(Event::Chunk {
                index,
                pos,
                generated,
            }) => {
                if let Some(generation) = pending.remove(&index) {
                    rate.record(Instant::now(), generation);
                }
                if generated {
                    cache.set_full(pos);
                    task.done.fetch_add(1, Relaxed);
                } else {
                    failed_at = failed_at.min(index);
                    fail(pos, "generation failed");
                }
            }
            Ok(Event::Checkpoint) => {
                let prefix = completed_prefix(&pending, sent, failed_at);
                let _ = save_task(task, prefix);
                checkpoint_at = Instant::now() + PROGRESS_EVERY;
            }
            Ok(Event::Wake) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => task.stopping.store(true, Relaxed),
        }
    }

    if task.stopping.load(Relaxed) && !task.cancelled.load(Relaxed) {
        let _ = save_task(task, completed_prefix(&pending, sent, failed_at));
        moddedmc_api::info(&format!(
            "[Chunky] Task stopped for {}; /chunky continue resumes it.",
            task.world
        ));
    } else {
        remove_task_checkpoint(task);
        if let Some(snapshot) = task.snapshot.get() {
            snapshot.remove(&task.world);
        }
        if task.cancelled.load(Relaxed) {
            moddedmc_api::info(&format!("[Chunky] Task cancelled for {}.", task.world));
        } else {
            let message = format!(
                "[Chunky] Task finished for {}. Processed: {} chunks (100.00%), Total time: {}",
                task.world,
                task.done.load(Relaxed),
                clock(task.started.elapsed().as_secs_f64())
            );
            // GenerationTask sends the final update before checking silent mode.
            moddedmc_api::info(&message);
            notices::queue(*lock(&task.owner), message);
        }
    }
}

fn stopping() {
    let mut tasks = lock(&TASKS);
    tasks.stopping = true;
    for task in tasks.running.values() {
        task.stopping.store(true, Relaxed);
        let _ = task.events.send(Event::Wake);
    }
    drop(DRAINED.wait_while(tasks, |tasks| !tasks.running.is_empty()));
    trim::stop_all();
}

fn started() {
    lock(&TASKS).stopping = false;
    if !config::get().continue_on_restart {
        return;
    }
    let (Ok(chunks), Ok(world)) = (chunks::require(), world::require()) else {
        return;
    };
    for dimension in world.dimensions() {
        if let Some(saved) = read_task(dimension)
            && launch(chunks, dimension, saved, None)
        {
            moddedmc_api::info(&format!("[Chunky] Task continuing for {dimension}."));
        }
    }
}

const CENTER: u64 = 0;
const RADIUS: u64 = 1;
const CORNERS: u64 = 2;
const SELECTION: u64 = 3;
const START: u64 = 4;
const PAUSE: u64 = 5;
const CONTINUE: u64 = 6;
const CANCEL: u64 = 7;
const PROGRESS: u64 = 8;
const LIMIT: u64 = 9;
const PATTERN: u64 = 10;
const CSV: u64 = PATTERN + 7;
const SHAPE: u64 = 20;
const WORLD: u64 = 30;
const SPAWN: u64 = 31;
const WORLD_BORDER: u64 = 32;
const CONFIRM: u64 = 33;
const HELP: u64 = 34;
const QUIET: u64 = 35;
const SILENT: u64 = 36;
const RELOAD: u64 = 37;
const RELOAD_TASKS: u64 = 38;
const DEBUG_MAP: u64 = 39;
const TRIM: u64 = 40;
const TRIM_INSIDE: u64 = 41;
const TRIM_OUTSIDE: u64 = 42;
const START_ALL: u64 = 43;
const DEBUG_ERRORS: u64 = 44;

static LOG_ERRORS: AtomicBool = AtomicBool::new(false);

static SELECTED_WORLD: Mutex<Option<String>> = Mutex::new(None);
static PENDING: LazyLock<Mutex<Confirmations>> = LazyLock::new(Default::default);
static COMMAND_SERIAL: Mutex<()> = Mutex::new(());

#[derive(Default)]
struct Confirmations {
    by_actor: HashMap<Option<String>, (Instant, PendingAction)>,
}

impl Confirmations {
    fn insert(&mut self, actor: Option<String>, action: PendingAction, now: Instant) {
        self.by_actor.insert(actor, (now, action));
    }

    fn take(&mut self, actor: &Option<String>, now: Instant) -> Option<PendingAction> {
        // Chunky 1.5.123 PendingAction.hasExpired is strictly past one minute.
        // Use elapsed time, not game ticks or an adjustable wall clock.
        self.by_actor
            .retain(|_, (created, _)| now.duration_since(*created) <= Duration::from_secs(60));
        self.by_actor.remove(actor).map(|(_, action)| action)
    }
}

#[cfg(test)]
mod confirmation_tests {
    use super::*;

    #[test]
    fn expires_after_one_minute_without_consuming_another_senders_request() {
        let start = Instant::now();
        let mut pending = Confirmations::default();
        let player = Some("Alex".to_owned());
        pending.insert(None, PendingAction::Cancel(vec![]), start);
        pending.insert(
            player.clone(),
            PendingAction::Cancel(vec![]),
            start + Duration::from_millis(1),
        );
        let now = start + Duration::from_millis(60_001);
        assert!(pending.take(&None, now).is_none());
        assert!(pending.take(&player, now).is_some());
        assert!(pending.take(&player, now).is_none());
    }

    #[test]
    fn replacement_gets_its_own_deadline() {
        let mut pending = Confirmations::default();
        let start = Instant::now();
        pending.insert(None, PendingAction::Cancel(vec![]), start);
        pending.insert(
            None,
            PendingAction::Start {
                targets: vec![],
                selection: CommandSelection::default(),
            },
            start + Duration::from_secs(40),
        );
        assert!(matches!(
            pending.take(&None, start + Duration::from_secs(70)),
            Some(PendingAction::Start { .. })
        ));
    }
}

enum PendingAction {
    Start {
        targets: Vec<TaskTarget>,
        selection: CommandSelection,
    },
    Cancel(Vec<TaskTarget>),
    Trim {
        dimension: String,
        selection: Selection,
        inside: bool,
        bounds: chunks::ChunkTrim,
    },
}

struct TaskTarget {
    dimension: String,
    running: Option<Arc<Task>>,
    saved: Option<String>,
    trimming: Option<Arc<AtomicBool>>,
}

impl TaskTarget {
    fn capture(dimension: &str) -> Self {
        let running = lock(&TASKS).running.get(dimension).cloned();
        let saved = if running.is_none() {
            checkpoint_contents(dimension)
        } else {
            None
        };
        Self {
            dimension: dimension.to_owned(),
            running,
            saved,
            trimming: trim::active(dimension),
        }
    }

    fn capture_for_start(dimension: &str) -> std::io::Result<Self> {
        let running = lock(&TASKS).running.get(dimension).cloned();
        let saved = if running.is_none() {
            start_checkpoint(dimension)?
        } else {
            None
        };
        Ok(Self {
            dimension: dimension.to_owned(),
            running,
            saved,
            trimming: trim::active(dimension),
        })
    }

    fn exists(&self) -> bool {
        self.running.is_some() || self.saved.is_some() || self.trimming.is_some()
    }

    fn current(&self) -> bool {
        self.current_with(|dimension| self.saved == checkpoint_contents(dimension))
    }

    fn current_for_start(&self) -> bool {
        self.current_with(|dimension| {
            start_checkpoint_matches(
                self.saved.as_deref(),
                &task_file(dimension),
                legacy_task_file(dimension).as_deref(),
            )
        })
    }

    fn current_with(&self, checkpoint_matches: impl FnOnce(&str) -> bool) -> bool {
        let current_trim = trim::active(&self.dimension);
        let same_trim = match (&self.trimming, current_trim) {
            (Some(expected), Some(current)) => Arc::ptr_eq(expected, &current),
            (None, None) => true,
            _ => false,
        };
        same_trim
            && match (&self.running, lock(&TASKS).running.get(&self.dimension)) {
                (Some(expected), Some(live)) => Arc::ptr_eq(expected, live),
                (None, None) => checkpoint_matches(&self.dimension),
                _ => false,
            }
    }
}

fn checkpoint_contents(dimension: &str) -> Option<String> {
    read_task(dimension).map(task_text)
}

const fn lit(parent: Option<u32>, name: &str, tag: Option<u64>) -> Node<'_> {
    Node {
        parent,
        name,
        argument: Argument::Literal,
        tag,
    }
}

fn words(nodes: &mut Vec<Node<'static>>, parent: u32, names: &[(&'static str, Option<u64>)]) {
    let mut parent = parent;
    for &(name, tag) in names {
        let index = nodes.len() as u32;
        nodes.push(Node {
            parent: Some(parent),
            name,
            argument: Argument::Word,
            tag,
        });
        parent = index;
    }
}

fn world_node(nodes: &mut Vec<Node<'static>>, parent: u32, tag: u64) -> u32 {
    let index = nodes.len() as u32;
    nodes.push(Node {
        parent: Some(parent),
        name: "world",
        argument: Argument::Identifier,
        tag: Some(tag),
    });
    index
}

fn selection_arguments(nodes: &mut Vec<Node<'static>>, parent: u32, tag: u64) {
    words(
        nodes,
        parent,
        &[
            ("shape", Some(tag)),
            ("x", None),
            ("z", Some(tag)),
            ("radius_x", Some(tag)),
            ("radius_z", Some(tag)),
        ],
    );
}

fn trim_modes(nodes: &mut Vec<Node<'static>>, parent: u32) {
    for (mode, tag) in [("inside", TRIM_INSIDE), ("outside", TRIM_OUTSIDE)] {
        let index = nodes.len() as u32;
        nodes.push(lit(Some(parent), mode, Some(tag)));
        nodes.push(Node {
            parent: Some(index),
            name: "filters",
            argument: Argument::Greedy,
            tag: Some(tag),
        });
    }
}

fn bounded_number(value: f64) -> Option<f64> {
    (-MAX_RADIUS..=MAX_RADIUS).contains(&value).then_some(value)
}

fn measure(input: &str) -> Option<f64> {
    let (number, factor) = match input.as_bytes().last()?.to_ascii_lowercase() {
        b'c' => (&input[..input.len() - 1], 16.0),
        b'r' => (&input[..input.len() - 1], 512.0),
        b'k' => (&input[..input.len() - 1], 1000.0),
        _ => (input, 1.0),
    };
    bounded_number(number.parse::<f64>().ok()? * factor)
}

fn radius_input(input: &str, previous: f64) -> Option<f64> {
    let value = match input.as_bytes().first()? {
        b'+' => previous + measure(&input[1..]).filter(|v| *v >= 0.0)?,
        b'-' => previous - measure(&input[1..]).filter(|v| *v >= 0.0)?,
        _ => measure(input)?,
    };
    bounded_number(value).filter(|v| *v >= 0.0)
}

struct Interfaces {
    world: World,
    chunks: Chunks,
    commands: Commands,
    lifecycle: Lifecycle,
    radius_limit: Option<f64>,
}

static BOSS_BARS: OnceLock<(content::Content, Effects, Entities)> = OnceLock::new();

fn show_progress(world: content::World<'_>, tick: u64, _: &[content::ContentEvent]) {
    if !tick.is_multiple_of(20) {
        return;
    }
    let Some(&(_, effects, entities)) = BOSS_BARS.get() else {
        return;
    };
    notices::deliver(world, entities);
    if config::get().silent {
        return;
    }
    let tasks: Vec<_> = lock(&TASKS)
        .running
        .values()
        .filter(|task| {
            !task.paused.load(Relaxed)
                && !task.paused_for_players.load(Relaxed)
                && !task.cancelled.load(Relaxed)
                && !task.stopping.load(Relaxed)
        })
        .cloned()
        .collect();
    if tasks.is_empty() {
        return;
    }
    let players: Vec<_> = entities
        .players(world)
        .into_iter()
        .map(|id| {
            // Chunky uses the gamemaster default for its progress HUD.
            let allowed = entities
                .with_entity(world, id, |entity| {
                    entity
                        .as_player()
                        .and_then(|player| player.permission_level())
                        .is_some_and(|level| level >= 2)
                })
                .unwrap_or(false);
            (id, allowed)
        })
        .collect();
    for task in tasks {
        let (_, percent, eta, _) = task.progress();
        let title =
            serde_json::json!({"text": format!("{} | {percent:.2}% | {}", task.world, clock(eta))})
                .to_string();
        let id = format!("port-chunky:progress/{}", task_file_name(&task.world));
        let color = match task.world.as_str() {
            "minecraft:overworld" => 3,
            "minecraft:the_nether" => 2,
            "minecraft:the_end" => 5,
            _ => 1,
        };
        for &(player, allowed) in &players {
            if !allowed {
                effects.remove_boss_bar(world, player, &id);
                continue;
            }
            effects.boss_bar(
                world,
                player,
                &id,
                &title,
                (percent / 100.0) as f32,
                color,
                0,
                30,
            );
        }
    }
}

#[derive(Default)]
struct Chunky(OnceLock<Interfaces>);

impl Mod for Chunky {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        chunks::require_tickets(env!("CARGO_PKG_NAME"))?;
        let interfaces = Interfaces {
            world: world::require()?,
            chunks: chunks::require()?,
            commands: commands::require()?,
            lifecycle: lifecycle::require()?,
            radius_limit: config::radius_limit(),
        };
        interfaces.chunks.require_region_status()?;
        interfaces.chunks.require_region_metadata()?;
        interfaces.commands.require_tree()?;
        config::reload();
        // Request the tick interface while the loader is choosing the registration phase.
        if let (Ok(content), Ok(effects), Ok(entities)) =
            (content::require(), effects::require(), entities::require())
        {
            let _ = BOSS_BARS.set((content, effects, entities));
        }
        let _ = self.0.set(interfaces);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = self.0.get().ok_or(RegistrationError::InvalidDefinition)?;
        api.lifecycle.on_stopping(registry, stopping)?;
        api.lifecycle.on_started(registry, started)?;
        api.lifecycle.on_config_reload(registry, config::reload)?;
        if let Some(&(content, _, _)) = BOSS_BARS.get() {
            content.on_tick(registry, show_progress)?;
        }
        let mut nodes = vec![
            lit(None, "center", Some(CENTER)),
            lit(None, "radius", None),
            lit(None, "corners", None),
            lit(None, "selection", Some(SELECTION)),
            lit(None, "shape", None),
            lit(None, "limit", None),
            lit(None, "start", Some(START)),
            lit(None, "pause", Some(PAUSE)),
            lit(None, "continue", Some(CONTINUE)),
            lit(None, "cancel", Some(CANCEL)),
            lit(None, "progress", Some(PROGRESS)),
            Node {
                parent: Some(5),
                name: "rate",
                argument: Argument::Integer {
                    min: i32::MIN,
                    max: i32::MAX,
                },
                tag: Some(LIMIT),
            },
        ];
        let all_worlds = nodes.len() as u32;
        nodes.push(lit(Some(6), "*", Some(START_ALL)));
        selection_arguments(&mut nodes, all_worlds, START_ALL);
        let start_world = world_node(&mut nodes, 6, START);
        selection_arguments(&mut nodes, start_world, START);
        for (parent, tag) in [(7, PAUSE), (8, CONTINUE), (9, CANCEL), (10, PROGRESS)] {
            world_node(&mut nodes, parent, tag);
        }
        let world = nodes.len() as u32;
        nodes.push(lit(None, "world", Some(WORLD)));
        world_node(&mut nodes, world, WORLD);
        let border = nodes.len() as u32;
        nodes.push(lit(None, "worldborder", Some(WORLD_BORDER)));
        world_node(&mut nodes, border, WORLD_BORDER);
        nodes.push(lit(None, "spawn", Some(SPAWN)));
        nodes.push(lit(None, "confirm", Some(CONFIRM)));
        let help = nodes.len() as u32;
        nodes.push(lit(None, "help", Some(HELP)));
        words(&mut nodes, help, &[("page", Some(HELP))]);
        nodes.push(lit(None, "silent", Some(SILENT)));
        let quiet = nodes.len() as u32;
        nodes.push(lit(None, "quiet", None));
        nodes.push(Node {
            parent: Some(quiet),
            name: "interval",
            argument: Argument::Integer {
                min: i32::MIN,
                max: i32::MAX,
            },
            tag: Some(QUIET),
        });
        let reload = nodes.len() as u32;
        nodes.push(lit(None, "reload", Some(RELOAD)));
        nodes.push(lit(Some(reload), "config", Some(RELOAD)));
        nodes.push(lit(Some(reload), "tasks", Some(RELOAD_TASKS)));
        let debug = nodes.len() as u32;
        nodes.push(lit(None, "debug", None));
        nodes.push(lit(Some(debug), "map", Some(DEBUG_MAP)));
        nodes.push(lit(Some(debug), "errors", Some(DEBUG_ERRORS)));
        let trim = nodes.len() as u32;
        nodes.push(lit(None, "trim", Some(TRIM)));
        let trim_world = world_node(&mut nodes, trim, TRIM);
        selection_arguments(&mut nodes, trim_world, TRIM);
        let trim_selection = nodes.len() as u32 - 1;
        trim_modes(&mut nodes, trim);
        trim_modes(&mut nodes, trim_selection);
        words(&mut nodes, 0, &[("x", None), ("z", Some(CENTER))]);
        words(&mut nodes, 1, &[("x", Some(RADIUS)), ("z", Some(RADIUS))]);
        words(
            &mut nodes,
            2,
            &[
                ("x1", None),
                ("z1", None),
                ("x2", None),
                ("z2", Some(CORNERS)),
            ],
        );
        for (index, &(name, _)) in Shape::NAMES.iter().enumerate() {
            nodes.push(lit(Some(4), name, Some(SHAPE + index as u64)));
        }
        let pattern_node = nodes.len() as u32;
        nodes.push(lit(None, "pattern", None));
        for (index, (name, _)) in Pattern::COMMANDS.iter().enumerate() {
            let tag = PATTERN + index as u64;
            let node = nodes.len() as u32;
            nodes.push(lit(Some(pattern_node), name, (tag != CSV).then_some(tag)));
            if tag == CSV {
                nodes.push(Node {
                    parent: Some(node),
                    name: "file",
                    argument: Argument::Word,
                    tag: Some(CSV),
                });
            }
        }
        let branches: Vec<_> = nodes
            .into_iter()
            .map(|node| Branch { node, op_level: 0 })
            .collect();
        api.commands.add_tree(
            registry,
            "chunky",
            "Pregenerates the world around a center.",
            4,
            Some(HELP),
            &branches,
        )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let Some(api) = self.0.get() else { return 0 };
        let _serial = lock(&COMMAND_SERIAL);
        let source_world = api.world.command_dimension(&command);
        let requested = api.commands.string(&command, "world");
        let selected = lock(&SELECTED_WORLD).clone();
        let name = requested
            .as_deref()
            .or_else(|| {
                if tag == WORLD {
                    source_world
                } else {
                    selected.as_deref().or(source_world)
                }
            })
            .or_else(|| api.world.dimensions().next());
        let Some(name) = name.filter(|name| api.world.dimensions().any(|world| world == *name))
        else {
            api.commands
                .feedback(&command, "[Chunky] That world is unavailable.");
            return 0;
        };
        let actor = || {
            command
                .player
                .as_ref()
                .map(|player| player.name().to_owned())
        };
        let (message, result) = match tag {
            HELP => (
                help::menu(
                    command.player.is_some(),
                    api.commands.string(&command, "page").as_deref(),
                ),
                1,
            ),
            TRIM | TRIM_INSIDE | TRIM_OUTSIDE => {
                let inside = tag == TRIM_INSIDE;
                let filter = api.commands.string(&command, "filters").unwrap_or_default();
                let prepared = start_selection(api.commands, &command, name)
                    .zip(trim::filters(&filter, std::time::SystemTime::now()));
                if !api.chunks.supports_saved_trim() {
                    ("[Chunky] This host cannot trim saved chunks.".to_owned(), 0)
                } else if let Some((configured, bounds)) = prepared {
                    let selection = configured.selection;
                    lock(&PENDING).insert(
                        actor(),
                        PendingAction::Trim {
                            dimension: name.to_owned(),
                            selection,
                            inside,
                            bounds,
                        },
                        Instant::now(),
                    );
                    let side = if inside { "inside" } else { "outside" };
                    (
                        format!(
                            "{}\n[Chunky] Use /chunky confirm to delete saved chunks {side} this selection in {name}. This permanently deletes chunks. Back up the world first. Confirm within 60 seconds. Filters: {filter}",
                            describe_selection(name, selection)
                        ),
                        1,
                    )
                } else {
                    ("[Chunky] Invalid trim selection or filters.".to_owned(), 0)
                }
            }
            DEBUG_ERRORS => {
                let status = if LOG_ERRORS.fetch_xor(true, Relaxed) {
                    "disabled"
                } else {
                    "enabled"
                };
                (format!("[Chunky] Error logging {status}."), 1)
            }
            DEBUG_MAP => {
                let selection = lock(&COMMAND_SELECTION).selection;
                let recipient = notices::recipient(api.commands, &command);
                match generation_map::start(api.chunks, name.to_owned(), selection, recipient) {
                    Ok(()) => (
                        format!("[Chunky] Scanning chunks for a generation map of {name}."),
                        1,
                    ),
                    Err(error) => (
                        format!("[Chunky] Couldn't start a generation map: {error}"),
                        0,
                    ),
                }
            }
            SILENT => {
                let silent = !config::get().silent;
                config::update(|config| config.silent = silent);
                (format!("[Chunky] Silent mode: {silent}."), 1)
            }
            QUIET => {
                let Some(interval) = api.commands.integer(&command, "interval") else {
                    return 0;
                };
                let interval = interval.max(0) as u32;
                config::update(|config| config.update_interval = interval);
                (
                    format!("[Chunky] Progress interval: {interval} seconds."),
                    1,
                )
            }
            RELOAD => {
                if config::reload() {
                    ("[Chunky] Configuration reloaded.".to_owned(), 1)
                } else {
                    ("[Chunky] Configuration reload rejected.".to_owned(), 0)
                }
            }
            RELOAD_TASKS => {
                if lock(&TASKS).running.is_empty() {
                    *lock(&PENDING) = Confirmations::default();
                    ("[Chunky] Checkpoints reloaded.".to_owned(), 1)
                } else {
                    (
                        "[Chunky] Wait for running tasks before reloading checkpoints.".to_owned(),
                        0,
                    )
                }
            }
            WORLD => {
                *lock(&SELECTED_WORLD) = Some(name.to_owned());
                (format!("[Chunky] Selected world {name}."), 1)
            }
            SPAWN | WORLD_BORDER => match api.world.selection_bounds(name) {
                Some(bounds) if tag == SPAWN => (
                    update_selection(name, |s| {
                        s.center_x = f64::from(bounds.spawn.x);
                        s.center_z = f64::from(bounds.spawn.z);
                    }),
                    1,
                ),
                Some(bounds) => {
                    if requested.is_some() {
                        *lock(&SELECTED_WORLD) = Some(name.to_owned());
                    }
                    (
                        update_selection(name, |s| {
                            s.select_vanilla_border(
                                bounds.border_center_x,
                                bounds.border_center_z,
                                bounds.border_diameter,
                            );
                        }),
                        1,
                    )
                }
                None => ("[Chunky] World bounds are unavailable.".to_owned(), 0),
            },
            CENTER => {
                let target = match (
                    api.commands.string(&command, "x"),
                    api.commands.string(&command, "z"),
                ) {
                    (Some(x), Some(z)) => measure(&x).zip(measure(&z)),
                    (None, None) => command.player.as_ref().and_then(|player| {
                        let pos = player.position();
                        bounded_number(pos.x).zip(bounded_number(pos.z))
                    }),
                    _ => None,
                };
                let Some((x, z)) = target else {
                    api.commands
                        .feedback(&command, "[Chunky] Enter two valid center coordinates.");
                    return 0;
                };
                (
                    update_selection(name, |s| {
                        s.center_x = x;
                        s.center_z = z;
                    }),
                    1,
                )
            }
            RADIUS => {
                let mut selection = lock(&COMMAND_SELECTION);
                let s = &mut selection.selection;
                let radii = api.commands.string(&command, "x").and_then(|x| {
                    let x = radius_input(&x, s.radius)?;
                    let z = match api.commands.string(&command, "z") {
                        Some(z) => radius_input(&z, s.radius_z())?,
                        None => x,
                    };
                    Some((x, z))
                });
                let Some((x, z)) = radii else {
                    api.commands.feedback(
                        &command,
                        "[Chunky] Enter a valid nonnegative radius for each axis.",
                    );
                    return 0;
                };
                s.set_radii(x, z);
                (describe_selection(name, *s), 1)
            }
            CORNERS => {
                let values = ["x1", "z1", "x2", "z2"].map(|arg| {
                    api.commands
                        .string(&command, arg)
                        .and_then(|value| measure(&value))
                });
                let [Some(x1), Some(z1), Some(x2), Some(z2)] = values else {
                    api.commands
                        .feedback(&command, "[Chunky] Enter four valid corner coordinates.");
                    return 0;
                };
                (
                    update_selection(name, |s| {
                        s.center_x = (x1 + x2) / 2.0;
                        s.center_z = (z1 + z2) / 2.0;
                        s.shape = Shape::Square;
                        s.set_radii((x1 - x2).abs() / 2.0, (z1 - z2).abs() / 2.0);
                    }),
                    1,
                )
            }
            SELECTION => (
                describe_selection(name, lock(&COMMAND_SELECTION).selection),
                1,
            ),
            LIMIT => {
                let Some(rate) = api.commands.integer(&command, "rate") else {
                    return 0;
                };
                let rate = rate.max(0) as u32;
                if let Err(error) = set_rate_limit(name, rate) {
                    moddedmc_api::warn(&format!(
                        "[Chunky] Couldn't save the rate limit for {name}: {error}"
                    ));
                    (
                        format!("[Chunky] Couldn't save the rate limit for {name}."),
                        0,
                    )
                } else if rate == 0 {
                    (format!("[Chunky] Rate limit disabled for {name}."), 1)
                } else {
                    (
                        format!("[Chunky] Rate limit for {name}: {rate} chunks/s."),
                        1,
                    )
                }
            }
            START | START_ALL => {
                let Some(selection) = start_selection(api.commands, &command, name) else {
                    api.commands
                        .feedback(&command, "[Chunky] Invalid start selection.");
                    return 0;
                };
                let targets: Vec<_> = task_worlds(api.world, (tag == START).then_some(name))
                    .filter_map(|dimension| match TaskTarget::capture_for_start(dimension) {
                        Ok(target) => Some(target),
                        Err(_) => {
                            api.commands.feedback(
                                &command,
                                &format!("[Chunky] Can't verify the checkpoint for {dimension}."),
                            );
                            None
                        }
                    })
                    .filter(|target| {
                        if target.running.is_some() || target.trimming.is_some() {
                            api.commands.feedback(
                                &command,
                                &format!(
                                    "[Chunky] A task is already running for {}.",
                                    target.dimension
                                ),
                            );
                            return false;
                        }
                        true
                    })
                    .collect();
                if targets.is_empty() {
                    return 0;
                }
                if let Some(limit) = api
                    .radius_limit
                    .filter(|limit| selection.selection.exceeds_radius_limit(*limit))
                {
                    (
                        format!(
                            "[Chunky] Your host has limited the maximum pre-generation radius to {limit} to avoid excessive disk space usage. Reduce the radius or contact your host if you wish to have this limit removed."
                        ),
                        0,
                    )
                } else if let Some(saved) = targets.iter().find(|target| target.saved.is_some()) {
                    let message = format!(
                        "[Chunky] {} has a saved task. Use /chunky continue or /chunky confirm to replace it within 60 seconds.",
                        saved.dimension
                    );
                    lock(&PENDING).insert(
                        actor(),
                        PendingAction::Start { targets, selection },
                        Instant::now(),
                    );
                    (message, 1)
                } else {
                    return start_tasks(api, &command, targets, selection);
                }
            }
            CANCEL => {
                let targets: Vec<_> = task_worlds(api.world, requested.as_deref())
                    .map(TaskTarget::capture)
                    .filter(TaskTarget::exists)
                    .collect();
                if targets.is_empty() {
                    (
                        format!("[Chunky] No task is running or saved for {name}."),
                        0,
                    )
                } else {
                    lock(&PENDING).insert(actor(), PendingAction::Cancel(targets), Instant::now());
                    ("[Chunky] Use /chunky confirm to cancel the selected tasks within 60 seconds.".to_owned(), 1)
                }
            }
            CONFIRM => match lock(&PENDING).take(&actor(), Instant::now()) {
                Some(PendingAction::Trim {
                    dimension,
                    selection,
                    inside,
                    bounds,
                }) => {
                    let idle = {
                        let tasks = lock(&TASKS);
                        !tasks.stopping && !tasks.running.contains_key(&dimension)
                    };
                    if !idle || checkpoint_contents(&dimension).is_some() {
                        (
                            format!(
                                "[Chunky] Finish or cancel the generation task for {dimension} before trimming."
                            ),
                            0,
                        )
                    } else {
                        match trim::start(api.chunks, dimension.clone(), selection, inside, bounds)
                        {
                            Ok(()) => (format!("[Chunky] Started trim for {dimension}."), 1),
                            Err(error) => (
                                format!("[Chunky] Couldn't start trim for {dimension}: {error}"),
                                0,
                            ),
                        }
                    }
                }
                Some(PendingAction::Start { targets, selection }) => {
                    return start_tasks(api, &command, targets, selection);
                }
                Some(PendingAction::Cancel(targets)) => {
                    let mut result = 0;
                    for target in targets.into_iter().filter(TaskTarget::current) {
                        if let Some(cancelled) = target.trimming {
                            cancelled.store(true, Relaxed);
                            api.commands.feedback(
                                &command,
                                &format!("[Chunky] Cancelling trim for {}.", target.dimension),
                            );
                            result = 1;
                            if target.running.is_none() && target.saved.is_none() {
                                continue;
                            }
                        }
                        let (message, success) =
                            task_command(api.chunks, &target.dimension, CANCEL, None);
                        api.commands.feedback(&command, &message);
                        result |= success;
                    }
                    if result != 0 {
                        return result;
                    }
                    (
                        "[Chunky] None of the tasks still match the confirmation.".to_owned(),
                        0,
                    )
                }
                _ => ("[Chunky] No current action to confirm.".to_owned(), 0),
            },
            PAUSE | CONTINUE | PROGRESS => {
                let owner = if tag == CONTINUE {
                    notices::recipient(api.commands, &command)
                } else {
                    None
                };
                let mut result = 0;
                for dimension in task_worlds(api.world, requested.as_deref()) {
                    let (message, success) = task_command(api.chunks, dimension, tag, owner);
                    if success != 0 {
                        api.commands.feedback(&command, &message);
                        result |= success;
                    }
                }
                if result != 0 {
                    return result;
                }
                (format!("[Chunky] No task is running for {name}."), 0)
            }
            tag if tag >= SHAPE => {
                let Some(&(_, shape)) = Shape::NAMES.get((tag - SHAPE) as usize) else {
                    return 0;
                };
                (update_selection(name, |s| s.shape = shape), 1)
            }
            _ => {
                let Some(&(label, pattern)) = tag
                    .checked_sub(PATTERN)
                    .and_then(|index| Pattern::COMMANDS.get(index as usize))
                else {
                    return 0;
                };
                let csv_name = if pattern == Pattern::Csv {
                    let Some(file) = api
                        .commands
                        .string(&command, "file")
                        .filter(|file| patterns::valid_csv_name(file))
                    else {
                        api.commands.feedback(
                            &command,
                            "[Chunky] Enter a CSV file name without its path or .csv extension.",
                        );
                        return 0;
                    };
                    Some(file)
                } else {
                    None
                };
                let mut selection = lock(&COMMAND_SELECTION);
                let configured = &mut *selection;
                configured.selection.pattern = pattern;
                configured.csv_name = csv_name;
                (format!("[Chunky] Pattern for {name}: {label}."), 1)
            }
        };
        api.commands.feedback(&command, &message);
        result
    }
}

fn task_worlds(world: World, requested: Option<&str>) -> impl Iterator<Item = &'static str> + '_ {
    world
        .dimensions()
        .filter(move |name| requested.is_none_or(|requested| *name == requested))
}

fn start_selection(
    commands: Commands,
    command: &Command<'_>,
    name: &str,
) -> Option<CommandSelection> {
    let mut configured = lock(&COMMAND_SELECTION).clone();
    let s = &mut configured.selection;
    if let Some(shape) = commands.string(command, "shape") {
        s.shape = Shape::parse(&shape)?;
    }
    if let Some(x) = commands.string(command, "x") {
        s.center_x = measure(&x)?;
        s.center_z = measure(&commands.string(command, "z")?)?;
    }
    if let Some(x) = commands.string(command, "radius_x") {
        s.radius = measure(&x).filter(|v| *v >= 0.0)?;
        s.radius_z = None;
    }
    if let Some(z) = commands.string(command, "radius_z") {
        s.radius_z = Some(measure(&z).filter(|v| *v >= 0.0)?);
    }
    *lock(&COMMAND_SELECTION) = configured.clone();
    if commands.string(command, "world").is_some() {
        *lock(&SELECTED_WORLD) = Some(name.to_owned());
    }
    Some(configured)
}

fn start_tasks(
    api: &Interfaces,
    command: &Command<'_>,
    targets: Vec<TaskTarget>,
    configured: CommandSelection,
) -> i32 {
    let mut selection = configured.selection;
    selection.pattern = selection.effective_pattern();
    // Normalize only new tasks. An older loop checkpoint counts its prefix
    // using its saved depth, even for a shape that now ignores radius Z.
    if !selection.shape.uses_both_radii() {
        selection.radius_z = None;
    }
    let owner = notices::recipient(api.commands, command);
    let mut result = 0;
    for target in targets {
        let name = &target.dimension;
        let saved = SavedTask {
            selection,
            done: 0,
            owner,
        };
        let message = if !target.current_for_start() {
            format!("[Chunky] The task for {name} changed. Run /chunky start again.")
        } else if launch(api.chunks, name, saved, configured.csv_name.clone()) {
            result = 1;
            format!(
                "[Chunky] Task started for {name} at {}, {} with radius {}.",
                selection.center_x, selection.center_z, selection.radius
            )
        } else {
            format!("[Chunky] Could not start a task for {name}.")
        };
        api.commands.feedback(command, &message);
    }
    result
}

fn update_selection(name: &str, change: impl FnOnce(&mut Selection)) -> String {
    let mut selection = lock(&COMMAND_SELECTION);
    let s = &mut selection.selection;
    change(s);
    describe_selection(name, *s)
}

fn describe_selection(name: &str, s: Selection) -> String {
    let radius = match s.radius_z {
        Some(z) => format!("{}, {z}", s.radius),
        None => s.radius.to_string(),
    };
    format!(
        "[Chunky] {name}: center {}, {}, radius {radius}, {}",
        s.center_x,
        s.center_z,
        s.shape.name(),
    )
}

fn rate_limit_suffix(rate: u32) -> String {
    if rate == 0 {
        String::new()
    } else {
        format!(" Rate limit: {rate} chunks/s.")
    }
}

fn set_rate_limit(name: &str, rate: u32) -> std::io::Result<()> {
    let tasks = lock(&TASKS);
    if let Some(task) = tasks.running.get(name) {
        task.rate_limit.store(rate, Relaxed);
        let _ = task.events.send(Event::Checkpoint);
    } else if let Some(mut saved) = read_task(name) {
        saved.selection.rate_limit = rate;
        write_checkpoint(name, saved)?;
    }
    lock(&COMMAND_SELECTION).selection.rate_limit = rate;
    Ok(())
}

fn task_command(chunks: Chunks, name: &str, tag: u64, owner: Option<Recipient>) -> (String, i32) {
    if tag == PROGRESS && trim::active(name).is_some() {
        return (format!("[Chunky] Trim is running for {name}."), 1);
    }
    let task = lock(&TASKS).running.get(name).cloned();
    if let Some(task) = task {
        let message = match tag {
            PAUSE => {
                task.paused.store(true, Relaxed);
                let _ = task.events.send(Event::Checkpoint);
                format!("[Chunky] Task paused for {name}.")
            }
            CONTINUE => {
                if owner.is_some() && task.paused.load(Relaxed) {
                    *lock(&task.owner) = owner;
                }
                task.paused.store(false, Relaxed);
                let _ = task.events.send(Event::Wake);
                format!("[Chunky] Task continuing for {name}.")
            }
            CANCEL => {
                task.cancelled.store(true, Relaxed);
                let _ = task.events.send(Event::Wake);
                remove_task_checkpoint(&task);
                format!("[Chunky] Cancelling the task for {name}.")
            }
            _ => task.progress_line(
                if task.paused.load(Relaxed) || task.paused_for_players.load(Relaxed) {
                    "paused"
                } else {
                    "running"
                },
            ),
        };
        return (message, 1);
    }
    if tag == CONTINUE
        && let Some(saved) = read_task(name)
        && launch(
            chunks,
            name,
            SavedTask {
                owner: owner.or(saved.owner),
                ..saved
            },
            None,
        )
    {
        return (format!("[Chunky] Task continuing for {name}."), 1);
    }
    if tag == CANCEL {
        return match remove_saved_task(name) {
            Ok(true) => (format!("[Chunky] Saved task cancelled for {name}."), 1),
            Ok(false) => (
                format!("[Chunky] No task is running or saved for {name}."),
                0,
            ),
            Err(error) => {
                moddedmc_api::warn(&format!(
                    "[Chunky] can't cancel the saved task for {name}: {error}"
                ));
                (
                    format!("[Chunky] Couldn't cancel the saved task for {name}."),
                    0,
                )
            }
        };
    }
    if tag == PROGRESS
        && let Some(SavedTask {
            selection, done, ..
        }) = read_task(name)
    {
        let total = selection.total();
        let limit = rate_limit_suffix(selection.rate_limit);
        let percent = if total == 0 {
            100.0
        } else {
            done as f64 * 100.0 / total as f64
        };
        return (
            format!(
                "[Chunky] Saved task for {name}. Processed: {done} of {total} chunks ({percent:.2}%). Use /chunky continue to resume.{limit}"
            ),
            1,
        );
    }
    (format!("[Chunky] No task is running for {name}."), 0)
}

moddedmc_api::export_mod!(Chunky::default());
