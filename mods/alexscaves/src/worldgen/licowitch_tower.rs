//! The 2.0.2 Candy Cavity tower: one rotated local template and lazy progression loot.

use std::{collections::BTreeMap, sync::Arc};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{ProceduralStructureStart, StructureBounds},
    content::{Content, Difficulty, World, WorldExtension},
    entities::{self, ENTITY_NON_LIVING, EntitiesExtension},
    mobs::{self, Spawn, SpawnCategory, SpawnLocation, SpawnRule},
    resources::{self, RecipeCache},
    structure_cells::{self, Mirror, Rotation},
    worldgen_procedural_structures::{Piece, PieceContext, Start},
};

use super::{
    cake_cave,
    templates::{RawTemplate, State},
};

pub(super) const ID: &str = "alexscaves:licowitch_tower";
const ASSET: &str = "alexscaves:structure/licowitch_tower.nbt";
const RELEASE: &str = "b528fda49cfc0c1b7b6c2cc074a60570a96f17d057e1707c4e6d888711dfb82f";
const SIZE: [i32; 3] = [28, 31, 23];
const DEPTH: i32 = 35;
const SUPPORT_MAX: i32 = 5;
pub(crate) const ORDINARY_LOOT: &str = "alexscaves:chests/licowitch_tower";
pub(crate) const SECRET_LOOT: &str = "alexscaves:chests/licowitch_tower_secret";
const MARKER: &str = "minecraft:structure_block";
const ROTATIONS: [Rotation; 4] = [
    Rotation::None,
    Rotation::Clockwise90,
    Rotation::Rotate180,
    Rotation::CounterClockwise90,
];

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Loot {
    Ordinary,
    Secret,
}

impl Loot {
    fn table(self) -> &'static str {
        match self {
            Self::Ordinary => ORDINARY_LOOT,
            Self::Secret => SECRET_LOOT,
        }
    }
}

struct Tower {
    raw: RawTemplate,
    markers: Vec<([i32; 3], Loot)>,
}

impl Tower {
    fn new(raw: RawTemplate) -> Option<Self> {
        if raw.size != SIZE
            || !raw.entities.is_empty()
            || raw.blocks.len() != 3648
            || raw.palette.len() != 106
        {
            return None;
        }
        let mut cells = BTreeMap::new();
        let mut markers = Vec::new();
        for cell in &raw.blocks {
            if !cell
                .pos
                .into_iter()
                .zip(SIZE)
                .all(|(at, size)| (0..size).contains(&at))
                || cells.insert(cell.pos, cell).is_some()
            {
                return None;
            }
            if raw.palette.get(cell.state)?.name != MARKER {
                continue;
            }
            let nbt = cell.nbt.as_ref()?;
            if !matches!(nbt.get("mode"), Some(Value::String(data)) if data == "DATA") {
                return None;
            }
            let Some(Value::String(marker)) = nbt.get("metadata") else {
                return None;
            };
            let kind = match marker.as_str() {
                "loot_chest" => Loot::Ordinary,
                "secret_loot_chest" => Loot::Secret,
                _ => return None,
            };
            let [x, y, z] = cell.pos;
            markers.push(([x, y - 1, z], kind));
        }
        if markers.len() != 6
            || markers
                .iter()
                .filter(|(_, kind)| *kind == Loot::Secret)
                .count()
                != 1
        {
            return None;
        }
        for (pos, kind) in &markers {
            let lower = cells.get(pos)?;
            let name = raw.palette.get(lower.state)?.name.as_str();
            if !(name == "minecraft:chest"
                || (*kind == Loot::Ordinary && name == "minecraft:barrel"))
                || !matches!(lower.nbt.as_ref()?.get("id"), Some(Value::String(id)) if id == name)
            {
                return None;
            }
        }
        Some(Self { raw, markers })
    }
}

pub(crate) fn require_population(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::StructureBounds,
        WorldExtension::MobWorldQueries,
        WorldExtension::MonsterSpawnDark,
        WorldExtension::Random,
    ] {
        content.require_extension(extension)?;
    }
    entities::require()?.require_extension(EntitiesExtension::Carriers)?;
    mobs::require_structure_mobs()?.require_natural_spawns()
}

