use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{self, BufRead, BufReader, BufWriter, Write},
};

use moddedmc_api::{
    abi::{REGION_STATUS_EMPTY, REGION_STATUS_FULL, REGION_STATUS_PARTIAL, REGION_STATUS_UNKNOWN},
    chunks::Chunks,
};

use super::saved::Terrain;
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
        let positions = read_snapshot(File::open(self.path(world))?)?;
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

// An operator-supplied CSV is intentionally lenient. A snapshot written by
// this mod is not: otherwise an unreadable extra row or third column can be
// silently dropped before the position count and fingerprint are checked.
fn read_snapshot(file: impl io::Read) -> io::Result<Vec<ChunkPos>> {
    BufReader::new(file)
        .lines()
        .enumerate()
        .map(|(index, line)| {
            let line = line?;
            let invalid = || {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid task snapshot row {}", index + 1),
                )
            };
            let (x, z) = line.split_once(',').ok_or_else(invalid)?;
            let x = x.parse::<i32>().map_err(|_| invalid())?;
            let z = z.parse::<i32>().map_err(|_| invalid())?;
            Ok(ChunkPos(x, z))
        })
        .collect()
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
    // Freeze the source list at preparation, as upstream WorldChunkIterator does.
    let force_existing = super::config::get().force_load_existing_chunks;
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
        // WorldChunkIterator skips Empty before force-loading or filling holes.
        // region_metadata counts a saved Empty as partial for maps and rescans.
        let status = region_status(chunks, &task.world, ChunkPos(x, z))
            .ok_or_else(|| io::Error::other("saved region status unavailable"))?;
        collect_world_region(
            selection,
            ChunkPos(x, z),
            &status,
            force_existing,
            &mut full,
            &mut partial,
            &mut ordered,
        )?;
    }
    if !force_existing {
        append_interior(selection, &full, &partial, &mut ordered);
    }
    Ok(ordered)
}

fn collect_world_region(
    selection: Selection,
    ChunkPos(x, z): ChunkPos,
    status: &[u8; 1024],
    force_existing: bool,
    full: &mut HashSet<ChunkPos>,
    partial: &mut Vec<ChunkPos>,
    ordered: &mut Vec<ChunkPos>,
) -> io::Result<()> {
    for index in 0..1024 {
        let (dx, dz) = hilbert_offset(index);
        let pos = ChunkPos(x * 32 + dx, z * 32 + dz);
        // Include unlit Full chunks. A partial with a Full retrogen target
        // still needs the separate saved target from #5584.
        match Terrain::decode(status[(dz * 32 + dx) as usize]) {
            Terrain::Full { .. } | Terrain::Unfinished | Terrain::Partial if force_existing => {
                if selection.in_bounds(pos) {
                    ordered.push(pos);
                }
            }
            Terrain::Full { .. } | Terrain::Unfinished => {
                full.insert(pos);
                if selection.in_bounds(pos) {
                    ordered.push(pos);
                }
            }
            Terrain::Partial => partial.push(pos),
            Terrain::Missing => {}
            Terrain::Unknown if selection.in_bounds(pos) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unverified saved terrain at chunk ({}, {})", pos.0, pos.1),
                ));
            }
            Terrain::Unknown => {}
        }
    }
    Ok(())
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

#[derive(Debug, PartialEq, Eq)]
pub(super) enum RegionStep {
    SkipFull,
    Generate,
    Stop(&'static str),
}

struct RegionRead {
    statuses: Option<Box<[u8; 1024]>>,
    rechecked: bool,
}

#[derive(Default)]
pub(super) struct RegionCache {
    regions: HashMap<ChunkPos, RegionRead>,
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
    ) -> Option<RegionStep> {
        if self.waiting() || !active() {
            return None;
        }
        if force {
            return Some(RegionStep::Generate);
        }
        let (region, index) = Self::key(pos);
        if let Some(read) = self.regions.get(&region) {
            let Some(statuses) = &read.statuses else {
                return Some(RegionStep::Stop("region status unavailable"));
            };
            match statuses[index] {
                REGION_STATUS_FULL => return Some(RegionStep::SkipFull),
                REGION_STATUS_EMPTY | REGION_STATUS_PARTIAL => return Some(RegionStep::Generate),
                // Retry a transient unknown once per region, not once per slot.
                REGION_STATUS_UNKNOWN if !read.rechecked => {}
                REGION_STATUS_UNKNOWN => {
                    return Some(RegionStep::Stop("chunk status still unknown after recheck"));
                }
                _ => return Some(RegionStep::Stop("invalid chunk status")),
            }
        }
        self.pending = Some(region);
        if request(region) {
            return None;
        }
        // A rejected request owns no callback. Pause/cancel can race the call.
        self.pending = None;
        active().then_some(RegionStep::Stop("region status request rejected"))
    }

