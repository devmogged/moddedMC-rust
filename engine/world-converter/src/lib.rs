//! Convert a stopped Minecraft world between Java Anvil and native Pump regions.

use std::{
    fs::{self, File},
    io::{self, Cursor},
    path::{Path, PathBuf},
};

use bytes::Bytes;
use pumpkin_config::chunk::{AnvilChunkConfig, ChunkCompression, Compression};
use pumpkin_nbt::{Nbt, deserializer::NbtReadHelperJava, tag::NbtTag};
use pumpkin_util::math::vector2::Vector2;
use pumpkin_world::chunk::{
    ChunkData,
    format::{
        anvil::{AnvilRegion, CHUNK_COUNT, REGION_SIZE},
        pump::{PUMP_CHUNK_MAGIC, PumpFile},
    },
    io::{
        Dirtiable, RegionFile,
        converter::{RegionFormat, parse_region_file_name},
    },
};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Anvil,
    Pump,
}

impl Format {
    const fn region_format(self) -> RegionFormat {
        match self {
            Self::Anvil => RegionFormat::Anvil,
            Self::Pump => RegionFormat::Pump,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Progress<'a> {
    pub region: &'a Path,
    pub regions_done: usize,
    pub regions_total: usize,
    pub chunks_done: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Summary {
    pub format: Format,
    pub regions_converted: usize,
    pub chunks_converted: usize,
}

/// Copy a stopped world to a new directory, converting its terrain and entity regions.
///
/// Source files are read without modification. The destination appears after all regions have
/// been converted successfully. A progress callback can stop conversion by returning an error.
pub fn convert(
    source: &Path,
    destination: &Path,
    format: Format,
    mut progress: impl FnMut(Progress<'_>) -> io::Result<()>,
) -> io::Result<Summary> {
    let source = source.canonicalize()?;
    if !source.is_dir() || !source.join("level.dat").is_file() {
        return Err(invalid(
            "source must be a world directory containing level.dat",
        ));
    }
    let destination_name = destination
        .file_name()
        .ok_or_else(|| invalid("missing destination name"))?;
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = parent.canonicalize()?;
    let destination = parent.join(destination_name);
    if destination.starts_with(&source) || destination.symlink_metadata().is_ok() {
        return Err(invalid(
            "destination must be a new directory outside the source world",
        ));
    }
    let _session_lock = match File::open(source.join("session.lock")) {
        Ok(file) => {
            file.try_lock_shared().map_err(|error| {
                io::Error::other(format!("cannot lock the source world: {error}"))
            })?;
            Some(file)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };

    let staging = tempfile::Builder::new()
        .prefix(".mmc-convert-")
        .tempdir_in(parent)?;
    let mut regions = Vec::new();
    copy_world(&source, &source, staging.path(), &mut regions)?;
    regions.sort_unstable_by(|a, b| a.relative.cmp(&b.relative));
    let target = format.region_format();
    let regions_total = regions
        .iter()
        .filter(|entry| entry.format != target)
        .count();
    let mut summary = Summary {
        format,
        regions_converted: 0,
        chunks_converted: 0,
    };
    for entry in regions {
        if entry.format == target {
            continue;
        }
        let region = staging.path().join(&entry.relative);
        let count = convert_region(&region, &entry, target).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("{}: {error}", entry.relative.display()),
            )
        })?;
        summary.regions_converted += 1;
        summary.chunks_converted += count;
        progress(Progress {
            region: &entry.relative,
            regions_done: summary.regions_converted,
            regions_total,
            chunks_done: summary.chunks_converted,
        })?;
    }
    if destination.symlink_metadata().is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination appeared during conversion",
        ));
    }
    fs::rename(staging.path(), destination)?;
    let _published = staging.keep();
    Ok(summary)
}

struct Region {
    relative: PathBuf,
    position: Vector2<i32>,
    format: RegionFormat,
}

fn copy_world(
    source: &Path,
    directory: &Path,
    staging: &Path,
    regions: &mut Vec<Region>,
) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let relative = path.strip_prefix(source).map_err(io::Error::other)?;
        let kind = entry.file_type()?;
        let destination = staging.join(relative);
        if kind.is_dir() {
            fs::create_dir(&destination)?;
            copy_world(source, &path, staging, regions)?;
        } else if kind.is_file() {
            if relative == Path::new("session.lock") {
                continue;
            }
            if is_region_directory(relative.parent().unwrap_or(Path::new("")))
                && let Some((position, format)) =
                    entry.file_name().to_str().and_then(parse_region_file_name)
            {
                regions.push(Region {
                    relative: relative.into(),
                    position,
                    format,
                });
            }
            fs::copy(&path, destination)?;
        } else {
            return Err(invalid(format!(
                "unsupported world entry {}",
                relative.display()
            )));
        }
    }
    Ok(())
}

fn is_region_directory(directory: &Path) -> bool {
    if !matches!(
        directory.file_name().and_then(|name| name.to_str()),
        Some("region" | "entities")
    ) {
        return false;
    }
    let Some(dimension) = directory.parent() else {
        return false;
    };
    matches!(dimension.to_str(), Some("" | "DIM-1" | "DIM1"))
        || dimension.starts_with("dimensions") && dimension.components().count() >= 3
}

