use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{self, BufRead, BufReader, BufWriter, Write},
};

use moddedmc_api::{
    abi::{REGION_STATUS_EMPTY, REGION_STATUS_FULL, REGION_STATUS_PARTIAL, REGION_STATUS_UNKNOWN},
    chunks::Chunks,
};

use super::{ChunkPos, Pattern, Selection, Task, hilbert_offset, task_file};

#[derive(Clone, Copy)]
pub(super) struct Snapshot {
    pub id: u64,
    pub total: u64,
}

impl Snapshot {
    fn path(self, world: &str) -> std::path::PathBuf {
        task_file(world).with_extension(format!("{:016x}.csv", self.id))
    }

    pub fn read(self, world: &str) -> io::Result<Vec<ChunkPos>> {
        let positions = read_csv(File::open(self.path(world))?)?;
        if positions.len() as u64 != self.total || snapshot_id(&positions) != self.id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "task snapshot changed",
            ));
        }
        Ok(positions)
    }

    fn write(world: &str, positions: &[ChunkPos]) -> io::Result<Self> {
        let snapshot = Self {
            id: snapshot_id(positions),
            total: positions.len() as u64,
        };
        write_csv(&snapshot.path(world), positions)?;
        Ok(snapshot)
    }

    pub fn remove(self, world: &str) {
        let _ = fs::remove_file(self.path(world));
    }
}

fn write_csv(file: &std::path::Path, positions: &[ChunkPos]) -> io::Result<()> {
    let temp = file.with_extension("csv.tmp");
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut out = BufWriter::new(File::create(&temp)?);
    for &ChunkPos(x, z) in positions {
        writeln!(out, "{x},{z}")?;
    }
    out.flush()?;
    out.get_ref().sync_all()?;
    drop(out);
    fs::rename(temp, file)
}

fn world_csv_name(world: &str) -> String {
    world_file_name(world, "csv")
}

pub(super) fn world_file_name(world: &str, extension: &str) -> String {
    let name = world.strip_prefix("minecraft:").unwrap_or(world);
    if matches!(name, "overworld" | "the_nether" | "the_end") {
        format!("{name}.{extension}")
    } else {
        // The entire dimension ID keeps datapack paths and namespaces distinct.
        let mut file = super::task_file_name(world);
        file.truncate(file.len() - ".properties".len());
        format!("{file}.{extension}")
    }
}

fn snapshot_id(positions: &[ChunkPos]) -> u64 {
    // A stable fingerprint across process and compiler upgrades.
    let mut hash = 0xcbf29ce484222325_u64;
    for &ChunkPos(x, z) in positions {
        for byte in x.to_le_bytes().into_iter().chain(z.to_le_bytes()) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    }
    hash
}

pub(super) fn valid_csv_name(name: &str) -> bool {
    !name.is_empty()
        && !matches!(name, "." | "..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn read_csv(file: impl io::Read) -> io::Result<Vec<ChunkPos>> {
    let mut positions = Vec::new();
    for line in BufReader::new(file).lines() {
        let line = line?;
        let mut fields = line.split(',');
        let Some(x) = fields.next().and_then(|field| field.parse::<i32>().ok()) else {
            continue;
        };
        let Some(z) = fields.next().and_then(|field| field.parse::<i32>().ok()) else {
            continue;
        };
        positions.push(ChunkPos(x, z));
    }
    Ok(positions)
}

pub(super) fn prepare(
    chunks: Chunks,
    task: &Task,
    csv_name: Option<&str>,
    mut stopped: impl FnMut() -> bool,
) -> io::Result<(Vec<ChunkPos>, Snapshot)> {
    if let Some(snapshot) = task.selection.snapshot {
        return Ok((snapshot.read(&task.world)?, snapshot));
    }

    let positions = match task.selection.pattern {
        Pattern::Csv => {
            let name = csv_name
                .filter(|name| valid_csv_name(name))
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "CSV pattern requires a file name",
                    )
                })?;
            let dir = moddedmc_api::data_dir();
            let file = format!("{name}.csv");
            let input = match File::open(dir.join("data").join(&file)) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => File::open(dir.join(&file))?,
                result => result?,
            };
            read_csv(input)?
        }
        Pattern::World => scan_world(chunks, task, &mut stopped)?,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a list pattern",
            ));
        }
    };
    if stopped() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    if task.selection.pattern == Pattern::World {
        let export = moddedmc_api::data_dir()
            .join("data")
            .join(world_csv_name(&task.world));
        write_csv(&export, &positions)?;
    }
    let snapshot = Snapshot::write(&task.world, &positions)?;
    Ok((positions, snapshot))
}

