//! Alex's Caves 2.0.2 UndergroundCabinStructure and its buried template piece.
use std::{collections::BTreeMap, sync::OnceLock};

use moddedmc_api::{
    Pos,
    abi::ProceduralStructureStart,
    structure_cells::{self, Mirror, Rotation},
    tags,
    worldgen_procedural_structures::{Piece, PieceContext, Start},
};
use serde::Deserialize;

use super::{CAVE_BIOMES, block_id, caves::CHUNK_SIZE};
use crate::discovery::{CABIN_PREFIX, disabled};

pub(super) const ID: &str = "alexscaves:underground_cabin";
const MIN_DEPTH: i32 = 15;
const ROTATIONS: [Rotation; 4] = [
    Rotation::None,
    Rotation::Clockwise90,
    Rotation::Rotate180,
    Rotation::CounterClockwise90,
];

// Uncompressed Java structure NBT, with the chain registry rename for 26.3.
const TEMPLATES: [&[u8]; 7] = [
    include_bytes!("cabins/underground_cabin_0.nbt"),
    include_bytes!("cabins/underground_cabin_1.nbt"),
    include_bytes!("cabins/underground_cabin_2.nbt"),
    include_bytes!("cabins/underground_cabin_3.nbt"),
    include_bytes!("cabins/underground_cabin_4.nbt"),
    include_bytes!("cabins/underground_cabin_5.nbt"),
    include_bytes!("cabins/underground_cabin_6.nbt"),
];