    pub fn complete(&mut self, status: Option<Box<[u8; 1024]>>) {
        let Some(region) = self.pending.take() else {
            return;
        };
        if let Some(read) = self.regions.get_mut(&region) {
            read.rechecked = true;
            // A completion can promote an earlier slot while this read is pending.
            // Only fill holes; never downgrade a slot we already know is full.
            if let (Some(old), Some(new)) = (&mut read.statuses, status) {
                for (slot, observed) in old.iter_mut().zip(new.iter()) {
                    if *slot == REGION_STATUS_UNKNOWN {
                        *slot = *observed;
                    }
                }
            } else {
                read.statuses = None;
            }
            return;
        }
        if self.regions.len() >= 128 {
            self.regions.clear();
        }
        self.regions.insert(
            region,
            RegionRead {
                statuses: status,
                rechecked: false,
            },
        );
    }

    pub fn set_full(&mut self, pos: ChunkPos) {
        let (region, index) = Self::key(pos);
        if let Some(read) = self.regions.get_mut(&region)
            && let Some(statuses) = &mut read.statuses
        {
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

#[cfg(test)]
mod status_tests {
    use super::*;

    #[test]
    fn fresh_selection_matches_the_release_iterator_factory() {
        use crate::Shape;

        for (_, shape) in Shape::NAMES {
            let selection = Selection {
                radius: 16.0,
                radius_z: Some(32.0),
                shape,
                ..Selection::default()
            };
            for pattern in [Pattern::World, Pattern::Loop] {
                let fresh = Selection {
                    pattern,
                    ..selection
                };
                assert_eq!(fresh.effective_pattern(), pattern, "{shape:?} {pattern:?}");
            }
            for pattern in [
                Pattern::Csv,
                Pattern::Ring,
                Pattern::Spiral,
                Pattern::Concentric,
                Pattern::Strip,
                Pattern::Region,
                Pattern::Legacy,
            ] {
                let fresh = Selection {
                    pattern,
                    ..selection
                };
                let expected = if matches!(shape, Shape::Rectangle | Shape::Ellipse) {
                    Pattern::Strip
                } else {
                    pattern
                };
                assert_eq!(fresh.effective_pattern(), expected, "{shape:?} {pattern:?}");
            }
        }
    }

    #[test]
    fn fresh_two_axis_csv_uses_the_release_strip_and_resumes_by_position() {
        use crate::Shape;

        // Chunky 1.5.123's ChunkIteratorFactory chooses Strip before CSV.
        // The ellipse filters dispatch after counting each of the 15 positions.
        let expected: Vec<_> = (1498..=1502)
            .flat_map(|z| (1249..=1251).map(move |x| ChunkPos(x, z)))
            .collect();
        for shape in [Shape::Rectangle, Shape::Ellipse] {
            let mut fresh = Selection {
                center_x: 20000.,
                center_z: 24000.,
                radius: 16.,
                radius_z: Some(32.),
                shape,
                pattern: Pattern::Csv,
                ..Selection::default()
            };
            fresh.pattern = fresh.effective_pattern();
            assert_eq!(fresh.pattern, Pattern::Strip);
            assert_eq!(fresh.total(), 15);
            assert!(fresh.snapshot.is_none());
            for n in 0..=fresh.total() {
                assert_eq!(
                    fresh.chunks_from(n, fresh.total()).collect::<Vec<_>>(),
                    expected[n as usize..],
                    "{shape:?} after {n} positions"
                );
            }
            assert!(fresh.contains(ChunkPos(1250, 1500)));
            assert_eq!(fresh.contains(expected[0]), shape == Shape::Rectangle);
        }
    }

    #[test]
    fn saved_two_axis_csv_keeps_authored_rows_and_their_shape_filter() {
        use crate::Shape;

        // A sparse owned fixture with order, duplicate, corner, and outside
        // controls. The center is deliberately not listed.
        let positions = read_csv(&b"0,-2\n1,2\n1,1\n0,-2\n3,0\n"[..]).unwrap();
        assert_eq!(
            positions,
            [
                ChunkPos(0, -2),
                ChunkPos(1, 2),
                ChunkPos(1, 1),
                ChunkPos(0, -2),
                ChunkPos(3, 0),
            ]
        );
        for (shape, expected) in [
            (
                Shape::Rectangle,
                vec![
                    ChunkPos(0, -2),
                    ChunkPos(1, 2),
                    ChunkPos(1, 1),
                    ChunkPos(0, -2),
                ],
            ),
            (
                Shape::Ellipse,
                vec![ChunkPos(0, -2), ChunkPos(1, 1), ChunkPos(0, -2)],
            ),
        ] {
            let mut selection = Selection {
                radius: 16.0,
                radius_z: Some(32.0),
                shape,
                pattern: Pattern::Csv,
                ..Selection::default()
            };
            // A pre-existing list checkpoint already selected its order.
            // Resuming it must never reapply the fresh-task policy.
            assert!(selection.pattern.is_list());
            assert_eq!(selection.pattern, Pattern::Csv);
            assert_eq!(selection.total(), 0);
            selection.snapshot = Some(Snapshot {
                id: snapshot_id(&positions),
                total: positions.len() as u64,
            });
            assert_eq!(selection.total(), 5);
            // Same geometric filter as the worker: omitted center isn't
            // introduced, and the ellipse excludes the rectangle's corner.
            assert!(selection.contains(ChunkPos(0, 0)));
            assert!(!positions.contains(&ChunkPos(0, 0)));
            assert_eq!(
                positions
                    .iter()
                    .copied()
                    .filter(|&pos| selection.contains(pos))
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }

    #[test]
    fn saved_snapshot_rejects_rows_the_operator_csv_can_skip() {
        assert_eq!(
            read_snapshot(&b"-1,2\r\n3,-4\n"[..]).unwrap(),
            [ChunkPos(-1, 2), ChunkPos(3, -4)]
        );
        assert!(read_snapshot(&b""[..]).unwrap().is_empty());
        for tail in ["oops", "1,", "1,2,bad", "", "2147483648,2"] {
            let snapshot = format!("-1,2\n{tail}\n");
            let error = read_snapshot(snapshot.as_bytes()).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(error.to_string().contains("row 2"));
        }
        assert_eq!(
            read_csv(&b"-1,2\noops\n3,-4,extra\n"[..]).unwrap(),
            [ChunkPos(-1, 2), ChunkPos(3, -4)]
        );
    }

    #[test]
    fn world_fill_skips_empty_even_when_surrounded_by_full_chunks() {
        let selection = Selection {
            center_x: 16.0,
            center_z: 16.0,
            radius: 16.0,
            ..Selection::default()
        };
        let center = ChunkPos(1, 1);
        let mut status = [REGION_STATUS_EMPTY; 1024];
        for ChunkPos(x, z) in neighbors(center) {
            status[(z * 32 + x) as usize] = REGION_STATUS_FULL;
        }
        for stage in [REGION_STATUS_EMPTY, REGION_STATUS_PARTIAL] {
            status[33] = stage;
            for force in [false, true] {
                let mut full = HashSet::new();
                let mut partial = Vec::new();
                let mut ordered = Vec::new();
                collect_world_region(
                    selection,
                    ChunkPos(0, 0),
                    &status,
                    force,
                    &mut full,
                    &mut partial,
                    &mut ordered,
                )
                .unwrap();
                if !force {
                    append_interior(selection, &full, &partial, &mut ordered);
                }
                assert_eq!(ordered.contains(&center), stage == REGION_STATUS_PARTIAL);
                assert!(neighbors(center).all(|pos| ordered.contains(&pos)));
            }
        }
    }

    #[test]
    fn world_snapshot_requires_known_status_inside_selection() {
        let selection = Selection {
            center_x: -16.0,
            radius: 16.0,
            ..Selection::default()
        };
        let region = ChunkPos(-1, 0);
        let scan = |status: &[u8; 1024], force_existing| {
            let mut full = HashSet::new();
            let mut partial = Vec::new();
            let mut ordered = Vec::new();
            collect_world_region(
                selection,
                region,
                status,
                force_existing,
                &mut full,
                &mut partial,
                &mut ordered,
            )?;
            Ok::<_, io::Error>((full, partial, ordered))
        };
        let mut status = [REGION_STATUS_EMPTY; 1024];
        status[29] = REGION_STATUS_UNKNOWN; // (-3, 0), outside the selected bounds.
        status[30] = REGION_STATUS_PARTIAL; // (-2, 0), selected exterior edge.
        status[31] = REGION_STATUS_FULL; // (-1, 0), selected.
        let (full, partial, ordered) = scan(&status, false).unwrap();
        assert_eq!(full, HashSet::from([ChunkPos(-1, 0)]));
        assert_eq!(partial, [ChunkPos(-2, 0)]);
        assert_eq!(ordered, [ChunkPos(-1, 0)]);

        // A partial on the selection edge is exterior under the default fill
        // rule, but force retains it in the same regional Hilbert pass.
        let (full, partial, forced) = scan(&status, true).unwrap();
        assert!(full.is_empty() && partial.is_empty());
        // The partial precedes the full entry on this curve, not afterward.
        assert_eq!(forced, [ChunkPos(-2, 0), ChunkPos(-1, 0)]);

        // Metadata flags do not affect the direct stage. Even an unlit
        // Full record belongs in the snapshot before the rescan.
        status[30] = REGION_STATUS_PARTIAL | moddedmc_api::abi::REGION_CURRENT_VERSION;
        status[31] = REGION_STATUS_FULL | moddedmc_api::abi::REGION_POSITIVE_UPDATE;
        let (full, partial, ordered) = scan(&status, false).unwrap();
        assert_eq!(full, HashSet::from([ChunkPos(-1, 0)]));
        assert_eq!(partial, [ChunkPos(-2, 0)]);
        assert_eq!(ordered, [ChunkPos(-1, 0)]);

        for unreadable in [REGION_STATUS_UNKNOWN, u8::MAX - 1] {
            status[30] = unreadable;
            for force_existing in [false, true] {
                let error = scan(&status, force_existing).unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::InvalidData);
                assert!(error.to_string().contains("(-2, 0)"));
            }
        }
    }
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
            Some(RegionStep::Generate)
        );
        cache.set_full(pos);
        assert_eq!(
            cache.poll(pos, false, running, |_| unreachable!()),
            Some(RegionStep::SkipFull)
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
            cache.poll(pos, false, running, |_| false),
            Some(RegionStep::Stop("region status request rejected"))
        );
        assert!(!cache.waiting());
        let other = ChunkPos(32, 0);
        assert_eq!(cache.poll(other, false, running, |_| true), None);
        cache.complete(None);
        assert!(!cache.waiting());
        assert_eq!(
            cache.poll(other, false, running, |_| unreachable!()),
            Some(RegionStep::Stop("region status unavailable"))
        );
    }

    #[test]
    fn a_single_refresh_fills_unknowns_without_downgrading_completed_slots() {
        let mut cache = RegionCache::default();
        let pos = ChunkPos(0, 0);
        assert_eq!(cache.poll(pos, false, || true, |_| true), None);
        let mut states = Box::new([REGION_STATUS_UNKNOWN; 1024]);
        states[0] = REGION_STATUS_EMPTY;
        states[1] = REGION_STATUS_PARTIAL;
        states[2] = REGION_STATUS_FULL;
        states[5] = u8::MAX;
        cache.complete(Some(states));
        let poll = |cache: &mut RegionCache, x, force| {
            cache.poll(ChunkPos(x, 0), force, || true, |_| unreachable!())
        };
        for x in [0, 1] {
            assert_eq!(poll(&mut cache, x, false), Some(RegionStep::Generate));
        }
        assert_eq!(poll(&mut cache, 2, false), Some(RegionStep::SkipFull));
        assert_eq!(poll(&mut cache, 2, true), Some(RegionStep::Generate));
        assert_eq!(
            poll(&mut cache, 5, false),
            Some(RegionStep::Stop("invalid chunk status"))
        );

        let unknown = ChunkPos(3, 0);
        assert_eq!(cache.poll(unknown, false, || true, |_| true), None);
        assert!(cache.waiting());
        assert_eq!(poll(&mut cache, 3, true), None);
        cache.set_full(pos);
        let mut refreshed = Box::new([REGION_STATUS_UNKNOWN; 1024]);
        refreshed[0] = REGION_STATUS_EMPTY;
        refreshed[3] = REGION_STATUS_FULL;
        refreshed[6] = REGION_STATUS_PARTIAL;
        cache.complete(Some(refreshed));
        assert_eq!(poll(&mut cache, 0, false), Some(RegionStep::SkipFull));
        assert_eq!(poll(&mut cache, 3, false), Some(RegionStep::SkipFull));
        assert_eq!(poll(&mut cache, 6, false), Some(RegionStep::Generate));
        assert_eq!(
            poll(&mut cache, 4, false),
            Some(RegionStep::Stop("chunk status still unknown after recheck"))
        );
        assert_eq!(poll(&mut cache, 4, true), Some(RegionStep::Generate));
    }

    #[test]
    fn paused_recheck_and_failed_batch_resume_at_the_first_unverified_chunk() {
        use crate::{SavedTask, completed_prefix, parse_task, write_checkpoint_file};
        use std::{
            collections::BTreeMap,
            time::{SystemTime, UNIX_EPOCH},
        };

        let selection = Selection {
            radius: 32.0,
            ..Selection::default()
        };
        let positions: Vec<_> = selection.chunks_from(0, selection.total()).collect();
        let sent = 6;
        let pos = positions[sent as usize];
        let mut cache = RegionCache::default();
        for _ in 0..2 {
            assert_eq!(cache.poll(pos, false, || true, |_| true), None);
            cache.complete(Some(Box::new([REGION_STATUS_UNKNOWN; 1024])));
            assert_eq!(cache.poll(pos, false, || false, |_| unreachable!()), None);
        }
        assert!(matches!(
            cache.poll(pos, false, || true, |_| unreachable!()),
            Some(RegionStep::Stop(_))
        ));
        assert!(!cache.waiting());

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chunky-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("task.txt");
        let verify = |pending: &BTreeMap<u64, u64>, failed, expected: usize| {
            write_checkpoint_file(
                path.clone(),
                SavedTask {
                    selection,
                    done: completed_prefix(pending, sent, failed),
                    owner: Some([9; 16]),
                },
            )
            .unwrap();
            let saved = parse_task(&fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(saved.owner, Some([9; 16]));
            assert_eq!(saved.done, expected as u64);
            assert!(
                saved
                    .selection
                    .chunks_from(saved.done, saved.selection.total())
                    .eq(positions[expected..].iter().copied())
            );
        };
        let mut pending = BTreeMap::from([(2, 0), (4, 0)]);
        verify(&pending, u64::MAX, 2);
        pending.remove(&2);
        pending.remove(&4);
        verify(&pending, 4, 4);
        verify(&pending, u64::MAX, 6);
        fs::remove_file(&path).unwrap();
        fs::remove_dir(dir).unwrap();

        // A continued task starts with a fresh cache and reads the blocked position again.
        let mut resumed = RegionCache::default();
        assert_eq!(resumed.poll(pos, false, || true, |_| true), None);
        resumed.complete(Some(Box::new([REGION_STATUS_FULL; 1024])));
        assert_eq!(
            resumed.poll(pos, false, || true, |_| unreachable!()),
            Some(RegionStep::SkipFull)
        );
    }
}