pub(super) fn region_status(chunks: Chunks, world: &str, region: ChunkPos) -> Option<[u8; 1024]> {
    let (tx, rx) = std::sync::mpsc::channel();
    if !chunks.region_status(world, region.0, region.1, move |status| {
        let _ = tx.send(status);
    }) {
        return None;
    }
    rx.recv().ok().flatten()
}

fn scan_world(
    chunks: Chunks,
    task: &Task,
    stopped: &mut impl FnMut() -> bool,
) -> io::Result<Vec<ChunkPos>> {
    let regions = chunks
        .saved_regions(&task.world)
        .ok_or_else(|| io::Error::other("saved region catalog unavailable"))?;
    let mut full = HashSet::new();
    let mut partial = Vec::new();
    let mut ordered = Vec::new();
    let selection = task.selection;
    let (cx, cz) = selection.center_chunk();
    let (rx, rz) = (cx >> 5, cz >> 5);
    let radius_x = (selection.radius_chunks() + 31) / 32;
    let radius_z = (selection.depth_chunks() + 31) / 32;
    for (x, z) in regions {
        if x.abs_diff(rx) > radius_x as u32 || z.abs_diff(rz) > radius_z as u32 {
            continue;
        }
        if stopped() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let status = region_status(chunks, &task.world, ChunkPos(x, z))
            .ok_or_else(|| io::Error::other("saved region status unavailable"))?;
        for index in 0..1024 {
            let (dx, dz) = hilbert_offset(index);
            let pos = ChunkPos(x * 32 + dx, z * 32 + dz);
            match status[(dz * 32 + dx) as usize] {
                REGION_STATUS_FULL => {
                    full.insert(pos);
                    if selection.in_bounds(pos) {
                        ordered.push(pos);
                    }
                }
                REGION_STATUS_PARTIAL => partial.push(pos),
                _ => {}
            }
        }
    }
    append_interior(selection, &full, &partial, &mut ordered);
    Ok(ordered)
}

fn neighbors(ChunkPos(x, z): ChunkPos) -> impl Iterator<Item = ChunkPos> {
    (-1..=1).flat_map(move |dx| {
        (-1..=1).filter_map(move |dz| (dx != 0 || dz != 0).then_some(ChunkPos(x + dx, z + dz)))
    })
}

fn append_interior(
    selection: Selection,
    full: &HashSet<ChunkPos>,
    partial: &[ChunkPos],
    ordered: &mut Vec<ChunkPos>,
) {
    let partial_set: HashSet<_> = partial.iter().copied().collect();
    let mut queue = VecDeque::new();
    let mut exterior = HashSet::new();
    for &pos in partial {
        if neighbors(pos)
            .any(|neighbor| !full.contains(&neighbor) && !partial_set.contains(&neighbor))
        {
            queue.push_back(pos);
            exterior.insert(pos);
        }
    }
    while let Some(pos) = queue.pop_front() {
        for neighbor in neighbors(pos) {
            if partial_set.contains(&neighbor) && exterior.insert(neighbor) {
                queue.push_back(neighbor);
            }
        }
    }
    ordered.extend(
        partial
            .iter()
            .copied()
            .filter(|pos| !exterior.contains(pos) && selection.in_bounds(*pos)),
    );
}

#[derive(Default)]
pub(super) struct RegionCache {
    regions: HashMap<ChunkPos, Box<[u8; 1024]>>,
    pending: Option<ChunkPos>,
}

impl RegionCache {
    pub fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    /// The next position stays at the head of the iterator until its status is
    /// ready. The host owns one callback; only the worker can advance the task.
    pub fn poll(
        &mut self,
        pos: ChunkPos,
        force: bool,
        active: impl Fn() -> bool,
        request: impl FnOnce(ChunkPos) -> bool,
    ) -> Option<u8> {
        if self.waiting() || !active() {
            return None;
        }
        if force {
            return Some(REGION_STATUS_UNKNOWN);
        }
        let (region, index) = Self::key(pos);
        if let Some(statuses) = self.regions.get(&region) {
            return Some(statuses[index]);
        }
        self.pending = Some(region);
        if request(region) {
            return None;
        }
        // Rejected requests own no callback. Keep the previous fallback and
        // recheck a pause/cancellation that arrived inside the host call.
        self.complete(None);
        active().then_some(REGION_STATUS_UNKNOWN)
    }

    pub fn complete(&mut self, status: Option<Box<[u8; 1024]>>) {
        let Some(region) = self.pending.take() else {
            return;
        };
        if self.regions.len() >= 128 {
            self.regions.clear();
        }
        self.regions.insert(
            region,
            status.unwrap_or_else(|| Box::new([REGION_STATUS_UNKNOWN; 1024])),
        );
    }

