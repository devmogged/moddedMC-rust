//! Positive, deliberately partial witness for a custom Nether ruined portal.
//! This selects observed material cells, never assumes a missing cell is air.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use crate::scenario::{Area, Position};

const MAX_CANDIDATES: usize = 4096;
const DISTANCE: u32 = 12;
const MIN_FRAME: usize = 4;

#[derive(Debug, PartialEq, Eq)]
pub struct PortalMaterials {
    pub frame_count: usize,
    pub blocks: BTreeMap<Position, String>,
}

pub fn portal_materials(dir: &Path, area: Area) -> Result<PortalMaterials, String> {
    if area.min[1] < 0 || area.max[1] > 127 || area.chunks().take(17).count() > 16 {
        return Err("portal material witness requires at most 16 Nether chunks in Y=0..127".into());
    }
    project(super::block_states(dir, area)?)
}

fn block_id(state: &str) -> &str {
    state.split_once('[').map_or(state, |(name, _)| name)
}

fn frame(state: &str) -> bool {
    matches!(
        block_id(state),
        "minecraft:obsidian" | "minecraft:crying_obsidian"
    )
}

/// These actual stone-brick-family blocks would be replaced by the stock Nether
/// ruined portal `BlackstoneReplace` processor. Plain natural terrain is not evidence.
fn unconverted_masonry(state: &str) -> bool {
    matches!(
        block_id(state),
        "minecraft:stone_bricks"
            | "minecraft:mossy_stone_bricks"
            | "minecraft:cracked_stone_bricks"
            | "minecraft:chiseled_stone_bricks"
            | "minecraft:stone_brick_stairs"
            | "minecraft:mossy_stone_brick_stairs"
            | "minecraft:stone_brick_slab"
            | "minecraft:mossy_stone_brick_slab"
            | "minecraft:stone_brick_wall"
            | "minecraft:mossy_stone_brick_wall"
    )
}

fn nearby(first: Position, second: Position) -> bool {
    (0..3).all(|axis| first[axis].abs_diff(second[axis]) <= DISTANCE)
}

fn candidates(
    blocks: &BTreeMap<Position, String>,
    matches: fn(&str) -> bool,
) -> Result<Vec<Position>, String> {
    let found = blocks
        .iter()
        .filter(|(_, state)| matches(state))
        .map(|(&pos, _)| pos)
        .take(MAX_CANDIDATES + 1)
        .collect::<Vec<_>>();
    if found.len() > MAX_CANDIDATES {
        return Err("portal material candidate limit exceeded".into());
    }
    Ok(found)
}

fn project(mut blocks: BTreeMap<Position, String>) -> Result<PortalMaterials, String> {
    let frame = candidates(&blocks, frame)?;
    let masonry = candidates(&blocks, unconverted_masonry)?;
    let masonry = masonry
        .into_iter()
        .filter(|&pos| {
            frame
                .iter()
                .filter(|&&anchor| nearby(pos, anchor))
                .take(MIN_FRAME)
                .count()
                == MIN_FRAME
        })
        .collect::<Vec<_>>();
    if masonry.is_empty() {
        return Err(
            "missing observed obsidian frame and nearby unconverted stone-brick masonry".into(),
        );
    }
    let mut observed = frame
        .into_iter()
        .filter(|&anchor| masonry.iter().any(|&pos| nearby(pos, anchor)))
        .collect::<BTreeSet<_>>();
    let frame_count = observed.len();
    observed.extend(masonry);
    blocks.retain(|pos, _| observed.contains(pos));
    Ok(PortalMaterials {
        frame_count,
        blocks,
    })
}

#[cfg(test)]
mod tests {
    use super::{MAX_CANDIDATES, portal_materials, project};
    use crate::scenario::Area;
    use pumpkin_nbt::{Nbt, NbtCompound, tag::NbtTag};
    use std::collections::BTreeMap;

    fn fixture() -> BTreeMap<[i32; 3], String> {
        [
            ([80, 64, 48], "minecraft:obsidian"),
            ([80, 65, 48], "minecraft:crying_obsidian"),
            ([80, 66, 48], "minecraft:obsidian"),
            ([80, 67, 48], "minecraft:obsidian"),
            ([82, 64, 49], "minecraft:stone_brick_stairs[facing=north]"),
            ([110, 64, 49], "minecraft:stone_bricks"),
            ([81, 64, 50], "minecraft:polished_blackstone_bricks"),
            ([81, 64, 51], "unknown:stone_bricks"),
            ([81, 64, 52], "minecraft:stone_bricks_other"),
        ]
        .into_iter()
        .map(|(pos, state)| (pos, state.into()))
        .collect()
    }