pub(crate) fn register_population(
    registry: &mut Registry<'_>,
    rule: SpawnRule,
) -> Result<(), RegistrationError> {
    mobs::require_structure_mobs()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_spawn(
            registry,
            &Spawn {
                kind: crate::licowitch::ID,
                biomes: "",
                category: SpawnCategory::Monster,
                weight: 70,
                min_count: 1,
                max_count: 1,
                location: SpawnLocation::OnGroundDefaultMob,
                carrier_rules: false,
            },
            ID,
            rule,
        )
}

/// The native piece index extends below the original template to place its
/// foundations. Those extra cells are outside the original piece.
fn population_band(pos: Pos, piece: StructureBounds) -> Option<bool> {
    let template_bottom = piece.max.y - (SIZE[1] - 1);
    if !(piece.min.x..=piece.max.x).contains(&pos.x)
        || !(template_bottom..=piece.max.y).contains(&pos.y)
        || !(piece.min.z..=piece.max.z).contains(&pos.z)
    {
        return None;
    }
    Some(pos.y > template_bottom + 2 && pos.y < piece.max.y - 9)
}

fn population_bounds(world: World<'_>, pos: Pos) -> Option<bool> {
    let mut start = StructureBounds::default();
    let mut piece = [StructureBounds::default()];
    // This generator stores exactly one placed piece per Tower start. Look at
    // each referenced start, not just the first start intersecting its chunk.
    for index in 0.. {
        if world.structure_bounds_at(pos, ID, index, &mut start, &mut piece) != 1 {
            return None;
        }
        if let Some(in_band) = population_band(pos, piece[0]) {
            return Some(in_band);
        }
    }
    None
}

pub(crate) fn licowitch_spawn(world: World<'_>, pos: Pos) -> bool {
    // LicowitchEntity.checkLicowitchSpawnRules applies vanilla ground
    // clearance in both branches. Only the original interior ignores light.
    let Some(interior) = population_bounds(world, pos) else {
        return false;
    };
    let clear = if interior {
        world
            .difficulty()
            .is_some_and(|tier| tier != Difficulty::Peaceful)
    } else {
        world.monster_spawn_dark(pos) == Some(true)
    };
    if !clear || world.random_int(2) != Some(0) {
        return false;
    }
    if !interior {
        return true;
    }
    let Ok(entities) = entities::require() else {
        return false;
    };
    let coords = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    // This Java query inflates a unit block AABB, not a point or sphere.
    let count = entities
        .entities_matching(
            world,
            coords.map(|coord| coord - 32.),
            coords.map(|coord| coord + 33.),
            -1,
            ENTITY_NON_LIVING,
        )
        .into_iter()
        .filter(|&id| {
            entities
                .with_entity(world, id, |entity| {
                    crate::mob_catalog::logical_entity_id(entity) == crate::licowitch::ID
                })
                .unwrap_or(false)
        })
        .take(4)
        .count();
    count < 4
}

fn tower() -> Option<Arc<Option<Tower>>> {
    static CACHE: RecipeCache<Option<Tower>> = RecipeCache::new();
    let (_, value) = CACHE.current(resources::require().ok()?, |resources| {
        Some((|| {
            Tower::new(RawTemplate::decode(
                &resources.read(ASSET)?,
                RELEASE,
                256 * 1024,
            )?)
        })())
    })?;
    Some(value)
}

fn rotate(x: i32, z: i32, turn: Rotation) -> [i32; 2] {
    match turn {
        Rotation::None => [x, z],
        Rotation::Clockwise90 => [-z, x],
        Rotation::Rotate180 => [-x, -z],
        Rotation::CounterClockwise90 => [z, -x],
    }
}