    pub fn set_full(&mut self, pos: ChunkPos) {
        let (region, index) = Self::key(pos);
        if let Some(statuses) = self.regions.get_mut(&region) {
            statuses[index] = REGION_STATUS_FULL;
        }
    }

    fn key(ChunkPos(x, z): ChunkPos) -> (ChunkPos, usize) {
        (
            ChunkPos(x >> 5, z >> 5),
            ((z & 31) * 32 + (x & 31)) as usize,
        )
    }
}

pub(super) fn requires_full_generation(status: u8) -> bool {
    matches!(status, REGION_STATUS_EMPTY | REGION_STATUS_PARTIAL)
}

#[cfg(test)]
mod status_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn delayed_read_never_dispatches_after_pause_or_cancel() {
        let active = Cell::new(true);
        let pos = ChunkPos(-1, 33);
        let mut cache = RegionCache::default();
        let running = || active.get();
        let first = cache.poll(pos, false, running, |region| {
            assert_eq!(region, ChunkPos(-1, 1));
            true
        });
        assert_eq!(first, None);
        assert!(cache.waiting());
        // A checkpoint, wake or switch to force-load cannot overtake this read.
        assert_eq!(cache.poll(pos, true, running, |_| unreachable!()), None);
        active.set(false);
        let mut states = Box::new([REGION_STATUS_FULL; 1024]);
        states[63] = REGION_STATUS_PARTIAL;
        cache.complete(Some(states));
        assert!(!cache.waiting());
        for force in [false, true] {
            assert_eq!(cache.poll(pos, force, running, |_| unreachable!()), None);
        }
        // Only an explicit resume can release the same queued coordinate.
        active.set(true);
        assert_eq!(
            cache.poll(pos, false, running, |_| unreachable!()),
            Some(REGION_STATUS_PARTIAL)
        );
        cache.set_full(pos);
        assert_eq!(
            cache.poll(pos, false, running, |_| unreachable!()),
            Some(REGION_STATUS_FULL)
        );
    }

    #[test]
    fn completion_cannot_skip_a_checkpoint_or_overtake_the_next_position() {
        use crate::Event;
        use std::sync::mpsc;

        let mut cache = RegionCache::default();
        let (tx, rx) = mpsc::channel();
        let pos = ChunkPos(16, -1);
        let mut submitted = Vec::new();
        let mut queue = [pos, ChunkPos(32, -1)].into_iter().peekable();
        let cancelled = Cell::new(false);
        let active = || !cancelled.get();
        let mut pump = |cache: &mut RegionCache| {
            let next = *queue.peek().unwrap();
            if cache
                .poll(next, false, active, |region| {
                    assert_eq!(region, ChunkPos(0, -1));
                    tx.send(Event::Checkpoint).unwrap();
                    true
                })
                .is_some()
            {
                submitted.push(queue.next().unwrap());
            }
        };
        pump(&mut cache);
        // Before the delayed reply, a checkpoint and a cancel both wake the worker.
        assert!(matches!(rx.try_recv().unwrap(), Event::Checkpoint));
        pump(&mut cache);
        cancelled.set(true);
        tx.send(Event::Wake).unwrap();
        tx.send(Event::Region(Some(Box::new([REGION_STATUS_EMPTY; 1024]))))
            .unwrap();
        assert!(matches!(rx.try_recv().unwrap(), Event::Wake));
        pump(&mut cache);
        assert!(cache.waiting());
        let Event::Region(status) = rx.try_recv().unwrap() else {
            panic!("duplicate lookup");
        };
        cache.complete(status);
        pump(&mut cache);
        assert!(!cache.waiting());
        assert!(submitted.is_empty());
        assert_eq!(queue.peek(), Some(&pos));
    }

    #[test]
    fn rejected_or_unavailable_status_does_not_wait_or_mark_chunks_full() {
        let active = Cell::new(true);
        let mut cache = RegionCache::default();
        let pos = ChunkPos(0, 0);
        let running = || active.get();
        // A rejected host call may have raced with shutdown.
        assert_eq!(
            cache.poll(pos, false, running, |_| {
                active.set(false);
                false
            }),
            None
        );
        assert!(!cache.waiting());
        active.set(true);
        assert_eq!(
            cache.poll(pos, false, running, |_| unreachable!()),
            Some(REGION_STATUS_UNKNOWN)
        );
        let other = ChunkPos(32, 0);
        assert_eq!(cache.poll(other, false, running, |_| true), None);
        cache.complete(None);
        assert!(!cache.waiting());
        assert_eq!(
            cache.poll(other, false, running, |_| unreachable!()),
            Some(REGION_STATUS_UNKNOWN)
        );
    }
}
