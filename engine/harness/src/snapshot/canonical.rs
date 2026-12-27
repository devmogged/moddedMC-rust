//! Dense canonical block and biome digests of explicit, saved stock Overworld chunks.

use std::{collections::BTreeMap, io::Write, path::Path};

use pumpkin_data::{Block, BlockId, biome::Biome};
use pumpkin_nbt::{NbtCompound, tag::NbtTag};
use pumpkin_util::math::vector2::Vector2;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{compound, decode_named_palette, read_region_chunk, validate_terrain_chunk};

pub const USAGE: &str =
    "moddedmc-harness canonical-terrain <overworld-region-dir> <seed> <chunk-x> <chunk-z> ...";
const FORMAT: &str = "overworld-dense-block-biome-26.3-v1";
const DATA_VERSION: i32 = 5023;
const MIN_SECTION: i8 = -4;
const MAX_SECTION: i8 = 19;
const MAX_CHUNKS: usize = 256;
const COORD_LIMIT: i32 = 1_874_999;

#[derive(Debug, Eq, PartialEq, Serialize)]
struct Selection {
    seed: i64,
    dimension: &'static str,
    chunks: Vec<[i32; 2]>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
struct ChunkDigest {
    chunk: [i32; 2],
    status: &'static str,
    blocks_sha256: String,
    biomes_sha256: String,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
struct Report {
    schema: u8,
    format: &'static str,
    selection: Selection,
    chunks: Vec<ChunkDigest>,
}

pub fn cli<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<u8, String> {
    let dir = args.next().ok_or(USAGE)?;
    let seed = args
        .next()
        .ok_or(USAGE)?
        .parse::<i64>()
        .map_err(|_| "expected signed 64-bit seed")?;
    let coordinates: Vec<_> = args.collect();
    if coordinates.is_empty()
        || coordinates.len() > 2 * MAX_CHUNKS
        || !coordinates.len().is_multiple_of(2)
    {
        return Err(USAGE.into());
    }
    let chunks = coordinates
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let x = pair[0].parse::<i32>().map_err(|_| "invalid chunk x")?;
            let z = pair[1].parse::<i32>().map_err(|_| "invalid chunk z")?;
            Ok([x, z])
        })
        .collect::<Result<Vec<_>, &str>>()?;
    let report = canonical_terrain(Path::new(dir), seed, &chunks)?;
    // Emit no report until the entire selection has been verified. Output
    // errors are refusals, not successful or partially qualified digests.
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &report).map_err(|e| e.to_string())?;
    stdout
        .write_all(b"\n")
        .and_then(|()| stdout.flush())
        .map_err(|e| e.to_string())?;
    Ok(0)
}

fn validate_selection(chunks: &[[i32; 2]]) -> Result<(), String> {
    if !(1..=MAX_CHUNKS).contains(&chunks.len())
        || chunks.windows(2).any(|pair| pair[0] >= pair[1])
        || chunks
            .iter()
            .flatten()
            .any(|axis| !(-COORD_LIMIT..=COORD_LIMIT).contains(axis))
    {
        return Err("require 1..=256 sorted distinct in-range chunk coordinates".into());
    }
    Ok(())
}

fn canonical_terrain(dir: &Path, seed: i64, chunks: &[[i32; 2]]) -> Result<Report, String> {
    validate_selection(chunks)?;
    let mut regions = BTreeMap::new();
    let mut digests = Vec::with_capacity(chunks.len());
    for &[x, z] in chunks {
        let data = read_region_chunk(dir, &mut regions, Vector2::new(x, z), true)?
            .ok_or_else(|| format!("missing saved terrain chunk {x} {z}"))?;
        let digest = digest_chunk(&data, [x, z])
            .map_err(|error| format!("terrain chunk {x} {z}: {error}"))?;
        digests.push(digest);
    }
    Ok(Report {
        schema: 1,
        format: FORMAT,
        selection: Selection {
            seed,
            dimension: "minecraft:overworld",
            chunks: chunks.to_vec(),
        },
        chunks: digests,
    })
}

fn section_index(data: &NbtCompound) -> Result<BTreeMap<i8, &NbtCompound>, String> {
    let entries = data.get_list("sections").ok_or("missing sections list")?;
    if !(24..=26).contains(&entries.len()) {
        return Err(
            "expected 24 explicit build-height sections (optionally two light edges)".into(),
        );
    }
    let mut sections = BTreeMap::new();
    for entry in entries {
        let section = compound(entry)?;
        let Some(NbtTag::Byte(y)) = section.get("Y") else {
            return Err("section Y must be signed byte".into());
        };
        if !(MIN_SECTION - 1..=MAX_SECTION + 1).contains(y)
            || sections.insert(*y, section).is_some()
        {
            return Err(format!("unexpected or duplicate section Y={y}"));
        }
        if !(MIN_SECTION..=MAX_SECTION).contains(y)
            && (section.get("block_states").is_some() || section.get("biomes").is_some())
        {
            return Err(format!(
                "terrain outside stock Overworld build height at Y={y}"
            ));
        }
    }
    if (MIN_SECTION..=MAX_SECTION).any(|y| !sections.contains_key(&y)) {
        return Err("missing explicit build-height section".into());
    }
    Ok(sections)
}