pub(super) fn start(region: &mut Start<'_>, context: ProceduralStructureStart) -> Option<Pos> {
    let x = context.chunk_x.checked_mul(16)?;
    let z = context.chunk_z.checked_mul(16)?;
    for qx in ((x + 9 - 20) >> 2)..=((x + 9 + 20) >> 2) {
        for qz in ((z + 9 - 20) >> 2)..=((z + 9 + 20) >> 2) {
            if region.biome(Pos {
                x: qx,
                y: -30 >> 2,
                z: qz,
            }) != Some(cake_cave::BIOME)
            {
                return None;
            }
        }
    }
    tower()?.as_ref().as_ref()?;
    let turn = u8::try_from(region.next_int(4)?).ok()?;
    let rotation = *ROTATIONS.get(usize::from(turn))?;
    let [w, h, d] = SIZE;
    let [cx, cz] = rotate(w / 2, d / 2, rotation);
    // This subclass overrides the ordinary cave floor search completely.
    let y = cake_cave::plateau(x + cx, z + cz, 7, true) as i32;
    if y < context.bottom_y || y > context.sea_level - DEPTH || y + h > context.top_y {
        return None;
    }
    let [dx, dz] = rotate(w - 1, d - 1, rotation);
    let support_bottom = (y - SUPPORT_MAX - 1).max(context.bottom_y);
    let min = Pos {
        x: x + dx.min(0),
        y: support_bottom,
        z: z + dz.min(0),
    };
    let max = Pos {
        x: x + dx.max(0),
        y: y + h - 1,
        z: z + dz.max(0),
    };
    let [a, b, c, e] = y.to_le_bytes();
    region
        .add_piece(min, max, &[turn, a, b, c, e])
        .then_some(Pos {
            x: x + 8,
            y: 0,
            z: z + 8,
        })
}

fn rotated_face(face: &str, turn: Rotation) -> &str {
    const SIDES: [&str; 4] = ["north", "east", "south", "west"];
    SIDES
        .iter()
        .position(|side| *side == face)
        .map_or(face, |side| SIDES[(side + turn as usize) % SIDES.len()])
}

fn runtime_state(state: &State, turn: Rotation) -> Option<u32> {
    let content = crate::CONTENT.get()?;
    let name = match state.name.as_str() {
        MARKER => return content.state("minecraft:air"),
        "minecraft:chain" => "minecraft:iron_chain",
        name => name,
    };
    let native = name.starts_with("alexscaves:");
    let quarter = matches!(turn, Rotation::Clockwise90 | Rotation::CounterClockwise90);
    let mut selector = name.to_owned();
    if !state.properties.is_empty() {
        let properties = state
            .properties
            .iter()
            .map(|(key, value)| {
                if !native {
                    return (key.as_str(), value.as_str());
                }
                let value = match (key.as_str(), value.as_str()) {
                    ("facing", face) => rotated_face(face, turn),
                    ("axis", "x") if quarter => "z",
                    ("axis", "z") if quarter => "x",
                    (_, value) => value,
                };
                (rotated_face(key, turn), value)
            })
            .collect::<BTreeMap<_, _>>();
        selector.push('[');
        for (i, (k, v)) in properties.into_iter().enumerate() {
            if i != 0 {
                selector.push(',');
            }
            selector.push_str(k);
            selector.push('=');
            selector.push_str(v);
        }
        selector.push(']');
    }
    let id = content.state(&selector)?;
    if native || turn == Rotation::None {
        Some(id)
    } else {
        structure_cells::require()
            .ok()?
            .transform_state(id, Mirror::None, turn)
    }
}

fn support(piece: &mut Piece<'_>, context: &PieceContext<'_>, ground: i32) {
    let Some(content) = crate::CONTENT.get() else {
        return;
    };
    let (Some(chocolate), Some(cake)) = (
        content.state("alexscaves:block_of_chocolate"),
        content.state("alexscaves:cake_layer"),
    ) else {
        return;
    };
    let passable = |piece: &Piece<'_>, pos: Pos, state: u32| {
        piece.has_fluid(pos)
            || super::block_id(state).is_some_and(|id| {
                matches!(
                    id.as_str(),
                    "minecraft:air"
                        | "minecraft:cave_air"
                        | "minecraft:void_air"
                        | "alexscaves:licoroot_sprout"
                )
            })
    };
    let [min, max] = context.bounds;
    let [chunk_min, chunk_max] = context.chunk_bounds;
    for z in min.z.max(chunk_min.z)..=max.z.min(chunk_max.z) {
        for x in min.x.max(chunk_min.x)..=max.x.min(chunk_max.x) {
            for y in ground..=ground + 1 {
                let start = Pos { x, y, z };
                let Some(top) = piece.read(start) else {
                    continue;
                };
                if passable(piece, start, top) {
                    continue;
                }
                let Some(drawn) = piece.next_int(3) else {
                    return;
                };
                let length = drawn + 3;
                for depth in 0..length {
                    let pos = Pos {
                        y: y - 1 - depth,
                        ..start
                    };
                    let Some(old) = piece.read(pos) else { break };
                    if pos.y <= chunk_min.y || !passable(piece, pos, old) {
                        break;
                    }
                    let next = if (depth as f32) < (length as f32) * 0.4 {
                        chocolate
                    } else {
                        cake
                    };
                    piece.replace(pos, old, next);
                }
            }
        }
    }
}

