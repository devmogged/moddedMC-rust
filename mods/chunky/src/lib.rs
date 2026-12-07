//! Chunky-style world pregeneration through the moddedMC interfaces.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs,
    path::PathBuf,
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
mod patterns;
mod shapes;
mod trim;

use patterns::{RegionCache, Snapshot};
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

    fn effective_pattern(self) -> Pattern {
        if self.shape.uses_both_radii() && !matches!(self.pattern, Pattern::Loop | Pattern::World) {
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
    Chunk {
        index: u64,
        pos: ChunkPos,
        generated: bool,
    },
    Checkpoint,
    Wake,
}

fn launch(
    chunks: Chunks,
    world: &str,
    selection: Selection,
    skip: u64,
    csv_name: Option<String>,
) -> bool {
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
    Some(format!("{}.properties", world.replace(':', "_")))
}

fn legacy_task_file(world: &str) -> Option<PathBuf> {
    let name = legacy_task_name(world)?;
    Some(moddedmc_api::data_dir().join("tasks").join(name))
}

/// Chunky-style properties: the selection and how many chunks are done.
fn task_text(s: Selection, done: u64) -> String {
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
{snapshot}",
        s.center_x,
        s.center_z,
        s.radius,
        s.shape.name(),
        s.pattern.checkpoint_name(),
        s.rate_limit
    )
}

fn parse_task(text: &str) -> Option<(Selection, u64)> {
    let value = |key: &str| {
        text.lines()
            .filter_map(|line| line.trim().split_once('='))
            .find_map(|(name, value)| (name == key).then_some(value.trim()))
    };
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
    let done = value("chunks")?.parse::<u64>().ok()?;
    (done <= selection.total()).then_some((selection, done))
}

fn read_task(world: &str) -> Option<(Selection, u64)> {
    let file = task_file(world);
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let legacy = legacy_task_file(world)?;
            let text = fs::read_to_string(&legacy).ok()?;
            if let Some(parent) = file.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::rename(&legacy, &file);
            text
        }
        Err(_) => return None,
    };
    parse_task(&text)
}

