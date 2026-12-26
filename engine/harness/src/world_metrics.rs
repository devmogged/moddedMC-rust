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

fn inspect_records<R: RegionFile>(
    region: Result<R, ChunkReadingError>,
    region_pos: Vector2<i32>,
    kind: &'static str,
    metrics: &mut WorldMetrics,
) -> Result<(), String> {
    let region = region.map_err(|error| error.to_string())?;
    for index in 0..CHUNK_COUNT {
        let Some(record) = region
            .read_chunk_exact(index)
            .map_err(|error| error.to_string())?
        else {
            continue;
        };
        *metrics.region_records.entry(kind).or_default() += 1;
        let bytes = R::decode_chunk(record).map_err(|error| error.to_string())?;
        if kind == "chunks" {
            let bytes = if bytes.starts_with(&PUMP_CHUNK_MAGIC) {
                let pos = Vector2::new(
                    region_pos.x * REGION_SIZE as i32 + (index % REGION_SIZE) as i32,
                    region_pos.y * REGION_SIZE as i32 + (index / REGION_SIZE) as i32,
                );
                ChunkData::internal_from_pump_bytes(&bytes, pos)
                    .map_err(|error| error.to_string())?
                    .internal_to_bytes()
            } else {
                bytes
            };
            let mut reader = Cursor::new(bytes.as_ref());
            let nbt = Nbt::read(&mut NbtReadHelperJava::new(&mut reader))
                .map_err(|error| error.to_string())?;
            if reader.position() != bytes.len() as u64 {
                return Err(format!("chunk slot {index} has trailing data"));
            }
            inspect_terrain(nbt.root_tag, metrics)?;
        } else {
            *metrics.nbt_bytes_by_kind.entry(kind).or_default() += bytes.len() as u64;
        }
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

    // Exact deterministic synthetic codec-4 group produced by the normal
    // scoped Pump writer from sample_chunk(4), index 0, timestamp 42.
    // Workspace tests also enable the dev-pack legacy writer (codec 3).
    // Decode the actual captured optimized vector in either feature mode.
    const CAPTURED_OPTIMIZED_GROUP: [u8; 181] = [
        0x00, 0x00, 0x00, 0x7f, 0x00, 0x00, 0x00, 0x6b, 0x00, 0x00, 0x00, 0x36, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x7f, 0x15, 0x03, 0x00, 0x32,
        0x06, 0x15, 0x1d, 0x90, 0x37, 0x01, 0x64, 0x94, 0xd4, 0x44, 0xb3, 0xc9, 0x80, 0xb2, 0x48,
        0xec, 0xfd, 0x5d, 0xa9, 0xe9, 0x39, 0x36, 0x88, 0x01, 0x3c, 0x03, 0x84, 0xe4, 0x4a, 0x29,
        0xf9, 0x1e, 0x97, 0xbd, 0xd3, 0x57, 0xd9, 0x43, 0x7d, 0x11, 0x6e, 0x98, 0xee, 0x35, 0xc6,
        0xac, 0xfd, 0x4f, 0x5f, 0x89, 0xcb, 0xe2, 0xf2, 0x31, 0x6e, 0x51, 0xc0, 0x44, 0x91, 0xee,
        0x35, 0x0d, 0x19, 0x05, 0xc1, 0x1c, 0xdc, 0x14, 0x35, 0x20, 0x70, 0xe8, 0x7d, 0xc5, 0x6a,
        0x44, 0xd3, 0xa1, 0x3e, 0x12, 0x86, 0x5f, 0x12, 0x7c, 0x11, 0xdf, 0x04, 0x00, 0x05, 0x06,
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
            "a6aace7323b22560a62b874132ec19dc38ddcd60a13777135db76b85bdd85739"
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
            checksum: 0x04bf_21a1_6513_7d8e,
        };
        let mut original = pump_v2::encode_v3_header_and_index(&index);
        original.extend_from_slice(&CAPTURED_OPTIMIZED_GROUP);
        assert_eq!(
            hex_bytes(&Sha256::digest(&original)),
            "3ef009f32bb533e9f1552ebd0b8ea85d6aeb97d182e9a096e6f7f71524ac7f71"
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
