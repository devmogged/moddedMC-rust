//! Native placement of the four large Alex's Caves 2.0.2 Abyssal Ruins.
//! Template bytes come from a local datapack, never from the native library.

use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
    sync::Arc,
};

use fastnbt::Value;
use flate2::read::GzDecoder;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::ProceduralStructureStart,
    content::{Content, World, WorldExtension},
    mobs::{self, Spawn, SpawnCategory, SpawnLocation, SpawnRule},
    resources::{self, RecipeCache},
    structure_cells::{self, Mirror, Rotation},
    tags,
    worldgen_procedural_structures::{Piece, PieceContext, Start},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub(super) const ID: &str = "alexscaves:abyssal_ruins";
pub(crate) const MINE_GUARDIAN: &str = "alexscaves:mine_guardian";
const LOOT: &str = "alexscaves:chests/abyssal_ruins";
const BARREL: &str = "alexscaves:rusty_barrel";
const MARKER: &str = "minecraft:structure_block";
const MAX_TEMPLATE_BYTES: usize = 128 * 1024;
const MIN_WATER_DEPTH: i32 = 40;
const GUARDIAN_MIN_WATER_DEPTH: i32 = 50;
const GUARDIAN_MIN_COLUMN: i32 = 16;
const ROTATIONS: [Rotation; 4] = [
    Rotation::None,
    Rotation::Clockwise90,
    Rotation::Rotate180,
    Rotation::CounterClockwise90,
];
// Digests cover the decompressed NBT of the original 2.0.2 archive.
const DIGESTS: [&str; 4] = [
    "89de56e7b134b28dd328aa7af6cafe76c11a832514a4df82c816008bdcf07990",
    "f2964c2f3168a555660181fe0f485962114091bb6a1292cee5b5ba4d71e50cfb",
    "55b868cf2f19b160a1215481dcec5c3484491e54ff1490c0ac471430ed036ffd",
    "2024f57e32abf6d95def076c17509856ffb2325c62be35deb88d7ff3c1daea0c",
];

#[derive(Deserialize)]
struct RawTemplate {
    size: [i32; 3],
    palette: Vec<State>,
    blocks: Vec<Cell>,
    entities: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct State {
    name: String,
    #[serde(default)]
    properties: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Cell {
    pos: [i32; 3],
    state: usize,
    nbt: Option<HashMap<String, Value>>,
}

struct Template {
    raw: RawTemplate,
    loot: Vec<[i32; 3]>,
}

impl Template {
    fn decode(bytes: &[u8], digest: &str) -> Option<Self> {
        if bytes.len() > MAX_TEMPLATE_BYTES {
            return None;
        }
        let mut plain = Vec::new();
        let decoded = if bytes.starts_with(&[0x1f, 0x8b]) {
            GzDecoder::new(bytes)
                .take((MAX_TEMPLATE_BYTES + 1) as u64)
                .read_to_end(&mut plain)
                .ok()?;
            &plain
        } else {
            bytes
        };
        if decoded.len() > MAX_TEMPLATE_BYTES || !matches_digest(decoded, digest) {
            return None;
        }
        Self::new(fastnbt::from_bytes(decoded).ok()?)
    }

    fn new(raw: RawTemplate) -> Option<Self> {
        if !raw.entities.is_empty()
            || raw.size.iter().any(|size| !(1..=32).contains(size))
            || raw.palette.is_empty()
            || raw.blocks.is_empty()
        {
            return None;
        }
        let mut states = BTreeMap::new();
        let mut loot = Vec::new();
        for cell in &raw.blocks {
            if cell
                .pos
                .into_iter()
                .zip(raw.size)
                .any(|(local, extent)| !(0..extent).contains(&local))
            {
                return None;
            }
            let name = raw.palette.get(cell.state)?.name.as_str();
            if states
                .insert(cell.pos, (name, cell.is_release_barrel()))
                .is_some()
            {
                return None;
            }
            if name == MARKER {
                let data = cell.nbt.as_ref()?;
                if !matches!(data.get("mode"), Some(Value::String(s)) if s == "DATA") {
                    return None;
                }
                let Some(Value::String(kind)) = data.get("metadata") else {
                    return None;
                };
                match kind.as_str() {
                    "loot_chest" => {
                        let [x, y, z] = cell.pos;
                        loot.push([x, y - 1, z]);
                    }
                    // The native Submarine is a separate missing actor. Remove its
                    // authoring marker, never substitute a vanilla boat.
                    "submarine" | "submarine_damaged" => {}
                    _ => return None,
                }
            }
        }
        if loot.is_empty()
            || loot
                .iter()
                .any(|cell| states.get(cell).copied() != Some((BARREL, true)))
        {
            return None;
        }
        Some(Self { raw, loot })
    }
}

impl Cell {
    fn is_release_barrel(&self) -> bool {
        matches!(
            self.nbt.as_ref().and_then(|data| data.get("id")),
            Some(Value::String(kind)) if kind == "alexscaves:metal_barrel"
        )
    }
}

fn matches_digest(bytes: &[u8], expected: &str) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let (expected, tail) = expected.as_bytes().as_chunks::<2>();
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    tail.is_empty()
        && expected.len() == digest.len()
        && digest.iter().zip(expected).all(|(&byte, &pair)| {
            pair == [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]]
        })
}

