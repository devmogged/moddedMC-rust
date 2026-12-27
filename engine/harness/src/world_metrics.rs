use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
    path::Path,
};

use pumpkin_data::BlockStateId;
use pumpkin_nbt::{
    Nbt, NbtCompound, deserializer::NbtReadHelperJava, serializer::NbtWriteHelperJava, tag::NbtTag,
};
use pumpkin_util::math::vector2::Vector2;
use pumpkin_world::{
    block::BlockStateCodec,
    chunk::{
        ChunkData, ChunkReadingError,
        format::{
            anvil::{AnvilRegion, CHUNK_COUNT, REGION_SIZE, WORLD_DATA_VERSION},
            linear::LinearV2File,
            pump::{PUMP_CHUNK_MAGIC, PumpFile},
            pump_v2::{self, GROUP_ENTRY_BYTES_V3, HEADER_BYTES_V3, PRESENCE_BYTES_V3},
        },
        io::{
            RegionFile,
            converter::{RegionFormat, parse_region_file_name},
            region_chunk_index, region_of,
        },
    },
};
use sha2::{Digest, Sha256};

#[derive(Default, serde::Serialize)]
pub struct WorldMetrics {
    region_records: BTreeMap<&'static str, u64>,
    nbt_bytes_by_kind: BTreeMap<&'static str, u64>,
}

pub fn inspect(world: &Path) -> Result<WorldMetrics, String> {
    let mut metrics = WorldMetrics::default();
    walk(world, &mut metrics).map_err(|error| format!("{}: {error}", world.display()))?;
    Ok(metrics)
}

fn walk(directory: &Path, metrics: &mut WorldMetrics) -> Result<(), String> {
    let files = fs::read_dir(directory).map_err(|error| error.to_string())?;
    let kind = match directory.file_name().and_then(|name| name.to_str()) {
        Some("region") => Some("chunks"),
        Some("entities") => Some("entities"),
        Some("poi") => Some("poi"),
        _ => None,
    };
    for entry in files {
        let entry = entry.map_err(|error| error.to_string())?;
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        let path = entry.path();
        if file_type.is_dir() {
            walk(&path, metrics)?;
        } else if file_type.is_file()
            && let Some(kind) = kind
            && let Some((pos, format)) = entry.file_name().to_str().and_then(parse_region_file_name)
        {
            inspect_region(&path, pos, format, kind, metrics)
                .map_err(|error| format!("{}: {error}", path.display()))?;
        }
    }
    Ok(())
}

fn inspect_region(
    path: &Path,
    pos: Vector2<i32>,
    format: RegionFormat,
    kind: &'static str,
    metrics: &mut WorldMetrics,
) -> Result<(), String> {
    let min = i32::MIN / REGION_SIZE as i32;
    let max = i32::MAX / REGION_SIZE as i32;
    if !(min..=max).contains(&pos.x) || !(min..=max).contains(&pos.y) {
        return Err("region coordinates exceed the chunk coordinate range".into());
    }
    match format {
        RegionFormat::Anvil => inspect_records(AnvilRegion::open(path, pos), pos, kind, metrics),
        RegionFormat::Pump => inspect_records(PumpFile::open(path, pos), pos, kind, metrics),
        RegionFormat::Linear => inspect_records(LinearV2File::open(path, pos), pos, kind, metrics),
    }
}

/// The region visitor supplies a completed decoded record or a genuine absence.
/// Its order is not specified, and no callback for a requested slot means unreadable.
struct ExactRegionScan {
    seen: [bool; CHUNK_COUNT],
    first_error: Option<(usize, String)>,
    duplicate: Option<usize>,
    out_of_range: Option<usize>,
}

impl ExactRegionScan {
    const fn new() -> Self {
        Self {
            seen: [false; CHUNK_COUNT],
            first_error: None,
            duplicate: None,
            out_of_range: None,
        }
    }

    fn observe(&mut self, index: usize, inspect: impl FnOnce() -> Result<(), String>) {
        let Some(seen) = self.seen.get_mut(index) else {
            self.out_of_range = Some(self.out_of_range.map_or(index, |old| old.min(index)));
            return;
        };
        if std::mem::replace(seen, true) {
            self.duplicate = Some(self.duplicate.map_or(index, |old| old.min(index)));
            return;
        }
        if let Err(error) = inspect()
            && self
                .first_error
                .as_ref()
                .is_none_or(|(old, _)| index < *old)
        {
            self.first_error = Some((index, error));
        }
    }

    fn finish(self, diagnose: impl FnOnce(usize) -> String) -> Result<(), String> {
        if let Some(index) = self.out_of_range {
            return Err(format!("out-of-range exact region slot {index}"));
        }
        if let Some(index) = self.duplicate {
            return Err(format!("exact region slot {index} visited twice"));
        }
        if let Some(index) = self.seen.iter().position(|&seen| !seen)
            && self
                .first_error
                .as_ref()
                .is_none_or(|(old, _)| index < *old)
        {
            return Err(diagnose(index));
        }
        self.first_error.map_or(Ok(()), |(_, error)| Err(error))
    }
}

fn inspect_records<R: RegionFile>(
    region: Result<R, ChunkReadingError>,
    region_pos: Vector2<i32>,
    kind: &'static str,
    metrics: &mut WorldMetrics,
) -> Result<(), String> {
    let region = region.map_err(|error| error.to_string())?;
    let indices: Vec<_> = (0..CHUNK_COUNT).collect();
    let mut scan = ExactRegionScan::new();
    // Pump's exact visitor decodes each requested v3 group once instead of
    // performing random-access group reads in row-major order. The other
    // formats retain their exact decoded reads. No decoded records are kept.
    region.visit_decoded_chunks_exact(&indices, |index, record| {
        scan.observe(index, || {
            if let Some(bytes) = record {
                inspect_decoded_record(index, region_pos, kind, bytes.as_ref(), metrics)?;
            }
            Ok(())
        });
    });
    // The interface omits the callback on a failed read or decode. Recover
    // the old diagnostic for the first unreadable slot with one exact read,
    // never treat that missing callback as a genuine absence.
    scan.finish(|index| {
        match region
            .read_chunk_exact(index)
            .and_then(|record| record.map(R::decode_chunk).transpose())
        {
            Err(error) => error.to_string(),
            Ok(_) => format!("chunk slot {index} lacks an exact decoded callback"),
        }
    })
}

