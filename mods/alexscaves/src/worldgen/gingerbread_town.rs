//! Natural Gingerbread Town from the licensed local Alex's Caves 2.0.2 templates.
mod catalog;
mod layout;

use fastnbt::{Value, nbt};
use moddedmc_api::{
    Pos,
    abi::ProceduralStructureStart,
    tags,
    worldgen_procedural_structures::{Piece, PieceContext, Start},
};

use self::layout::{Bearing, House, Plan, Road};
use super::{block_id, cake_cave, templates};

pub(super) const ID: &str = "alexscaves:gingerbread_town";
const LOOT: &str = "alexscaves:chests/gingerbread_town";
const REPLACEABLES: &str = "alexscaves:gingerbread_town_gen_replaceables";
const DEPTH: i32 = 35;

fn plateau(pos: Pos) -> i32 {
    cake_cave::plateau(pos.x, pos.z, 7, true) as i32
}

fn house_start(
    start: &mut Start<'_>,
    context: ProceduralStructureStart,
    house: House,
    size: [i32; 3],
) -> Option<bool> {
    let [w, h, d] = size;
    let [x, _, z] = templates::rotated_cell([w / 2, 0, d / 2], size, house.direction.turn());
    let center = house.bounds.min.offset(x, 0, z);
    let at = plateau(center);
    let floor = at - 1; // The released House moves down once after its plateau query.
    if at > context.sea_level - DEPTH || floor < context.bottom_y || floor + h > context.top_y {
        return Some(true);
    }
    let min = Pos {
        y: floor,
        ..house.bounds.min
    };
    let max = Pos {
        y: floor + h - 1,
        ..house.bounds.max
    };
    Some(start.add_piece(min, max, &[1, house.template, house.direction.0]))
}

fn road_start(
    start: &mut Start<'_>,
    context: ProceduralStructureStart,
    road: Road,
) -> Option<bool> {
    let tail = road.column(road.length);
    let cap = (0..road.length)
        .map(|column| plateau(road.column(column)) + 1)
        .max()?
        .max(10)
        .min(context.top_y - 1);
    let min = Pos {
        x: road.origin.x.min(tail.x),
        y: context.bottom_y.max(-64),
        z: road.origin.z.min(tail.z),
    };
    let max = Pos {
        x: road.origin.x.max(tail.x),
        y: cap,
        z: road.origin.z.max(tail.z),
    };
    let length = u8::try_from(road.length).ok()?;
    Some(start.add_piece(min, max, &[0, length, road.direction.0]))
}

pub(super) fn start(start: &mut Start<'_>, context: ProceduralStructureStart) -> Option<Pos> {
    let x = context.chunk_x.checked_mul(16)?;
    let z = context.chunk_z.checked_mul(16)?;
    if !super::caves::candy_plateau_site(start, x, z) {
        return None;
    }
    let assets = catalog::town()?;
    let assets = assets.as_ref().as_ref()?;
    let sizes = std::array::from_fn(|i| assets[i].raw.size);
    let origin = Pos { x, y: 0, z };
    let pieces = layout::town(origin, &sizes, |n| start.next_int(n))?;
    for piece in pieces {
        let accepted = match piece {
            Plan::Road(road) => road_start(start, context, road)?,
            Plan::House(house) => {
                house_start(start, context, house, sizes[usize::from(house.template)])?
            }
        };
        if !accepted {
            return None;
        }
    }
    Some(origin.offset(8, 0, 8))
}

pub(super) fn place(piece: &mut Piece<'_>, context: PieceContext<'_>) {
    let &[domain, index, turn @ 0..=3] = context.payload else {
        return;
    };
    let direction = Bearing(turn);
    if domain == 0 {
        place_road(piece, context, direction, i32::from(index));
    } else if domain == 1 {
        place_house(piece, context, direction, usize::from(index));
    }
}