fn remove_saved_task(world: &str) -> std::io::Result<bool> {
    let snapshot = read_task(world).and_then(|(selection, _)| selection.snapshot);
    let mut removed = false;
    let mut paths = vec![task_file(world)];
    if let Some(legacy) = legacy_task_file(world) {
        paths.push(legacy);
    }
    for path in paths {
        match fs::remove_file(path) {
            Ok(()) => removed = true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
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

fn save_task(task: &Task, prefix: u64) {
    let _checkpoint = lock(&task.checkpoint);
    if task.cancelled.load(Relaxed) {
        return;
    }
    let selection = Selection {
        rate_limit: task.rate_limit.load(Relaxed),
        snapshot: task.snapshot.get().copied().or(task.selection.snapshot),
        ..task.selection
    };
    if selection.pattern.is_list() && selection.snapshot.is_none() {
        return;
    }
    if let Err(err) = write_checkpoint(&task.world, selection, prefix) {
        moddedmc_api::warn(&format!(
            "[Chunky] can't save the task for {}: {err}",
            task.world
        ));
    }
}

fn write_checkpoint(world: &str, selection: Selection, prefix: u64) -> std::io::Result<()> {
    let file = task_file(world);
    let temp = file.with_extension("tmp");
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(&temp, task_text(selection, prefix))?;
    fs::rename(temp, file)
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
    save_task(task, sent);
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
        while sent < total && pending.len() < limit && !paused() && !ended() {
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
            let status = if config.force_load_existing_chunks {
                moddedmc_api::abi::REGION_STATUS_UNKNOWN
            } else {
                cache.status(chunks, &task.world, pos)
            };
            if status == moddedmc_api::abi::REGION_STATUS_FULL {
                positions.next();
                sent += 1;
                task.done.fetch_add(1, Relaxed);
                *lock(&task.current) = pos;
                continue;
            }
            let now = Instant::now();
            if rate.wake_at(now, pending.len()) > now {
                break;
            }
            positions.next();
            let generation = rate.submitted(now);
            let events = task.events.clone();
            let Some(ticket) = tickets.acquire(&task.world, pos.0, pos.1, 0, false) else {
                task.stopping.store(true, Relaxed);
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
            let accepted = if config.force_load_existing_chunks
                || patterns::requires_full_generation(status)
            {
                chunks.generate_full(&task.world, pos.0, pos.1, complete)
            } else {
                chunks.ensure_generated(&task.world, pos.0, pos.1, complete)
            };
            if !accepted {
                task.stopping.store(true, Relaxed);
                break;
            }
            *lock(&task.current) = pos;
            pending.insert(sent, generation);
            sent += 1;
        }
        if pending.is_empty() && (sent == total || ended()) {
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
            save_task(task, completed_prefix(&pending, sent, failed_at));
            checkpoint_at = now + PROGRESS_EVERY;
        }
        let next_periodic = checkpoint_at.min(report_at).min(player_check_at);
        let next_wake =
            if sent < total && pending.len() < limit && !paused() && !ended() && rate.limit > 0 {
                next_periodic.min(rate.wake_at(now, pending.len()))
            } else {
                next_periodic
            };
        match receive.recv_timeout(next_wake.saturating_duration_since(Instant::now())) {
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
                    task.stopping.store(true, Relaxed);
                }
            }
            Ok(Event::Checkpoint) => {
                let prefix = completed_prefix(&pending, sent, failed_at);
                save_task(task, prefix);
                checkpoint_at = Instant::now() + PROGRESS_EVERY;
            }
            Ok(Event::Wake) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => task.stopping.store(true, Relaxed),
        }
    }

    if task.stopping.load(Relaxed) && !task.cancelled.load(Relaxed) {
        save_task(task, sent.min(failed_at));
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
            moddedmc_api::info(&format!(
                "[Chunky] Task finished for {}. Processed: {} chunks (100.00%), Total time: {}",
                task.world,
                task.done.load(Relaxed),
                clock(task.started.elapsed().as_secs_f64())
            ));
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
        if let Some((selection, prefix)) = read_task(dimension)
            && launch(chunks, dimension, selection, prefix, None)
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

static SELECTED_WORLD: Mutex<Option<String>> = Mutex::new(None);
static PENDING: LazyLock<Mutex<HashMap<Option<String>, PendingAction>>> =
    LazyLock::new(Default::default);
static COMMAND_SERIAL: Mutex<()> = Mutex::new(());

enum PendingAction {
    Start {
        dimension: String,
        selection: CommandSelection,
        expected: String,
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

    fn exists(&self) -> bool {
        self.running.is_some() || self.saved.is_some() || self.trimming.is_some()
    }

    fn current(&self) -> bool {
        let current_trim = trim::active(&self.dimension);
        let same_trim = match (&self.trimming, current_trim) {
            (Some(expected), Some(current)) => Arc::ptr_eq(expected, &current),
            (None, None) => true,
            _ => false,
        };
        same_trim
            && match (&self.running, lock(&TASKS).running.get(&self.dimension)) {
                (Some(expected), Some(live)) => Arc::ptr_eq(expected, live),
                (None, None) => self.saved == checkpoint_contents(&self.dimension),
                _ => false,
            }
    }
}

fn checkpoint_contents(dimension: &str) -> Option<String> {
    read_task(dimension).map(|(selection, done)| task_text(selection, done))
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
}

static BOSS_BARS: OnceLock<(content::Content, Effects, Entities)> = OnceLock::new();

fn show_progress(world: content::World<'_>, tick: u64, _: &[content::ContentEvent]) {
    if !tick.is_multiple_of(20) || config::get().silent {
        return;
    }
    let Some(&(_, effects, entities)) = BOSS_BARS.get() else {
        return;
    };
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
            // Chunky 1.5.66 uses the gamemaster default for its progress HUD.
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
        };
        interfaces.chunks.require_region_status()?;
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
        let start_world = world_node(&mut nodes, 6, START);
        words(
            &mut nodes,
            start_world,
            &[
                ("shape", Some(START)),
                ("x", None),
                ("z", Some(START)),
                ("radius_x", Some(START)),
                ("radius_z", Some(START)),
            ],
        );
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
        nodes.push(lit(None, "help", Some(HELP)));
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
        let trim = nodes.len() as u32;
        nodes.push(lit(None, "trim", Some(TRIM)));
        let trim_world = world_node(&mut nodes, trim, TRIM);
        words(
            &mut nodes,
            trim_world,
            &[
                ("shape", Some(TRIM)),
                ("x", None),
                ("z", Some(TRIM)),
                ("radius_x", Some(TRIM)),
                ("radius_z", Some(TRIM)),
            ],
        );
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
                "[Chunky] Selection: world, center, spawn, worldborder, radius, corners, shape, pattern, selection. Tasks: start, pause, continue, cancel, confirm, progress, limit, quiet, silent, reload, debug map, trim.".to_owned(), 1,
            ),
            TRIM | TRIM_INSIDE | TRIM_OUTSIDE => {
                let inside = tag == TRIM_INSIDE;
                let filter = api.commands.string(&command, "filters").unwrap_or_default();
                let prepared = start_selection(api.commands, &command, name).zip(trim::filters(&filter, std::time::SystemTime::now()));
                if !api.chunks.supports_saved_trim() {
                    ("[Chunky] This host cannot trim saved chunks.".to_owned(), 0)
                } else if let Some((configured, bounds)) = prepared {
                    let selection = configured.selection;
                    lock(&PENDING).insert(actor(), PendingAction::Trim { dimension: name.to_owned(), selection, inside, bounds });
                    let side = if inside { "inside" } else { "outside" };
                    (format!("{}\n[Chunky] Use /chunky confirm to delete saved chunks {side} this selection in {name}. Filters: {filter}", describe_selection(name, selection)), 1)
                } else {
                    ("[Chunky] Invalid trim selection or filters.".to_owned(), 0)
                }
            }
            DEBUG_MAP => {
                let selection = lock(&COMMAND_SELECTION).selection;
                match generation_map::start(api.chunks, name.to_owned(), selection) {
                    Ok(()) => (format!("[Chunky] Scanning chunks for a generation map of {name}."), 1),
                    Err(error) => (format!("[Chunky] Couldn't start a generation map: {error}"), 0),
                }
            },
            SILENT => {
                let silent = !config::get().silent;
                config::update(|config| config.silent = silent);
                (format!("[Chunky] Silent mode: {silent}."), 1)
            }
            QUIET => {
                let Some(interval) = api.commands.integer(&command, "interval") else { return 0 };
                let interval = interval.max(0) as u32;
                config::update(|config| config.update_interval = interval);
                (format!("[Chunky] Progress interval: {interval} seconds."), 1)
            }
            RELOAD => if config::reload() {
                ("[Chunky] Configuration reloaded.".to_owned(), 1)
            } else {
                ("[Chunky] Configuration reload rejected.".to_owned(), 0)
            },
            RELOAD_TASKS => {
                if lock(&TASKS).running.is_empty() {
                    lock(&PENDING).clear();
                    ("[Chunky] Checkpoints reloaded.".to_owned(), 1)
                } else {
                    ("[Chunky] Wait for running tasks before reloading checkpoints.".to_owned(), 0)
                }
            }
            WORLD => {
                *lock(&SELECTED_WORLD) = Some(name.to_owned());
                (format!("[Chunky] Selected world {name}."), 1)
            }
            SPAWN | WORLD_BORDER => match api.world.selection_bounds(name) {
                Some(bounds) if tag == SPAWN => (update_selection(name, |s| {
                    s.center_x = f64::from(bounds.spawn.x);
                    s.center_z = f64::from(bounds.spawn.z);
                }), 1),
                Some(bounds) => {
                    if requested.is_some() {
                        *lock(&SELECTED_WORLD) = Some(name.to_owned());
                    }
                    (update_selection(name, |s| {
                        s.center_x = bounds.border_center_x;
                        s.center_z = bounds.border_center_z;
                        let radius = (bounds.border_diameter / 2.0).clamp(0.0, MAX_RADIUS);
                        s.radius = radius;
                        s.radius_z = None;
                    }), 1)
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
                describe_selection(
                    name,
                    lock(&COMMAND_SELECTION).selection,
                ),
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
            START => {
                let Some(configured) = start_selection(api.commands, &command, name) else {
                    api.commands.feedback(&command, "[Chunky] Invalid start selection.");
                    return 0;
                };
                if lock(&TASKS).running.contains_key(name) {
                    (format!("[Chunky] A task is already running for {name}."), 0)
                } else if let Some(expected) = checkpoint_contents(name) {
                    lock(&PENDING).insert(actor(), PendingAction::Start {
                        dimension: name.to_owned(), selection: configured, expected,
                    });
                    (format!("[Chunky] {name} has a saved task. Use /chunky continue or /chunky confirm to replace it."), 1)
                } else {
                    start_task(api.chunks, name, configured)
                }
            }
            CANCEL => {
                let targets: Vec<_> = task_worlds(api.world, requested.as_deref())
                    .map(TaskTarget::capture).filter(TaskTarget::exists).collect();
                if targets.is_empty() {
                    (format!("[Chunky] No task is running or saved for {name}."), 0)
                } else {
                    lock(&PENDING).insert(actor(), PendingAction::Cancel(targets));
                    ("[Chunky] Use /chunky confirm to cancel the selected tasks.".to_owned(), 1)
                }
            },
            CONFIRM => match lock(&PENDING).remove(&actor()) {
                Some(PendingAction::Trim { dimension, selection, inside, bounds }) => {
                    let idle = {
                        let tasks = lock(&TASKS);
                        !tasks.stopping && !tasks.running.contains_key(&dimension)
                    };
                    if !idle || checkpoint_contents(&dimension).is_some() {
                        (format!("[Chunky] Finish or cancel the generation task for {dimension} before trimming."), 0)
                    } else {
                        match trim::start(api.chunks, dimension.clone(), selection, inside, bounds) {
                            Ok(()) => (format!("[Chunky] Started trim for {dimension}."), 1),
                            Err(error) => (format!("[Chunky] Couldn't start trim for {dimension}: {error}"), 0),
                        }
                    }
                }
                Some(PendingAction::Start { dimension, selection, expected })
                    if checkpoint_contents(&dimension).as_deref() == Some(expected.as_str()) => {
                    start_task(api.chunks, &dimension, selection)
                }
                Some(PendingAction::Cancel(targets)) => {
                    let mut result = 0;
                    for target in targets.into_iter().filter(TaskTarget::current) {
                        if let Some(cancelled) = target.trimming {
                            cancelled.store(true, Relaxed);
                            api.commands.feedback(&command, &format!("[Chunky] Cancelling trim for {}.", target.dimension));
                            result = 1;
                            if target.running.is_none() && target.saved.is_none() {
                                continue;
                            }
                        }
                        let (message, success) = task_command(api.chunks, &target.dimension, CANCEL);
                        api.commands.feedback(&command, &message);
                        result |= success;
                    }
                    if result != 0 { return result; }
                    ("[Chunky] None of the tasks still match the confirmation.".to_owned(), 0)
                }
                _ => ("[Chunky] No current action to confirm.".to_owned(), 0),
            },
            PAUSE | CONTINUE | PROGRESS => {
                let mut result = 0;
                for dimension in task_worlds(api.world, requested.as_deref()) {
                    let (message, success) = task_command(api.chunks, dimension, tag);
                    if success != 0 {
                        api.commands.feedback(&command, &message);
                        result |= success;
                    }
                }
                if result != 0 { return result; }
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

fn start_task(chunks: Chunks, name: &str, configured: CommandSelection) -> (String, i32) {
    let mut selection = configured.selection;
    selection.pattern = selection.effective_pattern();
    if launch(chunks, name, selection, 0, configured.csv_name.clone()) {
        (
            format!(
                "[Chunky] Task started for {name} at {}, {} with radius {}.",
                selection.center_x, selection.center_z, selection.radius
            ),
            1,
        )
    } else {
        (format!("[Chunky] Could not start a task for {name}."), 0)
    }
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
    } else if let Some((mut selection, done)) = read_task(name) {
        selection.rate_limit = rate;
        write_checkpoint(name, selection, done)?;
    }
    lock(&COMMAND_SELECTION).selection.rate_limit = rate;
    Ok(())
}

fn task_command(chunks: Chunks, name: &str, tag: u64) -> (String, i32) {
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
        && let Some((selection, done)) = read_task(name)
        && launch(chunks, name, selection, done, None)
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
        && let Some((selection, done)) = read_task(name)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternate_patterns_follow_release_order_and_resume_the_exact_suffix() {
        let selection = Selection {
            radius: 16.0,
            ..Selection::default()
        };
        for (pattern, expected) in [
            (
                Pattern::Loop,
                [
                    (-1, -1),
                    (-1, 0),
                    (-1, 1),
                    (0, -1),
                    (0, 0),
                    (0, 1),
                    (1, -1),
                    (1, 0),
                    (1, 1),
                ],
            ),
            (
                Pattern::Spiral,
                [
                    (0, 0),
                    (1, 0),
                    (1, -1),
                    (0, -1),
                    (-1, -1),
                    (-1, 0),
                    (-1, 1),
                    (0, 1),
                    (1, 1),
                ],
            ),
            (
                Pattern::Concentric,
                [
                    (0, 0),
                    (1, 0),
                    (1, -1),
                    (0, -1),
                    (-1, -1),
                    (-1, 0),
                    (-1, 1),
                    (0, 1),
                    (1, 1),
                ],
            ),
            (
                Pattern::Strip,
                [
                    (-1, -1),
                    (0, -1),
                    (1, -1),
                    (-1, 0),
                    (0, 0),
                    (1, 0),
                    (-1, 1),
                    (0, 1),
                    (1, 1),
                ],
            ),
            (
                Pattern::Region,
                [
                    (0, 0),
                    (0, 1),
                    (1, 0),
                    (1, 1),
                    (0, -1),
                    (1, -1),
                    (-1, -1),
                    (-1, 0),
                    (-1, 1),
                ],
            ),
        ] {
            let selection = Selection {
                pattern,
                rate_limit: 27,
                ..selection
            };
            let expected = expected.map(|(x, z)| ChunkPos(x, z));
            for prefix in 0..=selection.total() {
                let (resumed, done) = parse_task(&task_text(selection, prefix)).unwrap();
                assert_eq!(resumed.pattern, pattern);
                assert_eq!(resumed.rate_limit, 27);
                assert_eq!(
                    resumed
                        .chunks_from(done, resumed.total())
                        .collect::<Vec<_>>(),
                    expected[prefix as usize..]
                );
            }
        }
    }

    #[test]
    fn region_pattern_seeks_across_full_and_partial_regions() {
        let selection = Selection {
            center_x: -16.0,
            center_z: 224.0,
            radius: 800.0,
            pattern: Pattern::Region,
            ..Selection::default()
        };
        let total = selection.total();
        let all = selection.chunks_from(0, total).collect::<Vec<_>>();
        assert_eq!(
            all.iter().collect::<std::collections::HashSet<_>>().len() as u64,
            total
        );
        for start in [1, 1024, 1025, total / 2, total - 1, total] {
            assert_eq!(
                selection.chunks_from(start, total).collect::<Vec<_>>(),
                all[start as usize..]
            );
        }
        assert_eq!(
            (0..4).map(hilbert_offset).collect::<Vec<_>>(),
            [(0, 0), (0, 1), (1, 1), (1, 0)]
        );
        assert_eq!(hilbert_offset(1023), (31, 0));
    }

    #[test]
    fn completion_budget_includes_in_flight_work_and_expires_old_samples() {
        let now = Instant::now();
        let mut rate = CompletionRate::new(now);
        rate.update(now, 2);
        let first = now + Duration::from_millis(500);
        assert!(rate.wake_at(now, 0) > now);
        assert_eq!(rate.wake_at(first, 0), first);
        let generation = rate.submitted(first);
        let second = now + Duration::from_secs(1);
        assert!(rate.wake_at(second, 2) > second);
        rate.record(second, generation);
        assert!(rate.wake_at(second, 1) > second);
        assert_eq!(rate.wake_at(second, 0), second);

        let later = second + Duration::from_millis(RATE_WINDOW_MS + RATE_SLOT_MS);
        assert!(rate.wake_at(later, 0) <= later);
        assert_eq!(rate.completed, 0);
        rate.update(later, 1);
        rate.record(later, generation);
        assert_eq!(rate.completed, 0);
        rate.update(later, 0);
        assert_eq!(rate.wake_at(later, 10), later);
    }

    #[test]
    fn circle_totals_match_the_selected_chunks() {
        for radius in [1.0, 17.0, 100.0, 500.0] {
            let selection = Selection {
                radius,
                shape: Shape::Circle,
                pattern: Pattern::Legacy,
                ..Selection::default()
            };
            assert_eq!(
                selection.total(),
                selection.chunks_from(0, selection.total()).count() as u64
            );
        }
    }

    #[test]
    fn release_ring_order_and_resume_cover_exact_bounding_square() {
        for radius in [32.0, 512.0, 1552.0] {
            let selection = Selection {
                radius,
                ..Selection::default()
            };
            let r = selection.radius_chunks();
            let central = r.min(31);
            let total = selection.total();
            let positions: Vec<_> = selection.chunks_from(0, total).collect();
            assert_eq!(positions[0], ChunkPos(-central, -central));
            assert_eq!(
                positions[(2 * central + 1) as usize],
                ChunkPos(-central, -central + 1)
            );
            assert_eq!(
                positions
                    .iter()
                    .copied()
                    .collect::<std::collections::HashSet<_>>()
                    .len() as u64,
                total
            );
            assert!(positions.iter().all(|p| p.0.abs() <= r && p.1.abs() <= r));
            if r > 31 {
                let index = 63 * 63;
                assert_eq!(positions[index], ChunkPos(-r.min(95), -32));
            }
            for start in [0, total / 2, total - 1, total] {
                assert_eq!(
                    selection.chunks_from(start, total).collect::<Vec<_>>(),
                    positions[start as usize..]
                );
            }
        }
    }

    #[test]
    fn release_circle_counts_skipped_positions_but_generates_only_shape() {
        let selection = Selection {
            radius: 32.0,
            shape: Shape::Circle,
            ..Selection::default()
        };
        assert_eq!(selection.total(), 25);
        assert_eq!(
            selection
                .chunks_from(0, 25)
                .filter(|p| selection.contains(*p))
                .count(),
            21
        );
    }

    #[test]
    fn rings_cover_the_square_once() {
        let selection = Selection {
            center_x: 40.0,
            center_z: -100.0,
            radius: 100.0,
            shape: Shape::Square,
            pattern: Pattern::Legacy,
            ..Selection::default()
        };
        let chunks: Vec<_> = selection.chunks_from(0, selection.total()).collect();
        let unique: std::collections::HashSet<_> = chunks.iter().copied().collect();
        assert_eq!(unique.len(), chunks.len());
        // Chunky: center chunks 2 and -7, ceil(100 / 16) = 7 rings, so 15 by 15 chunks.
        let xs = chunks.iter().map(|c| c.0);
        let zs = chunks.iter().map(|c| c.1);
        assert_eq!((xs.clone().min(), xs.max()), (Some(-5), Some(9)));
        assert_eq!((zs.clone().min(), zs.max()), (Some(-14), Some(0)));
        assert_eq!(chunks.len(), 15 * 15);
        assert_eq!(chunks[0], ChunkPos(2, -7));
    }

    #[test]
    fn resumed_iterator_matches_the_exact_suffix_for_both_shapes() {
        for shape in [Shape::Square, Shape::Circle] {
            let selection = Selection {
                center_x: -40.0,
                center_z: 56.0,
                radius: 100.0,
                shape,
                pattern: Pattern::Legacy,
                ..Selection::default()
            };
            let (cx, cz) = selection.center_chunk();
            let reference = (0..=selection.radius_chunks())
                .flat_map(|ring| ring_chunks(cx, cz, ring))
                .filter(|chunk| selection.contains(*chunk))
                .collect::<Vec<_>>();
            let total = selection.total();
            assert_eq!(reference.len() as u64, total);

            for start in [0, 1, 8, 9, total / 2, total - 1, total] {
                let expected = reference
                    .iter()
                    .skip(start as usize)
                    .copied()
                    .collect::<Vec<_>>();
                let resumed = selection.chunks_from(start, total).collect::<Vec<_>>();
                assert_eq!(resumed, expected, "start={start}");
            }
        }
    }

    #[test]
    fn task_checkpoint_round_trips_and_accepts_legacy_whitespace() {
        let selection = Selection {
            center_x: -40.0,
            center_z: 56.0,
            radius: 100.0,
            radius_z: None,
            shape: Shape::Circle,
            pattern: Pattern::Ring,
            rate_limit: 0,
            snapshot: None,
        };
        let done = selection.total() / 2;
        let text = task_text(selection, done);
        let (parsed, parsed_done) = parse_task(&text).unwrap();
        assert_eq!(parsed.center_x, selection.center_x);
        assert_eq!(parsed.center_z, selection.center_z);
        assert_eq!(parsed.radius, selection.radius);
        assert_eq!(parsed.shape, selection.shape);
        assert_eq!(parsed.pattern, Pattern::Ring);
        assert_eq!(parsed_done, done);

        // Checkpoints written by older builds may contain leading whitespace
        // before a property name; loading trims it before matching the key.
        let legacy = text.replace("radius=", "\tradius=");
        let (parsed_legacy, legacy_done) = parse_task(&legacy).unwrap();
        assert_eq!(parsed_legacy.radius, selection.radius);
        assert_eq!(legacy_done, done);

        let old = task_text(
            Selection {
                pattern: Pattern::Legacy,
                ..selection
            },
            1,
        )
        .replace("order=legacy\n", "");
        let (parsed_old, old_done) = parse_task(&old).unwrap();
        assert_eq!(parsed_old.pattern, Pattern::Legacy);
        assert_eq!(old_done, 1);
        assert_eq!(
            parsed_old.chunks_from(0, parsed_old.total()).next(),
            Some(ChunkPos(-3, 3))
        );
    }

    #[test]
    fn task_checkpoint_rejects_unknown_shapes_invalid_centers_and_excess_progress() {
        let text = task_text(Selection::default(), 0);
        assert!(parse_task(&text.replace("shape=square", "shape=unknown")).is_none());
        assert!(parse_task(&text.replace("center-x=0", "center-x=30000000")).is_some());
        assert!(parse_task(&text.replace("center-x=0", "center-x=30000001")).is_none());
        assert!(parse_task(&text.replace("chunks=0", "chunks=99999")).is_none());
    }

    #[test]
    fn task_file_names_are_safe_and_dimension_specific() {
        let unsafe_dimension = task_file_name("test:../../outside");
        assert!(!unsafe_dimension.contains('/') && !unsafe_dimension.contains('\\'));
        assert_ne!(task_file_name("test:dim"), task_file_name("test_dim"));
        assert_eq!(
            legacy_task_name("minecraft:overworld").as_deref(),
            Some("minecraft_overworld.properties")
        );
        assert!(legacy_task_name("test:../../outside").is_none());
    }

    #[test]
    fn checkpoint_only_skips_the_completed_prefix() {
        let pending = BTreeMap::from([(3, 0), (5, 0), (7, 0)]);
        assert_eq!(completed_prefix(&pending, 9, u64::MAX), 3);
        assert_eq!(completed_prefix(&pending, 9, 2), 2);
        assert_eq!(completed_prefix(&BTreeMap::new(), 9, 4), 4);
        assert_eq!(completed_prefix(&BTreeMap::new(), 9, u64::MAX), 9);
    }
}
#[test]
fn asymmetric_selection_restores_strip_coordinates_at_every_prefix() {
    let mut selection = Selection::default();
    selection.set_radii(16.0, 32.5);
    assert_eq!(selection.shape, Shape::Rectangle);
    selection.pattern = selection.effective_pattern();
    assert_eq!(selection.pattern, Pattern::Strip);
    let all: Vec<_> = selection.chunks_from(0, selection.total()).collect();
    assert_eq!(all.len(), 21);
    assert_eq!(all[0], ChunkPos(-1, -3));
    assert_eq!(all[20], ChunkPos(1, 3));
    for (index, tail) in (0..all.len()).map(|index| (index, &all[index..])) {
        let (restored, done) = parse_task(&task_text(selection, index as u64)).unwrap();
        assert_eq!(restored.radius_z(), 32.5);
        assert!(
            restored
                .chunks_from(done, restored.total())
                .eq(tail.iter().copied())
        );
    }
}

#[test]
fn release_shapes_clip_chunk_centers_and_radius_supports_units() {
    let mut selection = Selection {
        radius: 32.0,
        ..Selection::default()
    };
    for &(name, shape) in &Shape::NAMES {
        assert_eq!(Shape::parse(name), Some(shape));
        selection.shape = shape;
        assert!(selection.contains(ChunkPos(0, 0)));
        assert!(!selection.contains(ChunkPos(3, 0)));
        assert_eq!(
            selection.contains(ChunkPos(2, 2)),
            matches!(shape, Shape::Square | Shape::Rectangle | Shape::Triangle)
        );
    }
    assert_eq!(measure("-1.25c"), Some(-20.0));
    assert_eq!(radius_input("+0.5r", 32.0), Some(288.0));
    assert_eq!(radius_input("-1k", 32.0), None);
    assert_eq!(measure("NaN"), None);
}