fn inspect_decoded_record(
    index: usize,
    region_pos: Vector2<i32>,
    kind: &'static str,
    bytes: &[u8],
    metrics: &mut WorldMetrics,
) -> Result<(), String> {
    *metrics.region_records.entry(kind).or_default() += 1;
    if kind == "chunks" {
        let converted;
        let bytes = if bytes.starts_with(&PUMP_CHUNK_MAGIC) {
            let pos = Vector2::new(
                region_pos.x * REGION_SIZE as i32 + (index % REGION_SIZE) as i32,
                region_pos.y * REGION_SIZE as i32 + (index / REGION_SIZE) as i32,
            );
            converted = ChunkData::internal_from_pump_bytes(bytes, pos)
                .map_err(|error| error.to_string())?
                .internal_to_bytes();
            converted.as_ref()
        } else {
            bytes
        };
        let mut reader = Cursor::new(bytes);
        let nbt = Nbt::read(&mut NbtReadHelperJava::new(&mut reader))
            .map_err(|error| error.to_string())?;
        if reader.position() != bytes.len() as u64 {
            return Err(format!("chunk slot {index} has trailing data"));
        }
        inspect_terrain(nbt.root_tag, metrics)?;
    } else {
        *metrics.nbt_bytes_by_kind.entry(kind).or_default() += bytes.len() as u64;
    }
    Ok(())
}

fn inspect_terrain(mut nbt: NbtCompound, metrics: &mut WorldMetrics) -> Result<(), String> {
    if let Some(NbtTag::List(sections)) = nbt.child_tags.remove("sections") {
        for section in sections {
            let NbtTag::Compound(section) = section else {
                return Err("invalid chunk section".into());
            };
            for (name, tag) in section {
                let kind = match name.as_ref() {
                    "block_states" => "block_states",
                    "SkyLight" | "BlockLight" => "light",
                    "biomes" => "biomes",
                    _ => "other_terrain",
                };
                count_tag(kind, tag, metrics)?;
            }
        }
    }
    for (name, tag) in nbt {
        let kind = match name.as_ref() {
            "Heightmaps" => "heightmaps",
            "block_entities" => "block_entities",
            _ => "other_terrain",
        };
        count_tag(kind, tag, metrics)?;
    }
    Ok(())
}

fn count_tag(kind: &'static str, tag: NbtTag, metrics: &mut WorldMetrics) -> Result<(), String> {
    #[derive(Default)]
    struct Counter(u64);

    impl Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 += bytes.len() as u64;
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut counter = Counter::default();
    tag.serialize(&mut NbtWriteHelperJava::new(&mut counter))
        .map_err(|error| error.to_string())?;
    *metrics.nbt_bytes_by_kind.entry(kind).or_default() += counter.0;
    Ok(())
}

pub const MAX_PUMP_COPY_POSITIONS: usize = 32;
const MAX_PUMP_COPY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_PCHK_BYTES: usize = 64 * 1024 * 1024;
type PumpCopyTargets = BTreeMap<usize, BTreeMap<usize, Vec<[i32; 3]>>>;
const MAX_OBSERVED_NBT_BYTES: usize = 1024 * 1024;
const MAX_OBSERVATION_BYTES: usize = 4 * 1024 * 1024;

#[derive(serde::Serialize)]
pub struct PumpCopyObservation {
    sha256: String,
    region: [i32; 2],
    cells: Vec<PumpCellObservation>,
}

#[derive(serde::Serialize)]
struct PumpCellObservation {
    position: [i32; 3],
    saved_chunk_timestamp: u64,
    raw_state_id: u32,
    // A custom runtime ID must never be guessed as air or another vanilla block.
    vanilla_name: Option<String>,
    vanilla_state_snbt: Option<String>,
    block_entity_id: Option<String>,
    // The exact original unnamed NBT bytes are the authority; display is convenience only.
    block_entity_nbt_hex: Option<String>,
    block_entity_display: Option<String>,
}

fn copy_file_digest(file: &mut fs::File, length: u64) -> Result<String, String> {
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 8192];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > length {
            return Err("copied region changed length while reading".into());
        }
        digest.update(&buffer[..read]);
    }
    if total != length {
        return Err("copied region changed length while reading".into());
    }
    Ok(hex_bytes(&digest.finalize()))
}

fn read_pump_v3_index(
    file: &mut fs::File,
    length: u64,
    region: Vector2<i32>,
) -> Result<pump_v2::V3RegionIndex, String> {
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut header = [0u8; HEADER_BYTES_V3];
    file.read_exact(&mut header).map_err(|e| e.to_string())?;
    if header[..8] != pump_v2::SIGNATURE_V3
        || !(2..=5).contains(&header[16])
        || header[17] != 0
        || header[20..24] != [0; 4]
    {
        return Err("copied region must use the supported Pump v3 format".into());
    }
    let group_count = pump_v2::v3_group_count(header[16]);
    let mut table = vec![0; PRESENCE_BYTES_V3 + group_count * GROUP_ENTRY_BYTES_V3];
    file.read_exact(&mut table).map_err(|e| e.to_string())?;
    let (entries, remainder) = table[PRESENCE_BYTES_V3..].as_chunks::<GROUP_ENTRY_BYTES_V3>();
    if !remainder.is_empty() || entries.iter().any(|entry| entry[15] != 0) {
        return Err("unsupported copied-region group flags".into());
    }
    let index =
        pump_v2::parse_v3_header_and_index(&header, &table, length).map_err(|e| e.to_string())?;
    if index.region_x != region.x || index.region_z != region.y {
        return Err("copied region header does not match its filename".into());
    }
    Ok(index)
}

fn read_pump_v3_group(
    file: &mut fs::File,
    index: &pump_v2::V3RegionIndex,
    gid: usize,
) -> Result<Vec<pump_v2::V2Chunk>, String> {
    let entry = &index.groups[gid];
    if entry.chunk_count == 0 || u64::from(entry.compressed_len) > MAX_PUMP_COPY_BYTES {
        return Err("requested copied-region group is missing or oversized".into());
    }
    file.seek(SeekFrom::Start(entry.offset))
        .map_err(|e| e.to_string())?;
    let mut body = vec![0; entry.compressed_len as usize];
    file.read_exact(&mut body).map_err(|e| e.to_string())?;
    let records = pump_v2::decode_v3_group(entry, &body).map_err(|e| e.to_string())?;
    let slots: BTreeSet<_> = records
        .iter()
        .map(|chunk| usize::from(chunk.index))
        .collect();
    if slots.len() != records.len()
        || slots.len() != usize::from(entry.chunk_count)
        || slots.iter().any(|&slot| {
            slot >= CHUNK_COUNT
                || pump_v2::v3_group_id(slot, index.group_shift) != gid
                || !index.has_slot(slot)
        })
        || (0..CHUNK_COUNT).any(|slot| {
            pump_v2::v3_group_id(slot, index.group_shift) == gid
                && index.has_slot(slot) != slots.contains(&slot)
        })
    {
        return Err("copied-region group membership does not match the index".into());
    }
    Ok(records)
}