fn convert_region(path: &Path, region: &Region, target: RegionFormat) -> io::Result<usize> {
    let output = path.with_file_name(target.file_name(region.position));
    if output.symlink_metadata().is_ok() {
        return Err(invalid("both formats contain this region"));
    }
    let count = match (region.format, target) {
        (RegionFormat::Anvil, RegionFormat::Pump) => {
            let source = AnvilRegion::open(path, region.position).map_err(io::Error::other)?;
            let destination = PumpFile::open(&output, region.position).map_err(io::Error::other)?;
            // Keep the complete Java NBT payload, including tags the native chunk model does not track.
            transfer(&source, destination, region.position, &(), |record, _| {
                read_nbt(&record)?;
                Ok(record)
            })?
        }
        (RegionFormat::Pump, RegionFormat::Anvil) => {
            let source = PumpFile::open(path, region.position).map_err(io::Error::other)?;
            let destination =
                AnvilRegion::open(&output, region.position).map_err(io::Error::other)?;
            let config = AnvilChunkConfig {
                compression: ChunkCompression {
                    algorithm: Compression::ZLib,
                    level: 6,
                },
            };
            transfer(&source, destination, region.position, &config, java_payload)?
        }
        _ => return Err(invalid("conversion requires Anvil or Pump regions")),
    };
    fs::remove_file(path)?;
    Ok(count)
}

fn transfer<S: RegionFile, D: RegionFile>(
    source: &S,
    mut destination: D,
    region: Vector2<i32>,
    config: &D::Config,
    payload: impl Fn(Bytes, Vector2<i32>) -> io::Result<Bytes>,
) -> io::Result<usize> {
    let min = i32::MIN / REGION_SIZE as i32;
    let max = i32::MAX / REGION_SIZE as i32;
    if !(min..=max).contains(&region.x) || !(min..=max).contains(&region.y) {
        return Err(invalid(
            "region coordinates exceed the chunk coordinate range",
        ));
    }
    let mut count = 0;
    for index in 0..CHUNK_COUNT {
        let Some(record) = source.read_chunk_exact(index).map_err(io::Error::other)? else {
            continue;
        };
        let position = Vector2::new(
            region.x * REGION_SIZE as i32 + (index % REGION_SIZE) as i32,
            region.y * REGION_SIZE as i32 + (index / REGION_SIZE) as i32,
        );
        let bytes = payload(S::decode_chunk(record).map_err(io::Error::other)?, position)?;
        destination.stage_chunk(
            index,
            D::encode_chunk(bytes, config).map_err(io::Error::other)?,
        );
        count += 1;
        if count % 32 == 0 {
            destination.flush(true)?;
        }
    }
    if destination.has_staged() {
        destination.flush(true)?;
    }
    Ok(count)
}

fn java_payload(bytes: Bytes, pos: Vector2<i32>) -> io::Result<Bytes> {
    if !bytes.starts_with(&PUMP_CHUNK_MAGIC) {
        read_nbt(&bytes)?;
        return Ok(bytes);
    }
    let chunk = ChunkData::internal_from_pump_bytes(&bytes, pos).map_err(io::Error::other)?;
    if chunk.is_dirty() {
        return Err(invalid(format!(
            "chunk {},{} contains unavailable block states",
            pos.x, pos.y
        )));
    }
    let mut nbt = read_nbt(&chunk.internal_to_bytes())?;
    if let Some(NbtTag::List(sections)) = nbt.root_tag.child_tags.get_mut("sections") {
        for section in sections {
            let NbtTag::Compound(section) = section else {
                continue;
            };
            let Some(NbtTag::Compound(states)) = section.child_tags.get_mut("block_states") else {
                continue;
            };
            let Some(NbtTag::List(palette)) = states.child_tags.get_mut("palette") else {
                continue;
            };
            for state in palette {
                let NbtTag::Compound(state) = state else {
                    continue;
                };
                // Java 26.3 reads id and properties. Native Pump predates the Java palette change.
                if let Some(name) = state.child_tags.remove("Name") {
                    state.put("id", name);
                }
                if let Some(properties) = state.child_tags.remove("Properties") {
                    state.put("properties", properties);
                }
            }
        }
    }
    Ok(nbt.write())
}