pub(super) fn place(piece: &mut Piece<'_>, context: PieceContext<'_>) {
    let &[turn, a, b, c, d] = context.payload else {
        return;
    };
    let Some(&rotation) = ROTATIONS.get(usize::from(turn)) else {
        return;
    };
    let Some(asset) = tower() else { return };
    let Some(tower) = asset.as_ref() else { return };
    let Some(palette) = tower
        .raw
        .palette
        .iter()
        .map(|s| runtime_state(s, rotation))
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let [w, _, depth] = SIZE;
    let [dx, dz] = rotate(w - 1, depth - 1, rotation);
    let min = context.bounds[0];
    let ground = i32::from_le_bytes([a, b, c, d]);
    let origin = Pos {
        x: min.x - dx.min(0),
        y: ground,
        z: min.z - dz.min(0),
    };
    let world = |[x, y, z]: [i32; 3]| {
        let [x, z] = rotate(x, z, rotation);
        Pos {
            x: origin.x + x,
            y: origin.y + y,
            z: origin.z + z,
        }
    };
    for (local, _) in &tower.markers {
        if piece.read(world(*local)).is_some() && piece.next_i64().is_none() {
            return;
        }
    }
    let mut loot = BTreeMap::new();
    for &(local, kind) in &tower.markers {
        if piece.read(world(local)).is_some() {
            let Some(seed) = piece.next_i64() else { return };
            loot.insert(local, (kind, seed));
        }
    }
    for cell in &tower.raw.blocks {
        let pos = world(cell.pos);
        let Some(old) = piece.read(pos) else { continue };
        let name = tower.raw.palette[cell.state].name.as_str();
        let state = palette[cell.state];
        if let Some(data) = cell
            .nbt
            .as_ref()
            .filter(|_| !matches!(name, MARKER | "alexscaves:conversion_crucible"))
        {
            let mut data = data.clone();
            for key in ["id", "x", "y", "z"] {
                data.remove(key);
            }
            if let Some(&(kind, seed)) = loot.get(&cell.pos) {
                data.remove("Items");
                data.insert(
                    "LootTable".to_owned(),
                    Value::String(kind.table().to_owned()),
                );
                data.insert("LootTableSeed".to_owned(), Value::Long(seed));
            }
            if let Ok(data) = fastnbt::to_bytes(&data) {
                piece.replace_with_block_entity(pos, old, state, &data);
            }
        } else {
            piece.replace(pos, old, state);
        }
    }
    support(piece, &context, ground);
}

#[cfg(test)]
mod population_tests {
    use super::*;

    #[test]
    fn uses_rotated_template_bounds_and_excludes_supports_and_both_band_edges() {
        let piece = moddedmc_api::abi::StructureBounds {
            min: Pos {
                x: -2662,
                y: -6,
                z: -1280,
            },
            max: Pos {
                x: -2640,
                y: 30,
                z: -1253,
            },
        };
        let admission = |x, y, z| population_band(Pos { x, y, z }, piece);
        assert_eq!(admission(-2662, -6, -1280), None);
        assert_eq!(admission(-2662, 2, -1280), Some(false));
        assert_eq!(admission(-2662, 3, -1280), Some(true));
        assert_eq!(admission(-2640, 20, -1253), Some(true));
        assert_eq!(admission(-2640, 21, -1253), Some(false));
        assert_eq!(admission(-2663, 15, -1280), None);
        assert_eq!(admission(-2640, 15, -1252), None);
        assert_eq!(admission(-2640, 31, -1253), None);
    }
}