/// Read only one explicitly provided, hash-verified copied Pump v3 region.
/// Never load a world, resolve a custom runtime palette, or write to the region.
pub fn inspect_pump_copy(
    path: &Path,
    expected_sha256: &str,
    positions: &[[i32; 3]],
) -> Result<PumpCopyObservation, String> {
    if positions.is_empty()
        || positions.len() > MAX_PUMP_COPY_POSITIONS
        || expected_sha256.len() != 64
        || !expected_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("expected a lowercase SHA-256 and 1–32 exact block positions".into());
    }
    let (region, format) = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(parse_region_file_name)
        .ok_or("expected a copied r.x.z.pump region file")?;
    if !matches!(format, RegionFormat::Pump) {
        return Err("expected a copied Pump region file".into());
    }
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.file_type().is_file() || meta.len() == 0 || meta.len() > MAX_PUMP_COPY_BYTES {
        return Err("copied region must be a bounded regular file, not a symlink".into());
    }
    // File::open is read-only; the ordinary PumpFile opener grants write access.
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let length = meta.len();
    if copy_file_digest(&mut file, length)? != expected_sha256 {
        return Err("copied region SHA-256 mismatch".into());
    }
    let index = read_pump_v3_index(&mut file, length, region)?;
    let mut groups = PumpCopyTargets::new();
    let unique: BTreeSet<_> = positions.iter().copied().collect();
    if unique.len() != positions.len() {
        return Err("duplicate copied-region block position".into());
    }
    for &pos in positions {
        let chunk = Vector2::new(pos[0] >> 4, pos[2] >> 4);
        if region_of(chunk) != region {
            return Err("requested block is outside the one copied region".into());
        }
        let slot = region_chunk_index(chunk);
        if !index.has_slot(slot) {
            return Err("requested copied-region chunk is absent".into());
        }
        groups
            .entry(pump_v2::v3_group_id(slot, index.group_shift))
            .or_default()
            .entry(slot)
            .or_default()
            .push(pos);
    }
    let mut cells = Vec::with_capacity(positions.len());
    let mut output_bytes = 0usize;
    for (gid, slots) in groups {
        let records = read_pump_v3_group(&mut file, &index, gid)?;
        for (slot, wanted) in slots {
            let record = records
                .iter()
                .find(|chunk| usize::from(chunk.index) == slot)
                .ok_or("requested copied-region chunk record is absent")?;
            let chunk = Vector2::new(wanted[0][0] >> 4, wanted[0][2] >> 4);
            for cell in observe_pchk(&record.payload, chunk, &wanted, record.timestamp)? {
                output_bytes = output_bytes
                    .saturating_add(cell.block_entity_nbt_hex.as_ref().map_or(0, String::len))
                    .saturating_add(cell.block_entity_display.as_ref().map_or(0, String::len));
                if output_bytes > MAX_OBSERVATION_BYTES {
                    return Err("copied-region observation exceeds the exact output bound".into());
                }
                cells.push(cell);
            }
        }
    }
    if copy_file_digest(&mut file, length)? != expected_sha256 {
        return Err("copied region changed during observation".into());
    }
    cells.sort_by_key(|cell| cell.position);
    Ok(PumpCopyObservation {
        sha256: expected_sha256.to_owned(),
        region: [region.x, region.y],
        cells,
    })
}

// PCHK carries raw runtime IDs; ChunkData::internal_from_pump_bytes deliberately
// replaces unavailable custom IDs with air and may discard their block entities.
// Inspect only the current saved structural layout, before that lossy registry lookup.
struct SavedCursor<'a>(&'a [u8]);

impl<'a> SavedCursor<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        let (data, rest) = self.0.split_at_checked(len).ok_or("truncated saved PCHK")?;
        self.0 = rest;
        Ok(data)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        self.take(N)?
            .try_into()
            .map_err(|_| "invalid saved PCHK field".into())
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_be_bytes(self.array()?))
    }

    fn state_id(&mut self, wide: bool) -> Result<u32, String> {
        if wide {
            self.u32()
        } else {
            self.u16().map(u32::from)
        }
    }

    fn nbt(&mut self) -> Result<(&'a [u8], NbtCompound), String> {
        let len = self.u32()? as usize;
        if len == 0 || len > MAX_OBSERVED_NBT_BYTES {
            return Err("saved PCHK NBT exceeds the observation bound".into());
        }
        let payload = self.take(len)?;
        let mut cursor = Cursor::new(payload);
        let nbt = Nbt::read_unnamed(&mut NbtReadHelperJava::new(&mut cursor))
            .map_err(|e| e.to_string())?;
        if cursor.position() != len as u64 {
            return Err("saved PCHK NBT has trailing bytes".into());
        }
        Ok((payload, nbt.root_tag))
    }
}