fn place_road(piece: &mut Piece<'_>, context: PieceContext<'_>, direction: Bearing, length: i32) {
    let (Some(content), Ok(tags)) = (crate::CONTENT.get(), tags::require()) else {
        return;
    };
    let (Some(brick), Some(slab)) = (
        content.state("alexscaves:gingerbread_bricks"),
        content.state("alexscaves:gingerbread_brick_slab[type=bottom,waterlogged=false]"),
    ) else {
        return;
    };
    let [min, max] = context.bounds;
    let [dx, dz] = direction.step();
    let origin = Pos {
        x: if dx < 0 { max.x } else { min.x },
        y: 0,
        z: if dz < 0 { max.z } else { min.z },
    };
    let road = Road {
        origin,
        length,
        branches: 0,
        direction,
    };
    let mut previous_y = -1;
    for i in 0..length {
        let start = road.column(i);
        let Some((pos, pave)) = road_surface(piece, start, min.y, tags) else {
            continue;
        };
        if pave && let Some(old) = piece.read(pos) {
            piece.replace(pos, old, brick);
            if i > 0 && previous_y > pos.y {
                let top = pos.offset(0, 1, 0);
                if let Some(old) = piece.read(top) {
                    piece.replace(top, old, slab);
                }
            }
        }
        // The released cursor advances even through a refused surface.
        previous_y = pos.y;
    }
}

fn road_surface(
    piece: &Piece<'_>,
    column: Pos,
    lower: i32,
    tags: tags::Tags,
) -> Option<(Pos, bool)> {
    let mut pos = Pos {
        y: plateau(column) - 1,
        ..column
    };
    if pos.y < lower {
        return None;
    }
    // isSolid is the original material check under the cursor, not the
    // full-collision-cube or player-facing placement predicate.
    // Released BlockPos.above() is a one-step material test, not a floor scan.
    if piece.block_solid(pos.offset(0, 1, 0))? {
        pos.y += 1;
    }
    let surface = piece.terrain(pos)?;
    let in_tag =
        block_id(surface.state).is_some_and(|id| tags.contains("block", REPLACEABLES, &id));
    if in_tag {
        return Some((pos, true));
    }
    if surface.replaceable {
        return Some((pos.offset(0, -1, 0), true));
    }
    Some((pos, false))
}

fn place_house(piece: &mut Piece<'_>, context: PieceContext<'_>, direction: Bearing, index: usize) {
    let Some(assets) = catalog::town() else {
        return;
    };
    let Some(template) = assets
        .as_ref()
        .as_ref()
        .and_then(|catalog| catalog.get(index))
    else {
        return;
    };
    let min = context.bounds[0];
    let turn = direction.turn();
    let position = |at| {
        let [dx, dy, dz] = templates::rotated_cell(at, template.raw.size, turn);
        min.offset(dx, dy, dz)
    };
    let mut loot = std::collections::BTreeMap::new();
    for &local in &template.loot_at {
        if piece.read(position(local)).is_some() {
            let Some(seed) = piece.next_i64() else { return };
            loot.insert(local, seed);
        }
    }
    for cell in &template.raw.blocks {
        let pos = position(cell.pos);
        let Some(old) = piece.read(pos) else { continue };
        let state = template.states[cell.state][usize::from(direction.0)];
        if let Some(&seed) = loot.get(&cell.pos) {
            if let Ok(data) = fastnbt::to_bytes(&nbt!({
                "LootTable": Value::String(LOOT.to_owned()),
                "LootTableSeed": Value::Long(seed)
            })) {
                piece.replace_with_block_entity(pos, old, state, &data);
            }
        } else {
            piece.replace(pos, old, state);
        }
    }
}

// Original 2.0.2 `worldgen/structure/gingerbread_town.json` gives its
// individual occupied pieces a monster override, not a Candy biome pool.
pub(crate) const RESIDENT: &str = "alexscaves:gingerbread_man";

pub(crate) fn register_population(
    reg: &mut moddedmc_api::Registry<'_>,
    rule: moddedmc_api::mobs::SpawnRule,
) -> Result<(), moddedmc_api::RegistrationError> {
    use moddedmc_api::mobs::{self, Spawn, SpawnCategory, SpawnLocation};

    mobs::require_structure_mobs()
        .map_err(|_| moddedmc_api::RegistrationError::InvalidDefinition)?
        .add_spawn(
            reg,
            &Spawn {
                kind: RESIDENT,
                biomes: "",
                category: SpawnCategory::Monster,
                weight: 100,
                min_count: 4,
                max_count: 4,
                location: SpawnLocation::OnGroundDefaultMob,
                carrier_rules: false,
            },
            ID,
            rule,
        )
}

pub(crate) fn allows_resident(world: moddedmc_api::content::World<'_>) -> bool {
    // The exact Java spawn placement delegates to checkAnyLightMonsterSpawnRules.
    // Native OnGroundDefaultMob owns the vanilla localized ground/volume match.
    world
        .difficulty()
        .is_some_and(|tier| tier != moddedmc_api::content::Difficulty::Peaceful)
}
