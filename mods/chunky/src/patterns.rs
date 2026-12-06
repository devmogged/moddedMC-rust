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
}

impl RegionCache {
    pub fn status(&mut self, chunks: Chunks, dimension: &str, pos: ChunkPos) -> u8 {
        let (region, index) = Self::key(pos);
        if self.regions.len() >= 128 && !self.regions.contains_key(&region) {
            self.regions.clear();
        }
        self.regions.entry(region).or_insert_with(|| {
            Box::new(
                region_status(chunks, dimension, region).unwrap_or([REGION_STATUS_UNKNOWN; 1024]),
            )
        })[index]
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
mod tests {
    use super::*;

    #[test]
    fn csv_preserves_order_duplicates_and_signed_coordinates() {
        assert_eq!(
            read_csv(&b"x,z\n-1,2\n3,4,extra\ninvalid,1\n-1,2\n"[..]).unwrap(),
            [ChunkPos(-1, 2), ChunkPos(3, 4), ChunkPos(-1, 2)]
        );
        assert!(!valid_csv_name("../other"));
        assert!(!valid_csv_name("C:\\other"));
        assert!(valid_csv_name("world-2"));
        assert_eq!(world_csv_name("minecraft:overworld"), "overworld.csv");
        assert_ne!(
            world_csv_name("pack_a:moon/caves"),
            world_csv_name("pack_b:moon/caves")
        );
    }

    #[test]
    fn world_keeps_enclosed_partial_chunks_and_skips_the_exterior() {
        let interior = ChunkPos(0, 0);
        let border = ChunkPos(2, 0);
        let full = neighbors(interior).collect();
        let mut selected = Vec::new();
        append_interior(
            Selection::default(),
            &full,
            &[border, interior],
            &mut selected,
        );
        assert_eq!(selected, [interior]);
        assert_eq!(
            RegionCache::key(ChunkPos(-1, -33)),
            (ChunkPos(-1, -2), 1023)
        );
    }
}