fn read_nbt(bytes: &[u8]) -> io::Result<Nbt> {
    let mut cursor = Cursor::new(bytes);
    let nbt = Nbt::read(&mut NbtReadHelperJava::new(&mut cursor)).map_err(io::Error::other)?;
    if cursor.position() != bytes.len() as u64 {
        return Err(invalid("trailing bytes after the chunk NBT"));
    }
    Ok(nbt)
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[cfg(test)]
mod tests {
    use pumpkin_nbt::{NbtCompound, nbt_compound_tag};

    use super::*;

    fn fixture(root: NbtTag) -> io::Result<Bytes> {
        let NbtTag::Compound(root) = root else {
            return Err(invalid("fixture root is not a compound"));
        };
        Ok(Nbt::new(String::new(), root).write())
    }

    fn terrain() -> io::Result<Bytes> {
        fixture(nbt_compound_tag!(
            "DataVersion": NbtTag::Int(pumpkin_world::CURRENT_MC_DATA_VERSION),
            "Status": "minecraft:full",
            "xPos": NbtTag::Int(0),
            "yPos": NbtTag::Int(0),
            "zPos": NbtTag::Int(0),
            "Heightmaps": nbt_compound_tag!("WORLD_SURFACE_WG": NbtTag::LongArray(vec![57; 37])),
            "sections": NbtTag::List(vec![nbt_compound_tag!(
                "Y": NbtTag::Byte(0),
                "block_states": nbt_compound_tag!("palette": NbtTag::List(vec![nbt_compound_tag!(
                    "id": "minecraft:barrel",
                    "properties": nbt_compound_tag!("facing": "up", "open": "false"),
                )])),
            )]),
            "block_entities": NbtTag::List(vec![nbt_compound_tag!(
                "id": "minecraft:barrel",
                "x": NbtTag::Int(3),
                "y": NbtTag::Int(4),
                "z": NbtTag::Int(5),
                "Items": NbtTag::List(vec![nbt_compound_tag!(
                    "Slot": NbtTag::Byte(4),
                    "id": "minecraft:diamond",
                    "count": NbtTag::Int(17),
                )]),
            )]),
        ))
    }

    fn entity() -> io::Result<Bytes> {
        fixture(nbt_compound_tag!(
            "Position": NbtTag::IntArray(vec![0, 0]),
            "Entities": NbtTag::List(vec![nbt_compound_tag!(
                "id": "minecraft:armor_stand",
                "Tags": NbtTag::List(vec![NbtTag::String("perf_world_edit".into())]),
                "Pos": NbtTag::List(vec![NbtTag::Double(3.5), NbtTag::Double(4.0), NbtTag::Double(5.5)]),
            )]),
        ))
    }

    #[test]
    fn anvil_round_trip_preserves_full_terrain_and_entity_nbt() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("original");
        let native = temp.path().join("native");
        let exported = temp.path().join("exported");
        let pos = Vector2::new(0, 0);
        let region = AnvilRegion::file_name(pos);
        let records = [("region", terrain()?), ("entities", entity()?)];
        for (kind, record) in &records {
            let directory = source.join("dimensions/minecraft/overworld").join(kind);
            fs::create_dir_all(&directory)?;
            let mut file =
                AnvilRegion::open(&directory.join(&region), pos).map_err(io::Error::other)?;
            file.stage_chunk(
                0,
                AnvilRegion::encode_chunk(record.clone(), &AnvilChunkConfig::default())
                    .map_err(io::Error::other)?,
            );
            file.flush(true)?;
        }
        fs::write(source.join("level.dat"), b"copied world metadata")?;
        let imported = convert(&source, &native, Format::Pump, |_| Ok(()))?;
        let result = convert(&native, &exported, Format::Anvil, |_| Ok(()))?;
        assert_eq!(imported.chunks_converted, 2);
        assert_eq!(result.chunks_converted, 2);
        for (kind, record) in records {
            let relative = Path::new("dimensions/minecraft/overworld")
                .join(kind)
                .join(&region);
            let original =
                AnvilRegion::open(&source.join(&relative), pos).map_err(io::Error::other)?;
            let restored =
                AnvilRegion::open(&exported.join(relative), pos).map_err(io::Error::other)?;
            for file in [original, restored] {
                let raw = file
                    .read_chunk_exact(0)
                    .map_err(io::Error::other)?
                    .ok_or_else(|| invalid("missing fixture record"))?;
                assert_eq!(
                    AnvilRegion::decode_chunk(raw).map_err(io::Error::other)?,
                    record
                );
            }
        }
        assert_eq!(
            fs::read(exported.join("level.dat"))?,
            b"copied world metadata"
        );
        Ok(())
    }

    #[test]
    fn native_chunks_export_java_26_3_palette_entries() -> io::Result<()> {
        let pos = Vector2::new(0, 0);
        let chunk = ChunkData::internal_from_bytes(&terrain()?, pos).map_err(io::Error::other)?;
        let exported = java_payload(chunk.internal_to_pump_bytes(), pos)?;
        let nbt = read_nbt(&exported)?;
        let found = nbt
            .root_tag
            .get_list("sections")
            .into_iter()
            .flatten()
            .any(|section| {
                let NbtTag::Compound(section) = section else {
                    return false;
                };
                section
                    .get_compound("block_states")
                    .and_then(|states| states.get_list("palette"))
                    .into_iter()
                    .flatten()
                    .any(|entry| {
                        let NbtTag::Compound(state) = entry else {
                            return false;
                        };
                        state.get_string("id") == Some("minecraft:barrel")
                            && state
                                .get_compound("properties")
                                .and_then(|props| props.get_string("facing"))
                                == Some("up")
                    })
            });
        assert!(found, "Java 26.3 must be able to decode the barrel state");
        Ok(())
    }
}