fn digest_chunk(data: &NbtCompound, [x, z]: [i32; 2]) -> Result<ChunkDigest, String> {
    validate_terrain_chunk(data, x, z)?;
    if !matches!(data.get("xPos"), Some(NbtTag::Int(value)) if *value == x)
        || !matches!(data.get("zPos"), Some(NbtTag::Int(value)) if *value == z)
        || !matches!(data.get("DataVersion"), Some(NbtTag::Int(DATA_VERSION)))
        || !matches!(data.get("yPos"), Some(NbtTag::Int(-4)))
    {
        return Err("expected exact 26.3 stock Overworld chunk coordinates/DataVersion".into());
    }
    let sections = section_index(data)?;
    let mut blocks = Sha256::new();
    let mut biomes = Sha256::new();
    blocks.update(b"[");
    biomes.update(b"[");
    for y in MIN_SECTION..=MAX_SECTION {
        let section = sections.get(&y).ok_or("missing section")?;
        let states = section
            .get_compound("block_states")
            .ok_or_else(|| format!("missing explicit block_states at Y={y}"))?;
        let biome = section
            .get_compound("biomes")
            .ok_or_else(|| format!("missing explicit biomes at Y={y}"))?;
        append_palette::<16>(&mut blocks, states, 4, y == MIN_SECTION, block_json)?;
        append_palette::<4>(&mut biomes, biome, 0, y == MIN_SECTION, biome_json)?;
    }
    blocks.update(b"]");
    biomes.update(b"]");
    Ok(ChunkDigest {
        chunk: [x, z],
        status: "Full",
        blocks_sha256: digest_hex(blocks.finalize().into()),
        biomes_sha256: digest_hex(biomes.finalize().into()),
    })
}

fn digest_hex(bytes: [u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(64);
    for byte in bytes {
        result.push(char::from(HEX[usize::from(byte >> 4)]));
        result.push(char::from(HEX[usize::from(byte & 15)]));
    }
    result
}

fn append_palette<const DIM: usize>(
    digest: &mut Sha256,
    palette: &NbtCompound,
    min_bits: u8,
    first_section: bool,
    encode: impl Fn(&NbtTag) -> Result<String, String>,
) -> Result<(), String> {
    // The existing decoder first checks every packed index and exact length.
    // Visit actual cells in Y/Z/X order, never insert an implicit air/default
    // biome for omitted data; only an explicit singleton palette is uniform.
    let (entries, indices) = decode_named_palette::<DIM>(palette, min_bits, encode)?;
    for y in 0..DIM {
        for z in 0..DIM {
            for x in 0..DIM {
                if !first_section || [x, y, z] != [0, 0, 0] {
                    digest.update(b",");
                }
                let entry = entries
                    .get(usize::from(indices.get(x, y, z)))
                    .ok_or("invalid decoded palette index")?;
                digest.update(entry.as_bytes());
            }
        }
    }
    Ok(())
}

/// Only known stock names. Keep registry identity, not architecture-local IDs.
fn stock_name(name: &str) -> Result<&str, String> {
    let bare = name.strip_prefix("minecraft:").unwrap_or(name);
    if bare.is_empty()
        || !bare
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err(format!("non-stock registry name {name}"));
    }
    Ok(bare)
}

fn block_fields(state: &NbtTag) -> Result<(&str, Option<&NbtCompound>), String> {
    match state {
        NbtTag::String(name) => Ok((name.as_ref(), None)),
        NbtTag::Compound(data) => {
            let (id, properties) = if data.get("id").is_some() {
                ("id", "properties")
            } else {
                ("Name", "Properties")
            };
            let name = data.get_string(id).ok_or("missing block palette ID")?;
            let map = data.get(properties).map(compound).transpose()?;
            if data.child_tags.len() != 1 + usize::from(map.is_some()) {
                return Err("unexpected or ambiguous block palette fields".into());
            }
            Ok((name, map))
        }
        _ => Err("invalid block palette entry".into()),
    }
}

fn block_json(tag: &NbtTag) -> Result<String, String> {
    let (name, properties) = block_fields(tag)?;
    let bare = stock_name(name)?;
    let block = Block::from_name(bare).ok_or_else(|| format!("unknown block {name}"))?;
    if block.id.as_u16() >= BlockId::COUNT || stock_name(block.name)? != bare {
        return Err(format!("non-stock block {name}"));
    }

    let values = if let Some(properties) = properties {
        if properties.child_tags.len() != block.property_slots.len() {
            return Err(format!("incomplete or extra properties for {name}"));
        }
        properties
            .child_tags
            .iter()
            .map(|(key, value)| {
                let NbtTag::String(value) = value else {
                    return Err("non-string block state property".into());
                };
                block
                    .parse_property(key.as_ref(), value.as_ref())
                    .map_err(|_| format!("invalid property {key}={value} for {name}"))
            })
            .collect::<Result<Vec<_>, String>>()?
    } else {
        block.property_values(block.default_state.id).collect()
    };
    let state = block
        .state_from_properties(&values)
        .ok_or_else(|| format!("invalid property combination for {name}"))?;
    let mut fields: Vec<_> = block
        .property_values(state.id)
        .map(|property| (property.key_str(), property.value_str()))
        .collect();
    fields.sort_unstable();
    if fields
        .iter()
        .any(|(key, value)| !key.is_ascii() || !value.is_ascii())
    {
        return Err("non-ASCII stock property".into());
    }
    serde_json::to_string(&(format!("minecraft:{bare}"), fields)).map_err(|e| e.to_string())
}

fn biome_json(tag: &NbtTag) -> Result<String, String> {
    let NbtTag::String(name) = tag else {
        return Err("biome palette entry must be a registry string".into());
    };
    let bare = stock_name(name.as_ref())?;
    let biome = Biome::from_name(bare).ok_or_else(|| format!("unknown biome {name}"))?;
    if Biome::vanilla_from_id(biome.id).map(|vanilla| vanilla.registry_id) != Some(bare)
        || stock_name(biome.registry_id)? != bare
    {
        return Err(format!("non-stock biome {name}"));
    }
    serde_json::to_string(&format!("minecraft:{bare}")).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