enum RawBlockPalette<'a> {
    Uniform(u32),
    Indexed(Vec<u32>, &'a [u8]),
    Dense(&'a [u8], bool),
}

impl<'a> RawBlockPalette<'a> {
    fn read(cursor: &mut SavedCursor<'a>) -> Result<Self, String> {
        let mode = cursor.u8()?;
        let wide = matches!(mode, 3..=5);
        let width = if wide { 4 } else { 2 };
        match mode {
            0 | 3 => Ok(Self::Uniform(cursor.state_id(wide)?)),
            1 | 4 => {
                let len = usize::from(cursor.u16()?);
                if !(1..=256).contains(&len) {
                    return Err("invalid saved PCHK palette length".into());
                }
                let mut ids = Vec::with_capacity(len);
                for _ in 0..len {
                    ids.push(cursor.state_id(wide)?);
                    // Like the existing exact decoder, the positional indices are
                    // authoritative; stored occurrence counts are rebuilt on load.
                    cursor.u16()?;
                }
                let indices = cursor.take(4096)?;
                if indices.iter().any(|&index| usize::from(index) >= len) {
                    return Err("invalid saved PCHK palette index".into());
                }
                Ok(Self::Indexed(ids, indices))
            }
            2 | 5 => Ok(Self::Dense(cursor.take(4096 * width)?, wide)),
            _ => Err("unsupported saved PCHK block palette mode".into()),
        }
    }

    fn at(&self, flat: usize) -> Result<u32, String> {
        if flat >= 4096 {
            return Err("saved PCHK block index outside section".into());
        }
        match self {
            Self::Uniform(id) => Ok(*id),
            Self::Indexed(ids, indices) => Ok(ids[usize::from(indices[flat])]),
            Self::Dense(bytes, wide) => {
                let width = if *wide { 4 } else { 2 };
                SavedCursor(&bytes[flat * width..]).state_id(*wide)
            }
        }
    }
}

fn skip_saved_biomes(cursor: &mut SavedCursor<'_>) -> Result<(), String> {
    match cursor.u8()? {
        0 => {
            cursor.take(1)?;
        }
        1 => {
            let len = usize::from(cursor.u8()?);
            if !(1..=64).contains(&len) {
                return Err("invalid saved PCHK biome palette length".into());
            }
            cursor.take(len * 3 + 64)?;
        }
        2 => {
            let len = usize::from(cursor.u8()?);
            if !(1..=64).contains(&len) {
                return Err("invalid saved PCHK named biome palette length".into());
            }
            for _ in 0..len {
                let bytes = cursor.u32()? as usize;
                if bytes == 0 || bytes > 4096 {
                    return Err("invalid saved PCHK biome name length".into());
                }
                std::str::from_utf8(cursor.take(bytes)?).map_err(|e| e.to_string())?;
            }
            let count = usize::from(cursor.u8()?);
            let expected = if len == 1 {
                0
            } else {
                let bits = (len - 1).bit_width() as usize;
                64usize.div_ceil(64 / bits)
            };
            if count != expected {
                return Err("invalid saved PCHK named biome palette data length".into());
            }
            cursor.take(count * 8)?;
        }
        _ => return Err("unsupported saved PCHK biome palette mode".into()),
    }
    Ok(())
}

fn hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        text.push(char::from(HEX[usize::from(byte >> 4)]));
        text.push(char::from(HEX[usize::from(byte & 15)]));
    }
    text
}

fn cell_observation(pos: [i32; 3], raw: u32, timestamp: u64) -> PumpCellObservation {
    let state = BlockStateId::from_runtime_id(raw)
        .filter(|id| id.is_vanilla())
        .map(BlockStateCodec::state_to_nbt);
    PumpCellObservation {
        position: pos,
        saved_chunk_timestamp: timestamp,
        raw_state_id: raw,
        vanilla_name: state
            .as_ref()
            .and_then(|state| state.get_string("Name"))
            .map(str::to_owned),
        vanilla_state_snbt: state.map(|state| state.to_string()),
        block_entity_id: None,
        block_entity_nbt_hex: None,
        block_entity_display: None,
    }
}

fn observe_pchk(
    bytes: &[u8],
    chunk: Vector2<i32>,
    wanted: &[[i32; 3]],
    timestamp: u64,
) -> Result<Vec<PumpCellObservation>, String> {
    if bytes.len() > MAX_PCHK_BYTES {
        return Err("copied PCHK exceeds the observation bound".into());
    }
    let mut cursor = SavedCursor(bytes);
    if cursor.take(4)? != PUMP_CHUNK_MAGIC {
        return Err("copied chunk is not a supported native PCHK".into());
    }
    let version = cursor.u8()?;
    if !matches!(version, 1 | 2)
        || cursor.i32()? != WORLD_DATA_VERSION
        || cursor.i32()? != chunk.x
        || cursor.i32()? != chunk.y
    {
        return Err("unsupported saved PCHK version or mismatched chunk coordinates".into());
    }
    let min_y = cursor.i32()?;
    let status = cursor.u8()?;
    let flags = cursor.u8()?;
    if min_y % 16 != 0 || i8::try_from(min_y / 16).is_err() || status != 9 || flags & 0x80 != 0 {
        return Err("copied PCHK is not a full supported saved chunk".into());
    }
    cursor.take(8)?; // inhabited time
    cursor.take(((flags & 0x0e).count_ones() as usize) * 296)?;
    let sections = usize::from(cursor.u16()?);
    if !(1..=256).contains(&sections) {
        return Err("invalid saved PCHK section count".into());
    }
    let mut targets = Vec::with_capacity(wanted.len());
    for &pos in wanted {
        if pos[0] >> 4 != chunk.x || pos[2] >> 4 != chunk.y {
            return Err("requested block is outside saved PCHK chunk".into());
        }
        let relative_y = pos[1].checked_sub(min_y).ok_or("saved PCHK y overflow")?;
        let relative_y = usize::try_from(relative_y).map_err(|_| "block below saved PCHK")?;
        if relative_y >= sections * 16 {
            return Err("block above saved PCHK".into());
        }
        let flat =
            (((relative_y & 15) * 16 + (pos[2] & 15) as usize) * 16) + (pos[0] & 15) as usize;
        targets.push((pos, relative_y / 16, flat));
    }
    let mut cells = Vec::with_capacity(wanted.len());
    for section in 0..sections {
        let palette = RawBlockPalette::read(&mut cursor)?;
        for &(position, _, flat) in targets.iter().filter(|target| target.1 == section) {
            cells.push(cell_observation(position, palette.at(flat)?, timestamp));
        }
        skip_saved_biomes(&mut cursor)?;
        let lights = cursor.u8()?;
        if lights & !3 != 0 {
            return Err("invalid saved PCHK light flags".into());
        }
        cursor.take(lights.count_ones() as usize * 2048)?;
    }
    let tick_bytes = if version == 1 { 16 } else { 19 };
    for _ in 0..2 {
        let count = cursor.u32()? as usize;
        if count > 65_536 {
            return Err("saved PCHK tick count exceeds bound".into());
        }
        cursor.take(count * tick_bytes)?;
    }
    read_saved_block_entities(&mut cursor, chunk, &mut cells)?;
    for bit in [1 << 4, 1 << 5, 1 << 6] {
        if flags & bit != 0 {
            cursor.nbt()?;
        }
    }
    if !cursor.0.is_empty() || cells.len() != wanted.len() {
        return Err("saved PCHK contained trailing bytes or incomplete requested cells".into());
    }
    Ok(cells)
}