    #[test]
    fn retains_actual_nearby_states_and_properties() -> Result<(), String> {
        let first = fixture();
        let mut second = first.clone();
        let expected = project(first)?;
        assert_eq!(expected.frame_count, 4);
        assert_eq!(expected.blocks.len(), 5);
        assert_eq!(
            expected.blocks.get(&[82, 64, 49]).map(String::as_str),
            Some("minecraft:stone_brick_stairs[facing=north]")
        );
        let changed = [82, 64, 49];
        second.insert(changed, "minecraft:stone_brick_stairs[facing=south]".into());
        assert_ne!(expected, project(second)?);
        assert_eq!(expected, project(fixture())?);
        Ok(())
    }

    #[test]
    fn missing_frame_or_unconverted_masonry_never_passes() {
        let mut partial = fixture();
        partial.remove(&[80, 64, 48]);
        assert!(project(partial).is_err());
        let mut replaced = fixture();
        replaced.insert(
            [82, 64, 49],
            "minecraft:polished_blackstone_brick_stairs[facing=north]".into(),
        );
        assert!(project(replaced).is_err());
        assert!(project(BTreeMap::new()).is_err());
    }

    fn region_bytes(masonry: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut section = NbtCompound::new();
        section.put_byte("Y", 4);
        let mut states = NbtCompound::new();
        states.put_list(
            "palette",
            ["minecraft:air", "minecraft:obsidian", masonry]
                .into_iter()
                .map(|name| NbtTag::String(name.into()))
                .collect(),
        );
        let mut packed = vec![0i64; 256];
        // Four successive y positions at local x/z=0; masonry at x=2, z=1.
        for y in 0..4 {
            packed[y * 16] = 1;
        }
        packed[1] = 2 << 8;
        states.put("data", NbtTag::LongArray(packed.into_boxed_slice()));
        section.put_compound("block_states", states);
        let mut chunk = NbtCompound::new();
        chunk.put_int("xPos", 5);
        chunk.put_int("zPos", 3);
        chunk.put_int("DataVersion", 5023);
        chunk.put_string("Status", "minecraft:full".into());
        chunk.put_list("sections", vec![NbtTag::Compound(section)]);
        let payload = Nbt::new(String::new(), chunk).write_canonical();
        let sectors = (payload.len() + 5).div_ceil(4096);
        let mut bytes = vec![0; (2 + sectors) * 4096];
        let slot = (5 + 3 * 32) * 4;
        let location = (2u32 << 8) | u32::try_from(sectors)?;
        bytes[slot..slot + 4].copy_from_slice(&location.to_be_bytes());
        let length = u32::try_from(payload.len() + 1)?;
        bytes[8192..8196].copy_from_slice(&length.to_be_bytes());
        bytes[8196] = 3;
        bytes[8197..8197 + payload.len()].copy_from_slice(&payload);
        Ok(bytes)
    }

    #[test]
    fn reads_real_region_palette_and_refuses_replaced_masonry()
    -> Result<(), Box<dyn std::error::Error>> {
        let run = tempfile::tempdir()?;
        let region = run.path().join("r.0.0.mca");
        let area = Area {
            min: [80, 64, 48],
            max: [95, 79, 63],
        };
        assert!(portal_materials(run.path(), area).is_err());
        let bytes = region_bytes("minecraft:stone_bricks")?;
        std::fs::write(&region, &bytes)?;
        let witness = portal_materials(run.path(), area)?;
        assert_eq!(witness.frame_count, 4);
        assert_eq!(witness.blocks.len(), 5);
        assert_eq!(
            witness.blocks.get(&[82, 64, 49]).map(String::as_str),
            Some("minecraft:stone_bricks")
        );
        assert_eq!(std::fs::read(&region)?, bytes);
        let replaced = region_bytes("minecraft:polished_blackstone_bricks")?;
        std::fs::write(&region, &replaced)?;
        assert!(portal_materials(run.path(), area).is_err());
        assert_eq!(std::fs::read(&region)?, replaced);
        Ok(())
    }

    #[test]
    fn caps_material_candidates_before_searching() {
        let blocks = (0..=MAX_CANDIDATES)
            .map(|i| ([i as i32, 0, 0], "minecraft:obsidian".into()))
            .collect();
        assert!(
            project(blocks)
                .is_err_and(|error| error.contains("candidate limit"))
        );
    }
}