type Catalog = [Template; DIGESTS.len()];

fn catalog() -> Option<Arc<Option<Catalog>>> {
    // Memoize an absent or wrong release as well, without redoing disk IO on
    // every start; a datapack generation change permits loading it again.
    static CACHE: RecipeCache<Option<Catalog>> = RecipeCache::new();
    let (_, catalog) = CACHE.current(resources::require().ok()?, |resources| {
        let load = || {
            DIGESTS
                .iter()
                .enumerate()
                .map(|(index, digest)| {
                    let id = format!("alexscaves:structure/abyssal_ruins_{index}.nbt");
                    Template::decode(&resources.read(&id)?, digest)
                })
                .collect::<Option<Vec<_>>>()?
                .try_into()
                .ok()
        };
        Some(load())
    })?;
    Some(catalog)
}

pub(crate) fn require_guardian_spawns(content: Content) -> Result<(), InterfaceUnavailable> {
    mobs::require_structure_mobs()?.require_natural_spawns()?;
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::DimensionMinimumY)
}

pub(crate) fn register_guardian_spawns(
    registry: &mut Registry<'_>,
    rule: SpawnRule,
) -> Result<(), RegistrationError> {
    mobs::require_structure_mobs()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_spawn(
            registry,
            &Spawn {
                kind: MINE_GUARDIAN,
                biomes: "",
                category: SpawnCategory::Monster,
                weight: 20,
                min_count: 1,
                max_count: 2,
                location: SpawnLocation::InWater,
                carrier_rules: false,
            },
            ID,
            rule,
        )
}

pub(crate) fn guardian_spawn(world: World<'_>, position: Pos) -> bool {
    let (Some(sea), Some(bottom), Ok(tags)) = (world.sea_level(), world.min_y(), tags::require())
    else {
        return false;
    };
    if !world
        .fluid_id(position)
        .is_some_and(|id| tags.contains("fluid", "minecraft:water", &id))
    {
        return false;
    }
    let dark = world.monster_spawn_dark(position) == Some(true);
    if world.random_int(10) != Some(0) || position.y >= sea - GUARDIAN_MIN_WATER_DEPTH || !dark {
        return false;
    }
    let Some(floor) = guardian_floor(position.y, bottom, |y| {
        let fluid = world.fluid_id(Pos { y, ..position })?;
        Some(fluid != "minecraft:empty")
    }) else {
        return false;
    };
    world
        .block_state(Pos {
            y: floor,
            ..position
        })
        .and_then(super::block_id)
        .is_some_and(|id| {
            matches!(
                id.as_str(),
                "alexscaves:muck" | "alexscaves:abyssmarine" | "minecraft:deepslate"
            )
        })
}