fn read_saved_block_entities(
    cursor: &mut SavedCursor<'_>,
    chunk: Vector2<i32>,
    cells: &mut [PumpCellObservation],
) -> Result<(), String> {
    let count = cursor.u32()? as usize;
    if count > 65_536 {
        return Err("saved PCHK block-entity count exceeds bound".into());
    }
    let mut seen = BTreeSet::new();
    let mut output_bytes = 0usize;
    for _ in 0..count {
        let (payload, nbt) = cursor.nbt()?;
        let pos = [
            nbt.get_int("x").ok_or("missing saved block-entity x")?,
            nbt.get_int("y").ok_or("missing saved block-entity y")?,
            nbt.get_int("z").ok_or("missing saved block-entity z")?,
        ];
        let id = nbt
            .get_string("id")
            .ok_or("missing saved block-entity id")?;
        if id.is_empty() || pos[0] >> 4 != chunk.x || pos[2] >> 4 != chunk.y || !seen.insert(pos) {
            return Err("duplicate or misplaced saved block entity".into());
        }
        if let Some(cell) = cells.iter_mut().find(|cell| cell.position == pos) {
            let raw = hex_bytes(payload);
            let display = nbt.to_string();
            output_bytes = output_bytes
                .saturating_add(raw.len())
                .saturating_add(display.len());
            if output_bytes > MAX_OBSERVATION_BYTES {
                return Err("saved PCHK block-entity observation exceeds output bound".into());
            }
            cell.block_entity_id = Some(id.to_owned());
            cell.block_entity_nbt_hex = Some(raw);
            cell.block_entity_display = Some(display);
        }
    }
    Ok(())
}

#[cfg(test)]
mod pump_copy_tests {
    use super::*;
    use pumpkin_data::Block;

    type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

    // The optimized writer encoded sample_chunk(4) with the 26.4.1 data
    // version (5141), slot 0 and timestamp 42. The saved NBT stays byte-exact.
    // Workspace tests also enable the dev-pack legacy writer (codec 3).
    // Decode the actual captured optimized vector in either feature mode.
    const CAPTURED_OPTIMIZED_GROUP: [u8; 181] = [
        0x00, 0x00, 0x00, 0x7f, 0x00, 0x00, 0x00, 0x6b, 0x00, 0x00, 0x00, 0x36, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x7f, 0x15, 0x03, 0x00, 0x32,
        0x06, 0x15, 0x1d, 0x90, 0x37, 0x01, 0x30, 0x90, 0x15, 0x44, 0xb3, 0xc9, 0x80, 0xb2, 0x48,
        0xec, 0xfd, 0x5b, 0xa3, 0xb0, 0xf6, 0x9c, 0x60, 0x19, 0x69, 0x19, 0x6d, 0x24, 0x57, 0x4a,
        0xc9, 0xf7, 0x97, 0xfd, 0xd3, 0x57, 0xd9, 0x47, 0x7d, 0x15, 0x6e, 0x98, 0xee, 0x39, 0xc6,
        0xac, 0xfd, 0x50, 0x5f, 0x89, 0x0c, 0xe3, 0xf2, 0x35, 0x0e, 0x31, 0xa0, 0xb2, 0x48, 0xf7,
        0x9c, 0x86, 0xcd, 0x92, 0x60, 0x12, 0x6e, 0x8b, 0x1a, 0x10, 0x40, 0xf4, 0xbe, 0x62, 0x35,
        0xa4, 0xe9, 0x50, 0x1f, 0x8a, 0xc3, 0x3f, 0x10, 0x7c, 0x13, 0xdf, 0x04, 0x00, 0x05, 0x06,
        0x04, 0x39, 0xb9, 0x64, 0x90, 0xdd, 0x2f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x99, 0x58, 0x39, 0x20, 0x00, 0x00, 0x00, 0x00,
        0x00,
    ];
    const CAPTURED_OPTIMIZED_ENTITY_HEX: &str = concat!(
        "0a08000269640019726566696e656473746f726167653a636f6e74726f6c6c657203000179000000",
        "6404000673746f72656400000000000000230300017a00000401030001780000040100",
    );

    fn captured_optimized_region(region: Vector2<i32>) -> TestResult<Vec<u8>> {
        assert_eq!(
            hex_bytes(&Sha256::digest(CAPTURED_OPTIMIZED_GROUP)),
            "ed4ef904e11a947d4fe38841f15d391d12d810b3df92fe506beee5dcdfd85834"
        );
        let group_shift = 3;
        let mut index = pump_v2::V3RegionIndex {
            region_x: region.x,
            region_z: region.y,
            group_shift,
            presence: [0; PRESENCE_BYTES_V3],
            groups: vec![pump_v2::V3GroupEntry::default(); pump_v2::v3_group_count(group_shift)],
        };
        index.set_slot(0, true);
        let gid = pump_v2::v3_group_id(0, group_shift);
        let offset = u64::try_from(
            HEADER_BYTES_V3 + PRESENCE_BYTES_V3 + index.groups.len() * GROUP_ENTRY_BYTES_V3,
        )?;
        index.groups[gid] = pump_v2::V3GroupEntry {
            offset,
            compressed_len: u32::try_from(CAPTURED_OPTIMIZED_GROUP.len())?,
            chunk_count: 1,
            codec: 4,
            checksum: 0x516c_f1ea_e7b9_540e,
        };
        let mut original = pump_v2::encode_v3_header_and_index(&index);
        original.extend_from_slice(&CAPTURED_OPTIMIZED_GROUP);
        assert_eq!(
            hex_bytes(&Sha256::digest(&original)),
            "4108338b4caa7798ed805d8a32556703b5e71c4990ed8c6ea85daf9d76f76037"
        );
        Ok(original)
    }

    fn put_state(
        bytes: &mut Vec<u8>,
        raw: u32,
        wide: bool,
    ) -> Result<(), std::num::TryFromIntError> {
        if wide {
            bytes.extend_from_slice(&raw.to_be_bytes());
        } else {
            bytes.extend_from_slice(&u16::try_from(raw)?.to_be_bytes());
        }
        Ok(())
    }

