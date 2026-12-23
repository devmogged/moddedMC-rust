//! Bounded decoding of explicitly pinned local release templates.

use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
};

use fastnbt::Value;
use flate2::read::GzDecoder;
use moddedmc_api::{
    Pos,
    structure_cells::{self, Mirror, Rotation},
    worldgen_configured_features::Region,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
pub(super) struct RawTemplate {
    pub(super) size: [i32; 3],
    pub(super) palette: Vec<State>,
    pub(super) blocks: Vec<Cell>,
    pub(super) entities: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct State {
    pub(super) name: String,
    #[serde(default)]
    pub(super) properties: BTreeMap<String, String>,
}

#[derive(Deserialize)]
pub(super) struct Cell {
    pub(super) pos: [i32; 3],
    pub(super) state: usize,
    pub(super) nbt: Option<HashMap<String, Value>>,
}

impl RawTemplate {
    /// Treat missing assets, wrong versions and over-limit decode lengths as
    /// unavailable; never carve an approximate replacement structure.
    pub(super) fn decode(bytes: &[u8], digest: &str, max: usize) -> Option<Self> {
        if bytes.len() > max {
            return None;
        }
        let mut plain = Vec::new();
        let decoded = if bytes.starts_with(&[0x1f, 0x8b]) {
            GzDecoder::new(bytes)
                .take((max + 1) as u64)
                .read_to_end(&mut plain)
                .ok()?;
            plain.as_slice()
        } else {
            bytes
        };
        if decoded.len() > max || !matches_digest(decoded, digest) {
            return None;
        }
        fastnbt::from_bytes(decoded).ok()
    }
}

pub(super) fn matches_digest(bytes: &[u8], expected: &str) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let (expected, tail) = expected.as_bytes().as_chunks::<2>();
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    tail.is_empty()
        && expected.len() == digest.len()
        && digest.iter().zip(expected).all(|(&byte, &pair)| {
            pair == [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]]
        })
}

pub(super) const ROTATIONS: [Rotation; 4] = [
    Rotation::None,
    Rotation::Clockwise90,
    Rotation::Rotate180,
    Rotation::CounterClockwise90,
];
pub(super) fn shift_y(pos: Pos, dy: i32) -> Pos {
    Pos {
        y: pos.y + dy,
        ..pos
    }
}

pub(super) fn block_is(region: &Region<'_>, pos: Pos, name: &str) -> bool {
    region
        .read(pos)
        .and_then(super::block_id)
        .is_some_and(|id| id == name)
}

pub(super) fn can_replace(region: &Region<'_>, pos: Pos, above_start: i32) -> bool {
    region.replaceable(pos)
        && (above_start < 3
            || region.fluid_at(pos).is_some_and(|(fluid, _)| {
                !matches!(
                    fluid.as_str(),
                    "alexscaves:acid" | "alexscaves:acid_flowing"
                )
            }))
}

pub(super) fn ruin_floor(region: &mut Region<'_>, origin: Pos, bottom: i32) -> Option<Pos> {
    let end = region
        .ocean_floor_height(origin.x, origin.z)?
        .checked_sub(5)?;
    let start = bottom.checked_add(3)?;
    let candidates: Vec<_> = (start..end)
        .map(|y| Pos { y, ..origin })
        .filter(|&pos| {
            !can_replace(region, pos, pos.y - start)
                && can_replace(region, shift_y(pos, 1), pos.y - start + 1)
        })
        .collect();
    let at = match candidates.as_slice() {
        [] => return None,
        [only] => *only,
        // The released expression intentionally leaves the last candidate out.
        _ => *candidates.get(
            usize::try_from(region.next_int(i32::try_from(candidates.len() - 1).ok()?)?).ok()?,
        )?,
    };
    Some(at)
}

pub(super) fn rotated_cell(
    [x, y, z]: [i32; 3],
    [width, _, depth]: [i32; 3],
    rotation: Rotation,
) -> [i32; 3] {
    match rotation {
        Rotation::None => [x, y, z],
        Rotation::Clockwise90 => [depth - 1 - z, y, x],
        Rotation::Rotate180 => [width - 1 - x, y, depth - 1 - z],
        Rotation::CounterClockwise90 => [z, y, width - 1 - x],
    }
}

pub(super) fn rotated_size([width, height, depth]: [i32; 3], rotation: Rotation) -> [i32; 3] {
    match rotation {
        Rotation::None | Rotation::Rotate180 => [width, height, depth],
        Rotation::Clockwise90 | Rotation::CounterClockwise90 => [depth, height, width],
    }
}

fn side(value: &str, rotation: Rotation) -> &str {
    const HORIZONTAL: [&str; 4] = ["north", "east", "south", "west"];
    HORIZONTAL
        .iter()
        .position(|&entry| entry == value)
        .map_or(value, |i| HORIZONTAL[(i + rotation as usize) & 3])
}

pub(super) fn native_variant<'a>(
    key: &'a str,
    value: &'a str,
    rotation: Rotation,
) -> (&'a str, &'a str) {
    let value = match (key, value, rotation) {
        ("facing", value, rotation) => side(value, rotation),
        ("axis", "x", Rotation::Clockwise90 | Rotation::CounterClockwise90) => "z",
        ("axis", "z", Rotation::Clockwise90 | Rotation::CounterClockwise90) => "x",
        _ => value,
    };
    let key = match (key, rotation) {
        ("connect_x", Rotation::Clockwise90 | Rotation::CounterClockwise90) => "connect_z",
        ("connect_z", Rotation::Clockwise90 | Rotation::CounterClockwise90) => "connect_x",
        _ => side(key, rotation),
    };
    (key, value)
}

pub(super) fn state_id(state: &State, rotation: Rotation) -> Option<u32> {
    let content = crate::CONTENT.get()?;
    let native = state.name.starts_with("alexscaves:");
    let mut selector = release_block_name(&state.name).to_owned();
    if !state.properties.is_empty() {
        let variants = state
            .properties
            .iter()
            .map(|(key, value)| {
                let (key, value) = if native {
                    native_variant(key, value, rotation)
                } else {
                    (key.as_str(), value.as_str())
                };
                format!("{key}={value}")
            })
            .collect::<Vec<_>>()
            .join(",");
        selector.push('[');
        selector.push_str(&variants);
        selector.push(']');
    }
    let id = content.state(&selector)?;
    if native || rotation == Rotation::None {
        return Some(id);
    }
    structure_cells::require()
        .ok()?
        .transform_state(id, Mirror::None, rotation)
}

/// Current IDs for old vanilla palette entries, not substitute mod blocks.
pub(super) fn release_block_name(name: &str) -> &str {
    match name {
        "minecraft:chain" => "minecraft:iron_chain",
        "minecraft:grass" => "minecraft:short_grass",
        _ => name,
    }
}