#[derive(Deserialize)]
struct Template {
    size: [i32; 3],
    palette: Vec<State>,
    blocks: Vec<Block>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct State {
    name: String,
    #[serde(default)]
    properties: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Block {
    pos: [i32; 3],
    state: usize,
    nbt: Option<fastnbt::Value>,
}

fn template(index: usize) -> Option<&'static Template> {
    static CACHE: [OnceLock<Template>; TEMPLATES.len()] =
        [const { OnceLock::new() }; TEMPLATES.len()];
    let slot = CACHE.get(index)?;
    if slot.get().is_none() {
        let _ = slot.set(fastnbt::from_bytes(TEMPLATES[index]).ok()?);
    }
    slot.get()
}

fn rotate(x: i32, z: i32, rotation: Rotation) -> (i32, i32) {
    match rotation {
        Rotation::None => (x, z),
        Rotation::Clockwise90 => (-z, x),
        Rotation::Rotate180 => (-x, -z),
        Rotation::CounterClockwise90 => (z, -x),
    }
}

pub(super) fn start(region: &mut Start<'_>, context: ProceduralStructureStart) -> Option<Pos> {
    let x = context.chunk_x * CHUNK_SIZE;
    let z = context.chunk_z * CHUNK_SIZE;
    let turn = u8::try_from(region.next_int(4)?).ok()?;
    let y = region.ocean_floor(x, z)? - 20 - 14 - region.next_int(15)?;
    let origin = Pos { x, y, z };
    // The 2.0.2 jar calls getNoiseBiome with the unshifted block coordinates.
    if let Some(biome) = region.biome(origin)
        && tags::require().ok()?.contains(
            "worldgen/biome",
            "alexscaves:has_no_underground_cabins",
            biome,
        )
    {
        return None;
    }
    let index = u8::try_from(region.next_int(i32::try_from(TEMPLATES.len()).ok()?)?).ok()?;
    let [w, h, d] = template(usize::from(index))?.size;
    let (dx, dz) = rotate(w - 1, d - 1, ROTATIONS[usize::from(turn)]);
    let min = Pos {
        x: x + dx.min(0),
        y,
        z: z + dz.min(0),
    };
    let max = Pos {
        x: x + dx.max(0),
        y: y + h - 1,
        z: z + dz.max(0),
    };
    let mut payload = [0; 10];
    payload[0] = index;
    payload[1] = turn;
    payload[2..6].copy_from_slice(&context.bottom_y.to_le_bytes());
    payload[6..].copy_from_slice(&context.sea_level.to_le_bytes());
    region.add_piece(min, max, &payload).then_some(origin)
}

fn cave_height(piece: &mut Piece<'_>, center: Pos, bottom: i32) -> Option<i32> {
    let ceiling = piece.ocean_floor(center.x, center.z)?.max(63) - MIN_DEPTH;
    let mut choices = Vec::new();
    let mut open = false;
    for y in bottom + 3..=ceiling {
        let cell = piece.terrain(Pos { y, ..center })?;
        let next = cell.air || cell.replaceable;
        if y > bottom + 3 && !open && next {
            choices.push(y - 1);
        }
        open = next;
    }
    // UndergroundTemplateStructurePiece excludes the highest candidate when several exist.
    match choices.as_slice() {
        [] => Some(center.y),
        [only] => Some(*only),
        many => {
            let n = i32::try_from(many.len() - 1).ok()?;
            many.get(usize::try_from(piece.next_int(n)?).ok()?).copied()
        }
    }
}

fn floor(
    piece: &mut Piece<'_>,
    bounds: [Pos; 2],
    center: Pos,
    bottom: i32,
    sea: i32,
) -> Option<i32> {
    if let Some(y) = piece.floor() {
        return Some(y);
    }
    let y = cave_height(piece, center, bottom)? - 1;
    let tags = tags::require().ok()?;
    let mut lowest = y;
    for x in bounds[0].x..=bounds[1].x {
        for z in bounds[0].z..=bounds[1].z {
            let mut pos = Pos { x, y, z };
            while pos.y > bottom + 1 {
                let cell = piece.terrain(pos)?;
                if !cell.air
                    && !cell.water
                    && !block_id(cell.state)
                        .is_some_and(|name| tags.contains("block", "minecraft:ice", &name))
                {
                    break;
                }
                pos.y -= 1;
            }
            lowest = lowest.min(pos.y);
        }
    }
    (lowest <= sea - MIN_DEPTH && piece.align_floor(lowest)).then_some(lowest)
}

fn loot_table(piece: &mut Piece<'_>) -> Option<&'static str> {
    static TABLES: OnceLock<Vec<String>> = OnceLock::new();
    let tables = TABLES.get_or_init(|| {
        CAVE_BIOMES
            .iter()
            .filter_map(|id| id.strip_prefix("alexscaves:"))
            .filter(|name| !disabled(name))
            .map(|name| format!("{CABIN_PREFIX}{name}"))
            .collect()
    });
    if tables.is_empty() {
        return Some("minecraft:chests/simple_dungeon");
    }
    let draw = piece.next_int(i32::try_from(tables.len()).ok()?)?;
    tables.get(usize::try_from(draw).ok()?).map(String::as_str)
}

// StructurePlaceSettings.getRandom(pos) uses Mth.getSeed and LegacyRandomSource.
fn position_random(pos: Pos) -> impl FnMut() -> f32 {
    let mixed = i64::from(pos.x.wrapping_mul(3_129_871))
        ^ (i64::from(pos.z) * 116_129_781)
        ^ i64::from(pos.y);
    let seed = mixed
        .wrapping_mul(mixed)
        .wrapping_mul(42_317_861)
        .wrapping_add(mixed.wrapping_mul(11))
        >> 16;
    const MULTIPLIER: u64 = 0x5_deec_e66d;
    let mut state = seed.cast_unsigned() ^ MULTIPLIER;
    move || {
        state = state.wrapping_mul(MULTIPLIER).wrapping_add(11) & ((1 << 48) - 1);
        (state >> 24) as f32 / 16_777_216.0
    }
}

struct Material {
    state: u32,
    wood: bool,
    weather: bool,
}

fn material(state: &State, deep: bool, rotation: Rotation) -> Option<Material> {
    let name = match state.name.as_str() {
        "minecraft:structure_block" => "minecraft:cave_air",
        "minecraft:stone" | "minecraft:cobblestone" if deep => "minecraft:cobbled_deepslate",
        "minecraft:stone_stairs" | "minecraft:cobblestone_stairs" if deep => {
            "minecraft:cobbled_deepslate_stairs"
        }
        "minecraft:stone_slab" | "minecraft:cobblestone_slab" if deep => {
            "minecraft:cobbled_deepslate_slab"
        }
        "minecraft:stone_brick_wall" | "minecraft:cobblestone_wall" if deep => {
            "minecraft:cobbled_deepslate_wall"
        }
        id => id,
    };
    let selector = if state.properties.is_empty() || state.name == "minecraft:structure_block" {
        name.to_owned()
    } else {
        let fields = state
            .properties
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>();
        format!("{name}[{}]", fields.join(","))
    };
    let content = crate::CONTENT.get()?;
    let id = content.state(&selector).or_else(|| {
        moddedmc_api::warn(&format!("Unknown cabin state {selector}"));
        None
    })?;
    let tags = tags::require().ok()?;
    Some(Material {
        state: structure_cells::require()
            .ok()?
            .transform_state(id, Mirror::None, rotation)?,
        wood: tags.contains("block", "minecraft:logs", name)
            || tags.contains("block", "minecraft:planks", name),
        weather: name == "minecraft:cobblestone",
    })
}

fn processed(material: &Material, pos: Pos, relative_y: i32, air: bool) -> Option<u32> {
    let mut random = position_random(pos);
    if material.weather && f64::from(random()) < 0.2 {
        if random() > 0.3 {
            return None;
        }
        return crate::CONTENT.get()?.state("minecraft:mossy_cobblestone");
    }
    if material.wood && relative_y as f32 / 7.0 * random() > if air { 0.9 } else { 0.2 } {
        return None;
    }
    Some(material.state)
}

pub(super) fn place(piece: &mut Piece<'_>, context: PieceContext<'_>) {
    let [index, turn, rest @ ..] = context.payload else {
        return;
    };
    let Some(template) = template(usize::from(*index)) else {
        return;
    };
    let Some(&rotation) = ROTATIONS.get(usize::from(*turn)) else {
        return;
    };
    let Some((bottom, sea)) = rest.split_at_checked(4) else {
        return;
    };
    let (Ok(bottom), Ok(sea)) = (bottom.try_into(), sea.try_into()) else {
        return;
    };
    let [w, _, d] = template.size;
    let [min, max] = context.bounds;
    let (dx, dz) = rotate(w - 1, d - 1, rotation);
    let x = min.x - dx.min(0);
    let z = min.z - dz.min(0);
    let (cx, cz) = rotate(w / 2, d / 2, rotation);
    let center = Pos {
        x: x + cx,
        y: min.y,
        z: z + cz,
    };
    let Some(loot) = loot_table(piece) else {
        return;
    };
    let Some(y) = floor(
        piece,
        [min, max],
        center,
        i32::from_le_bytes(bottom),
        i32::from_le_bytes(sea),
    ) else {
        return;
    };
    let Some(palette) = template
        .palette
        .iter()
        .map(|s| material(s, y < 0, rotation))
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    for block in &template.blocks {
        let [bx, by, bz] = block.pos;
        let (ox, oz) = rotate(bx, bz, rotation);
        let pos = Pos {
            x: x + ox,
            y: y + by,
            z: z + oz,
        };
        let Some(old) = piece.read(pos) else { continue };
        let Some(mat) = palette.get(block.state) else {
            continue;
        };
        let air = mat.wood && piece.terrain(pos).is_some_and(|cell| cell.air);
        let Some(next) = processed(mat, pos, by, air) else {
            continue;
        };
        let name = &template.palette[block.state].name;
        if let Some(nbt) = &block.nbt
            && name != "minecraft:structure_block"
        {
            let data = if name == "minecraft:barrel" {
                // Each release template has one loot_chest marker above this barrel.
                // Template placement seeds the container before the marker assigns its table.
                let _ = piece.next_i64();
                let Some(seed) = piece.next_i64() else {
                    continue;
                };
                fastnbt::to_bytes(&fastnbt::nbt!({"LootTable":loot,"LootTableSeed":seed}))
            } else {
                fastnbt::to_bytes(nbt)
            };
            if let Ok(data) = data {
                piece.replace_with_block_entity(pos, old, next, &data);
            }
        } else {
            piece.replace(pos, old, next);
        }
    }
}