    fn palette(mode: u8, first: u32, second: u32, flat: usize) -> TestResult<Vec<u8>> {
        let mut bytes = vec![mode];
        let wide = mode >= 3;
        match mode {
            0 | 3 => put_state(&mut bytes, first, wide)?,
            1 | 4 => {
                bytes.extend_from_slice(&2u16.to_be_bytes());
                for (raw, count) in [(first, 4095u16), (second, 1)] {
                    put_state(&mut bytes, raw, wide)?;
                    bytes.extend_from_slice(&count.to_be_bytes());
                }
                let mut indices = [0u8; 4096];
                indices[flat] = 1;
                bytes.extend_from_slice(&indices);
            }
            2 | 5 => {
                for i in 0..4096 {
                    put_state(&mut bytes, if i == flat { second } else { first }, wide)?;
                }
            }
            _ => return Err("unsupported test palette mode".into()),
        }
        Ok(bytes)
    }

    #[test]
    fn copied_pchk_raw_palette_reads_all_six_modes_and_refuses_bad_index() -> TestResult<()> {
        let first = Block::GRASS_BLOCK.default_state.id.as_u32();
        let flat = (4 * 16 + 1) * 16 + 1;
        for mode in 0..=5 {
            let second = if mode >= 3 { 100_000 } else { 65_000 };
            let bytes = palette(mode, first, second, flat)?;
            let mut cursor = SavedCursor(&bytes);
            let read = RawBlockPalette::read(&mut cursor)?;
            assert_eq!(read.at(0)?, first);
            assert_eq!(
                read.at(flat)?,
                if mode == 0 || mode == 3 {
                    first
                } else {
                    second
                }
            );
            assert!(cursor.0.is_empty());
        }
        let mut bad = palette(4, first, 100_000, flat)?;
        let last = bad.len() - 1;
        bad[last] = 2;
        assert!(RawBlockPalette::read(&mut SavedCursor(&bad)).is_err());
        Ok(())
    }