fn guardian_floor(
    origin: i32,
    bottom: i32,
    mut wet: impl FnMut(i32) -> Option<bool>,
) -> Option<i32> {
    // Java measures the distance to the first empty fluid cell above.
    // The strict >15 boundary only needs these first sixteen cells.
    for offset in 0..GUARDIAN_MIN_COLUMN {
        if !wet(origin.checked_add(offset)?)? {
            return None;
        }
    }
    let mut floor = origin;
    while floor > bottom && wet(floor)? {
        floor -= 1;
    }
    Some(floor)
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
    let catalog = catalog()?;
    let templates = catalog.as_ref().as_ref()?;
    let turn = u8::try_from(region.next_int(4)?).ok()?;
    let rotation = *ROTATIONS.get(usize::from(turn))?;
    let x = context.chunk_x.checked_mul(16)?;
    let z = context.chunk_z.checked_mul(16)?;
    if region.ocean_floor(x, z)? > context.sea_level {
        return None;
    }
    let index = u8::try_from(region.next_int(4)?).ok()?;
    let [w, h, d] = templates.get(usize::from(index))?.raw.size;
    let (dx, dz) = rotate(w - 1, d - 1, rotation);
    let y = context.bottom_y + 15;
    let origin = Pos { x, y, z };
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

fn buried_floor(
    anchor: i32,
    bounds: [Pos; 2],
    bottom: i32,
    mut skip: impl FnMut(Pos) -> Option<bool>,
) -> Option<i32> {
    let original_surface = anchor - 1;
    let mut lowest = original_surface;
    let mut low_columns = 0;
    let [min, max] = bounds;
    for x in min.x..=max.x {
        for z in min.z..=max.z {
            let mut y = original_surface;
            while y > bottom + 1 && skip(Pos { x, y, z })? {
                y -= 1;
            }
            lowest = lowest.min(y);
            low_columns += i32::from(y < original_surface - 2);
        }
    }
    if original_surface - lowest > 2 && low_columns > (max.x - min.x) - 2 {
        Some(lowest + 1)
    } else {
        Some(anchor)
    }
}

fn resolve_floor(
    piece: &mut Piece<'_>,
    bounds: [Pos; 2],
    origin: Pos,
    bottom: i32,
    sea: i32,
) -> Option<i32> {
    if let Some(floor) = piece.floor() {
        return (floor <= sea - MIN_WATER_DEPTH).then_some(floor);
    }
    let anchor = piece.ocean_floor(origin.x, origin.z)?;
    let tags = tags::require().ok()?;
    let floor = buried_floor(anchor, bounds, bottom, |pos| {
        let cell = piece.terrain(pos)?;
        Some(
            cell.air
                || cell.water
                || super::block_id(cell.state)
                    .is_some_and(|id| tags.contains("block", "minecraft:ice", &id)),
        )
    })?;
    // The release moves a too-shallow piece below the usable floor instead of placing it.
    (floor <= sea - MIN_WATER_DEPTH && piece.align_floor(floor)).then_some(floor)
}

fn runtime_state(state: &State, rotation: Rotation) -> Option<u32> {
    let content = crate::CONTENT.get()?;
    if state.name == MARKER {
        return content.state("minecraft:cave_air");
    }
    let name = match state.name.as_str() {
        "minecraft:chain" => "minecraft:iron_chain",
        name => name,
    };
    let native = name.starts_with("alexscaves:");
    let selector = if state.properties.is_empty() {
        name.to_owned()
    } else {
        let props = state
            .properties
            .iter()
            .map(|(key, value)| {
                if native {
                    let direction_key = rotated_face(key, rotation);
                    let value = if key == "facing" {
                        rotated_face(value, rotation)
                    } else {
                        value
                    };
                    format!("{direction_key}={value}")
                } else {
                    format!("{key}={value}")
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        format!("{name}[{props}]")
    };
    let id = content.state(&selector)?;
    if native {
        return Some(id);
    }
    structure_cells::require()
        .ok()?
        .transform_state(id, Mirror::None, rotation)
}

fn rotated_face(face: &str, rotation: Rotation) -> &str {
    const SIDES: [&str; 4] = ["north", "east", "south", "west"];
    let Some(index) = SIDES.iter().position(|&side| side == face) else {
        return face;
    };
    SIDES[(index + rotation as usize) & 3]
}

pub(super) fn place(piece: &mut Piece<'_>, context: PieceContext<'_>) {
    let Ok(&[index, turn, b0, b1, b2, b3, s0, s1, s2, s3]) = <&[u8; 10]>::try_from(context.payload)
    else {
        return;
    };
    let Some(catalog) = catalog() else { return };
    let Some(template) = catalog
        .as_ref()
        .as_ref()
        .and_then(|table| table.get(usize::from(index)))
    else {
        return;
    };
    let Some(&rotation) = ROTATIONS.get(usize::from(turn)) else {
        return;
    };
    let [w, _, d] = template.raw.size;
    let (dx, dz) = rotate(w - 1, d - 1, rotation);
    let min = context.bounds[0];
    let mut origin = Pos {
        x: min.x - dx.min(0),
        z: min.z - dz.min(0),
        ..min
    };
    // Validate the complete palette before beginning any writes.
    let Some(palette) = template
        .raw
        .palette
        .iter()
        .map(|state| runtime_state(state, rotation))
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let bottom = i32::from_le_bytes([b0, b1, b2, b3]);
    let sea = i32::from_le_bytes([s0, s1, s2, s3]);
    let Some(y) = resolve_floor(piece, context.bounds, origin, bottom, sea) else {
        return;
    };
    origin.y = y;
    let world_pos = |[x, y, z]: [i32; 3]| {
        let (x, z) = rotate(x, z, rotation);
        Pos {
            x: origin.x + x,
            y: origin.y + y,
            z: origin.z + z,
        }
    };
    // Template containers consume their initialization draw before the
    // marker pass assigns the actual table. Keep both authored orders.
    for cell in &template.raw.blocks {
        if cell.is_release_barrel()
            && piece.read(world_pos(cell.pos)).is_some()
            && piece.next_i64().is_none()
        {
            return;
        }
    }
    let mut loot_seeds = BTreeMap::new();
    for &local in &template.loot {
        if piece.read(world_pos(local)).is_some() {
            let Some(seed) = piece.next_i64() else { return };
            loot_seeds.insert(local, seed);
        }
    }
    for cell in &template.raw.blocks {
        let pos = world_pos(cell.pos);
        let Some(old) = piece.read(pos) else { continue };
        let state = palette[cell.state];
        match &cell.nbt {
            Some(data) if template.raw.palette[cell.state].name != MARKER => {
                let mut data = data.clone();
                for key in ["id", "x", "y", "z"] {
                    data.remove(key);
                }
                if let Some(&seed) = loot_seeds.get(&cell.pos) {
                    data.remove("Items");
                    data.insert("LootTable".to_owned(), Value::String(LOOT.to_owned()));
                    data.insert("LootTableSeed".to_owned(), Value::Long(seed));
                }
                if let Ok(data) = fastnbt::to_bytes(&data) {
                    piece.replace_with_block_entity(pos, old, state, &data);
                }
            }
            _ => {
                piece.replace(pos, old, state);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(x: i32, y: i32, z: i32) -> Pos {
        Pos { x, y, z }
    }

    #[test]
    fn the_release_digest_rejects_a_truncation_or_different_template() {
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(matches_digest(b"abc", digest));
        assert!(!matches_digest(b"abd", digest));
        assert!(!matches_digest(b"abc", &digest[1..]));
        assert!(Template::decode(b"abc", digest).is_none());
    }

    #[test]
    fn broad_depression_lowers_the_piece_but_an_isolated_hole_does_not() {
        let bounds = [pos(-5, 0, 10), pos(0, 0, 13)];
        let anchor = -20;
        let floor = |x, z| if x == -1 && z == 12 { -31 } else { -21 };
        assert_eq!(
            buried_floor(anchor, bounds, -64, |p| Some(p.y > floor(p.x, p.z))),
            Some(-20)
        );
        assert_eq!(
            buried_floor(anchor, bounds, -64, |p| {
                Some(p.y > if p.x < -1 { -27 } else { -21 })
            }),
            Some(-26)
        );
        assert_eq!(buried_floor(anchor, bounds, -64, |_| None), None);
    }

    #[test]
    fn loot_marker_must_identify_a_unique_rusty_barrel_below_it() {
        fn template(name: &str, marker: &str) -> RawTemplate {
            let palette = [name, MARKER]
                .into_iter()
                .map(|name| State {
                    name: name.to_owned(),
                    properties: BTreeMap::new(),
                })
                .collect();
            let blocks = vec![
                Cell {
                    pos: [0, 0, 0],
                    state: 0,
                    nbt: Some(HashMap::from([(
                        "id".to_owned(),
                        Value::String("alexscaves:metal_barrel".to_owned()),
                    )])),
                },
                Cell {
                    pos: [0, 1, 0],
                    state: 1,
                    nbt: Some(HashMap::from([
                        ("mode".to_owned(), Value::String("DATA".to_owned())),
                        ("metadata".to_owned(), Value::String(marker.to_owned())),
                    ])),
                },
            ];
            RawTemplate {
                size: [1, 2, 1],
                palette,
                blocks,
                entities: Vec::new(),
            }
        }
        let ruin = Template::new(template(BARREL, "loot_chest")).unwrap();
        assert_eq!(ruin.loot, vec![[0, 0, 0]]);
        assert!(Template::new(template("minecraft:chest", "loot_chest")).is_none());
        assert!(Template::new(template(BARREL, "submarine_damaged")).is_none());
        let mut unhydrated = template(BARREL, "loot_chest");
        unhydrated.blocks[0].nbt = None;
        assert!(Template::new(unhydrated).is_none());
        let mut duplicate = template(BARREL, "loot_chest");
        duplicate.blocks.push(Cell {
            pos: [0, 0, 0],
            state: 0,
            nbt: None,
        });
        assert!(Template::new(duplicate).is_none());
    }

    #[test]
    fn footprint_rotation_is_about_the_release_template_origin() {
        assert_eq!(rotate(15, 16, Rotation::None), (15, 16));
        assert_eq!(rotate(15, 16, Rotation::Clockwise90), (-16, 15));
        assert_eq!(rotate(15, 16, Rotation::Rotate180), (-15, -16));
        assert_eq!(rotate(15, 16, Rotation::CounterClockwise90), (16, -15));
        assert_eq!(rotated_face("north", Rotation::Clockwise90), "east");
        assert_eq!(rotated_face("west", Rotation::Rotate180), "east");
        assert_eq!(rotated_face("south", Rotation::CounterClockwise90), "east");
        assert_eq!(rotated_face("up", Rotation::Clockwise90), "up");
        assert_eq!(
            rotated_face("liquid_logged", Rotation::Clockwise90),
            "liquid_logged"
        );
    }

    #[test]
    fn guardian_counts_the_source_cell_and_checks_the_real_floor() {
        assert_eq!(
            guardian_floor(-35, -64, |y| Some((-42..-19).contains(&y))),
            Some(-43)
        );
        assert_eq!(
            guardian_floor(-35, -64, |y| Some((-42..-20).contains(&y))),
            None
        );
        assert_eq!(
            guardian_floor(-35, -64, |y| (y != -36).then_some(true)),
            None
        );
        assert_eq!(guardian_floor(-35, -64, |_| Some(true)), Some(-64));
    }
}
