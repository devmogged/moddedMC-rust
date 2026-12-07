use std::{
    collections::BTreeMap,
    fs,
    io::{self, Cursor, Write},
    path::Path,
};

use pumpkin_nbt::{
    Nbt, NbtCompound, deserializer::NbtReadHelperJava, serializer::NbtWriteHelperJava, tag::NbtTag,
};
use pumpkin_util::math::vector2::Vector2;
use pumpkin_world::chunk::{
    ChunkData, ChunkReadingError,
    format::{
        anvil::{AnvilRegion, CHUNK_COUNT, REGION_SIZE},
        linear::LinearV2File,
        pump::{PUMP_CHUNK_MAGIC, PumpFile},
    },
    io::{
        RegionFile,
        converter::{RegionFormat, parse_region_file_name},
    },
};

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