    fn sample_chunk(mode: u8) -> TestResult<(Vec<u8>, Vec<u8>)> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&PUMP_CHUNK_MAGIC);
        bytes.push(1);
        for value in [WORLD_DATA_VERSION, 64, 64, 96i32] {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
        bytes.extend_from_slice(&[9, 0]); // full, no optional heightmaps/tail NBT
        bytes.extend_from_slice(&0u64.to_be_bytes());
        bytes.extend_from_slice(&1u16.to_be_bytes());
        let first = Block::GRASS_BLOCK.default_state.id.as_u32();
        // Both dense and indexed wide preserve the original custom numeric ID.
        bytes.extend_from_slice(&palette(mode, first, 100_000, (4 * 16 + 1) * 16 + 1)?);
        bytes.extend_from_slice(&[0, 0, 0]); // homogeneous biome, no light arrays
        bytes.extend_from_slice(&0u32.to_be_bytes()); // no block ticks
        bytes.extend_from_slice(&0u32.to_be_bytes()); // no fluid ticks
        bytes.extend_from_slice(&1u32.to_be_bytes());
        let mut nbt = NbtCompound::new();
        nbt.put_string("id", "refinedstorage:controller".to_owned());
        nbt.put_int("x", 1025);
        nbt.put_int("y", 100);
        nbt.put_int("z", 1025);
        nbt.put_long("stored", 35);
        let entity = Nbt::new(String::new(), nbt).write_unnamed();
        bytes.extend_from_slice(&u32::try_from(entity.len())?.to_be_bytes());
        bytes.extend_from_slice(&entity);
        Ok((bytes, entity.to_vec()))
    }

    /// Old row-major exact-reader semantics retained only as a regression oracle.
    fn reference_metrics<R: RegionFile>(
        region: &R,
        region_pos: Vector2<i32>,
        kind: &'static str,
    ) -> Result<WorldMetrics, String> {
        let mut metrics = WorldMetrics::default();
        for index in 0..CHUNK_COUNT {
            if let Some(raw) = region
                .read_chunk_exact(index)
                .map_err(|error| error.to_string())?
            {
                let bytes = R::decode_chunk(raw).map_err(|error| error.to_string())?;
                inspect_decoded_record(index, region_pos, kind, bytes.as_ref(), &mut metrics)?;
            }
        }
        Ok(metrics)
    }

    fn metrics_chunk_position(region: Vector2<i32>, index: usize) -> Vector2<i32> {
        Vector2::new(
            region.x * REGION_SIZE as i32 + (index % REGION_SIZE) as i32,
            region.y * REGION_SIZE as i32 + (index / REGION_SIZE) as i32,
        )
    }

    fn metrics_pchk(region: Vector2<i32>, index: usize) -> TestResult<Vec<u8>> {
        let pos = metrics_chunk_position(region, index);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&PUMP_CHUNK_MAGIC);
        bytes.push(1);
        for value in [WORLD_DATA_VERSION, pos.x, pos.y, 96i32] {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
        bytes.extend_from_slice(&[9, 0]);
        bytes.extend_from_slice(&0u64.to_be_bytes());
        bytes.extend_from_slice(&1u16.to_be_bytes());
        // Dense wide mode deliberately forces the real group fallback codec.
        // Unlike the independent copy-observer fixture, use only known states.
        bytes.extend_from_slice(&palette(
            5,
            Block::GRASS_BLOCK.default_state.id.as_u32(),
            Block::STONE.default_state.id.as_u32(),
            (4 * 16 + 1) * 16 + 1,
        )?);
        bytes.extend_from_slice(&[0, 0, 0]);
        // No block ticks, fluid ticks or block entities.
        bytes.extend_from_slice(&[0; 12]);
        Ok(bytes)
    }

    #[test]
    fn world_metrics_streamed_exact_region_matches_previous_reader() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("r.2.2.pump");
        let region = Vector2::new(2, 2);
        let slots = [0, 1, 8, 1023];
        let mut pump = PumpFile::open_v2(&path, region)?;
        for index in slots {
            let bytes = metrics_pchk(region, index)?;
            let bytes = if index == 8 {
                ChunkData::internal_from_pump_bytes(&bytes, metrics_chunk_position(region, index))?
                    .internal_to_bytes()
            } else {
                bytes.into()
            };
            pump.stage_chunk(index, PumpFile::encode_chunk(bytes, &())?);
        }
        pump.flush(true)?;
        drop(pump);
        let original = fs::read(&path)?;
        let mut file = fs::File::open(&path)?;
        let length = file.metadata()?.len();
        let index = read_pump_v3_index(&mut file, length, region)?;
        for slot in slots {
            assert_eq!(
                index.groups[pump_v2::v3_group_id(slot, index.group_shift)].codec,
                3
            );
        }
        drop(file);
        for kind in ["chunks", "entities", "poi"] {
            let expected = reference_metrics(&PumpFile::open(&path, region)?, region, kind)?;
            let mut actual = WorldMetrics::default();
            inspect_records(PumpFile::open(&path, region), region, kind, &mut actual)?;
            assert_eq!(actual.region_records, expected.region_records);
            assert_eq!(actual.nbt_bytes_by_kind, expected.nbt_bytes_by_kind);
            assert_eq!(actual.region_records.get(kind), Some(&4));
            assert!(!actual.nbt_bytes_by_kind.is_empty());
        }
        assert_eq!(fs::read(&path)?, original);

        // Corrupt one real, populated group. Omitted callbacks must be an
        // error, not four fewer records or an incomplete successful summary.
        let mut damaged = original;
        let first_group = pump_v2::v3_group_id(0, index.group_shift);
        let offset = usize::try_from(index.groups[first_group].offset)?;
        damaged[offset] ^= 1;
        fs::write(&path, &damaged)?;
        let expected = reference_metrics(&PumpFile::open(&path, region)?, region, "chunks")
            .err()
            .ok_or("old reader accepted corrupted group")?;
        let mut actual = WorldMetrics::default();
        assert_eq!(
            inspect_records(PumpFile::open(&path, region), region, "chunks", &mut actual),
            Err(expected)
        );
        assert_eq!(fs::read(&path)?, damaged);
        Ok(())
    }

    #[test]
    fn world_metrics_streamed_optimized_group_matches_exact_bytes() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("r.2.2.pump");
        let region = Vector2::new(2, 2);
        let original = captured_optimized_region(region)?;
        fs::write(&path, &original)?;
        // The captured codec-4 vector has a raw custom state deliberately
        // unknown to this unit process. Non-terrain records count decoded bytes
        // without normalizing them, exactly as the existing metric does.
        let expected = reference_metrics(&PumpFile::open(&path, region)?, region, "entities")?;
        let mut actual = WorldMetrics::default();
        inspect_records(
            PumpFile::open(&path, region),
            region,
            "entities",
            &mut actual,
        )?;
        assert_eq!(actual.region_records, expected.region_records);
        assert_eq!(actual.nbt_bytes_by_kind, expected.nbt_bytes_by_kind);
        assert_eq!(actual.region_records.get("entities"), Some(&1));
        assert!(
            actual
                .nbt_bytes_by_kind
                .get("entities")
                .is_some_and(|count| *count > 0)
        );
        assert_eq!(fs::read(&path)?, original);
        Ok(())
    }

    fn check_default_region_visitor<R: RegionFile>(
        path: &Path,
        region: Vector2<i32>,
        config: &R::Config,
    ) -> TestResult<()> {
        let mut file = R::open(path, region)?;
        for index in [2, 1000] {
            let mut root = NbtCompound::new();
            root.put_int("DataVersion", WORLD_DATA_VERSION);
            root.put_int("xPos", metrics_chunk_position(region, index).x);
            root.put_int("zPos", metrics_chunk_position(region, index).y);
            let bytes = Nbt::new(String::new(), root).write();
            file.stage_chunk(index, R::encode_chunk(bytes, config)?);
        }
        file.flush(true)?;
        drop(file);
        let original = fs::read(path)?;
        for kind in ["chunks", "entities", "poi"] {
            let expected = reference_metrics(&R::open(path, region)?, region, kind)?;
            let mut actual = WorldMetrics::default();
            inspect_records(R::open(path, region), region, kind, &mut actual)?;
            assert_eq!(actual.region_records, expected.region_records);
            assert_eq!(actual.nbt_bytes_by_kind, expected.nbt_bytes_by_kind);
            assert_eq!(actual.region_records.get(kind), Some(&2));
        }
        assert_eq!(fs::read(path)?, original);
        Ok(())
    }

    #[test]
    fn world_metrics_default_visitors_preserve_anvil_and_linear() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let region = Vector2::new(2, 2);
        check_default_region_visitor::<AnvilRegion>(
            &dir.path().join(AnvilRegion::file_name(region)),
            region,
            &<AnvilRegion as RegionFile>::Config::default(),
        )?;
        check_default_region_visitor::<LinearV2File>(
            &dir.path().join(LinearV2File::file_name(region)),
            region,
            &(),
        )?;
        Ok(())
    }

    #[test]
    fn world_metrics_visit_refuses_missing_duplicate_invalid_and_trailing() {
        let mut scan = ExactRegionScan::new();
        for index in (0..CHUNK_COUNT).rev() {
            if index != 3 {
                scan.observe(index, || {
                    if index == 7 {
                        Err("later parse error".into())
                    } else {
                        Ok(())
                    }
                });
            }
        }
        let mut diagnosed = None;
        assert_eq!(
            scan.finish(|index| {
                diagnosed = Some(index);
                format!("missing {index}")
            }),
            Err("missing 3".into())
        );
        assert_eq!(diagnosed, Some(3));

        let mut scan = ExactRegionScan::new();
        for index in (0..CHUNK_COUNT).rev() {
            if index != 8 {
                scan.observe(index, || {
                    if index == 2 {
                        Err("earliest parse error".into())
                    } else {
                        Ok(())
                    }
                });
            }
        }
        assert_eq!(
            scan.finish(|_| "unexpected diagnosis".into()),
            Err("earliest parse error".into())
        );

        let mut scan = ExactRegionScan::new();
        scan.observe(0, || Ok(()));
        let mut reprocessed = false;
        scan.observe(0, || {
            reprocessed = true;
            Ok(())
        });
        assert!(!reprocessed);
        assert_eq!(
            scan.finish(|_| "unexpected diagnosis".into()),
            Err("exact region slot 0 visited twice".into())
        );
        let mut scan = ExactRegionScan::new();
        let mut invalid_processed = false;
        scan.observe(CHUNK_COUNT, || {
            invalid_processed = true;
            Ok(())
        });
        assert!(!invalid_processed);
        assert_eq!(
            scan.finish(|_| "unexpected diagnosis".into()),
            Err(format!("out-of-range exact region slot {CHUNK_COUNT}"))
        );

        let mut root = NbtCompound::new();
        root.put_int("DataVersion", WORLD_DATA_VERSION);
        let mut trailing = Nbt::new(String::new(), root).write().to_vec();
        trailing.push(0);
        assert_eq!(
            inspect_decoded_record(
                3,
                Vector2::new(2, 2),
                "chunks",
                &trailing,
                &mut WorldMetrics::default(),
            ),
            Err("chunk slot 3 has trailing data".into())
        );
    }

    #[test]
    fn copied_pump_v3_preserves_unknown_state_and_original_entity_bytes_read_only() -> TestResult<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("r.2.2.pump");
        let region = Vector2::new(2, 2);
        let (bytes, entity) = sample_chunk(5)?;
        let mut pump = PumpFile::open_v2(&path, region)?;
        pump.stage_chunk(0, PumpFile::encode_chunk(bytes.clone().into(), &())?);
        pump.flush(true)?;
        drop(pump);
        let original = fs::read(&path)?;
        // Dense-wide mode 5 deliberately exercises the real fallback codec.
        let mut file = fs::File::open(&path)?;
        let length = file.metadata()?.len();
        let index = read_pump_v3_index(&mut file, length, region)?;
        assert_eq!(
            index.groups[pump_v2::v3_group_id(0, index.group_shift)].codec,
            3
        );
        drop(file);
        let digest = hex_bytes(&Sha256::digest(&original));
        let wanted = [[1024, 96, 1024], [1025, 100, 1025]];
        let result = inspect_pump_copy(&path, &digest, &wanted)?;
        assert_eq!(result.sha256, digest);
        assert_eq!(
            result.cells[0].vanilla_name.as_deref(),
            Some("minecraft:grass_block")
        );
        assert!(result.cells[0].block_entity_id.is_none());
        assert_eq!(result.cells[1].raw_state_id, 100_000);
        assert!(result.cells[1].vanilla_name.is_none());
        assert_eq!(
            result.cells[1].block_entity_id.as_deref(),
            Some("refinedstorage:controller")
        );
        assert_eq!(
            result.cells[1].block_entity_nbt_hex.as_deref(),
            Some(hex_bytes(&entity).as_str())
        );
        assert_eq!(fs::read(&path)?, original);
        assert!(inspect_pump_copy(&path, &"0".repeat(64), &wanted).is_err());
        assert!(inspect_pump_copy(&path, &digest, &[[1536, 100, 1025]]).is_err());
        assert!(inspect_pump_copy(&path, &digest, &[[1040, 100, 1025]]).is_err());

        // Even a newly matching whole-file digest must not admit a broken group.
        let corrupted_dir = tempfile::tempdir()?;
        let corrupted_path = corrupted_dir.path().join("r.2.2.pump");
        let mut corrupted = original;
        let last = corrupted.len() - 1;
        corrupted[last] ^= 1;
        fs::write(&corrupted_path, &corrupted)?;
        let corrupted_digest = hex_bytes(&Sha256::digest(&corrupted));
        assert!(inspect_pump_copy(&corrupted_path, &corrupted_digest, &wanted).is_err());
        assert!(observe_pchk(&bytes[..bytes.len() - 1], Vector2::new(64, 64), &wanted, 1).is_err());
        Ok(())
    }

    #[test]
    fn copied_pchk_rejects_raw_state_ids_from_a_different_data_version() -> TestResult<()> {
        let (mut payload, _) = sample_chunk(4)?;
        let chunk = Vector2::new(64, 64);
        let wanted = [[1024, 96, 1024]];
        assert_eq!(
            observe_pchk(&payload, chunk, &wanted, 42)?[0].raw_state_id,
            Block::GRASS_BLOCK.default_state.id.as_u32()
        );
        // Only the data version changes. Numeric block IDs are registry-specific.
        payload[5..9].copy_from_slice(&5023_i32.to_be_bytes());
        assert!(matches!(
            observe_pchk(&payload, chunk, &wanted, 42),
            Err(message) if message == "unsupported saved PCHK version or mismatched chunk coordinates"
        ));
        Ok(())
    }

    #[test]
    fn copied_pump_v3_optimized_codec_preserves_raw_ids_and_entity_bytes() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("r.2.2.pump");
        let region = Vector2::new(2, 2);
        let (bytes, _) = sample_chunk(4)?;
        fs::write(&path, captured_optimized_region(region)?)?;

        let original = fs::read(&path)?;
        let digest = hex_bytes(&Sha256::digest(&original));
        let mut file = fs::File::open(&path)?;
        let length = file.metadata()?.len();
        let index = read_pump_v3_index(&mut file, length, region)?;
        drop(file);
        // The production optimized group codec is 4 (pump_v3_codec::CODEC_ZSTD_V3).
        let gid = pump_v2::v3_group_id(0, index.group_shift);
        assert_eq!(index.groups[gid].codec, 4);
        let wanted = [[1024, 96, 1024], [1025, 100, 1025]];
        let result = inspect_pump_copy(&path, &digest, &wanted)?;
        assert_eq!(result.sha256, digest);
        assert_eq!(result.cells[0].saved_chunk_timestamp, 42);
        assert_eq!(result.cells[1].saved_chunk_timestamp, 42);
        assert_eq!(
            result.cells[0].vanilla_name.as_deref(),
            Some("minecraft:grass_block")
        );
        assert!(result.cells[0].block_entity_id.is_none());
        assert_eq!(result.cells[1].raw_state_id, 100_000);
        assert!(result.cells[1].vanilla_name.is_none());
        assert_eq!(
            result.cells[1].block_entity_id.as_deref(),
            Some("refinedstorage:controller")
        );
        assert_eq!(
            result.cells[1].block_entity_nbt_hex.as_deref(),
            Some(CAPTURED_OPTIMIZED_ENTITY_HEX)
        );
        assert_eq!(fs::read(&path)?, original);

        let mut out_of_range = bytes;
        out_of_range[17..21].copy_from_slice(&2048i32.to_be_bytes());
        assert!(matches!(
            observe_pchk(&out_of_range, Vector2::new(64, 64), &[[1024, 2048, 1024]], 1),
            Err(message) if message == "copied PCHK is not a full supported saved chunk"
        ));
        for offset in [17, 20] {
            let mut unsupported = original.clone();
            unsupported[offset] = 1;
            let unsupported_digest = hex_bytes(&Sha256::digest(&unsupported));
            let other = tempfile::tempdir()?;
            let other_path = other.path().join("r.2.2.pump");
            fs::write(&other_path, &unsupported)?;
            assert!(inspect_pump_copy(&other_path, &unsupported_digest, &wanted).is_err());
            assert_eq!(fs::read(&other_path)?, unsupported);
        }
        Ok(())
    }
}
