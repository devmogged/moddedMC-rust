//! The two released Soda Bottle landmarks, seated on generated Candy terrain.

use std::{collections::BTreeSet, sync::Arc};

use moddedmc_api::{
    Pos,
    abi::ProceduralStructureStart,
    resources::{self, RecipeCache},
    structure_cells::Rotation,
    tags,
    worldgen_procedural_structures::{FloorContext, FloorPlan, Piece, PieceContext, Start},
};

use super::{cake_cave, templates::RawTemplate};

pub(super) const ID: &str = "alexscaves:soda_bottle";
const CHUNK_SIZE: i32 = 16;
const START_Y: i32 = 19;
const MIN_DEPTH: i32 = 35;
const FLOOR_REVISION: u16 = 2;
const ROTATIONS: [Rotation; 4] = [
    Rotation::None,
    Rotation::Clockwise90,
    Rotation::Rotate180,
    Rotation::CounterClockwise90,
];

struct TemplateSpec {
    asset: &'static str,
    digest: &'static str,
    size: [i32; 3],
    count: usize,
}

const TEMPLATES: [TemplateSpec; 2] = [
    TemplateSpec {
        asset: "alexscaves:structure/soda_bottle.nbt",
        digest: "b4fa330340cdb8129e56788add9644955543f271288e09bc2bcdeaad3ddd340c",
        size: [11, 26, 11],
        count: 1573,
    },
    TemplateSpec {
        asset: "alexscaves:structure/soda_bottle_side.nbt",
        digest: "bc3799ec18380bd1c96c3bb4acf03718f420ebe91f8ada5a52769030d8f6faee",
        size: [11, 11, 26],
        count: 1565,
    },
];

fn valid(raw: &RawTemplate, expected: &TemplateSpec) -> bool {
    if raw.size != expected.size
        || raw.blocks.len() != expected.count
        || !raw.entities.is_empty()
        || raw.palette.is_empty()
        || raw.palette.iter().any(|state| {
            !matches!(
                state.name.as_str(),
                "alexscaves:sugar_glass"
                    | "minecraft:air"
                    | "minecraft:purple_concrete"
                    | "minecraft:orange_concrete"
            ) || !state.properties.is_empty()
        })
    {
        return false;
    }
    let mut seen = BTreeSet::new();
    raw.blocks.iter().all(|cell| {
        cell.nbt.is_none()
            && cell.state < raw.palette.len()
            && cell
                .pos
                .into_iter()
                .zip(raw.size)
                .all(|(at, limit)| (0..limit).contains(&at))
            && seen.insert(cell.pos)
    })
}

type Catalog = [RawTemplate; TEMPLATES.len()];

fn catalog() -> Option<Arc<Option<Catalog>>> {
    static CACHE: RecipeCache<Option<Catalog>> = RecipeCache::new();
    let (_, value) = CACHE.current(resources::require().ok()?, |resources| {
        Some((|| {
            TEMPLATES
                .iter()
                .map(|expected| {
                    let raw = RawTemplate::decode(
                        &resources.read(expected.asset)?,
                        expected.digest,
                        64 * 1024,
                    )?;
                    valid(&raw, expected).then_some(raw)
                })
                .collect::<Option<Vec<_>>>()?
                .try_into()
                .ok()
        })())
    })?;
    Some(value)
}

fn rotate(x: i32, z: i32, rotation: Rotation) -> [i32; 2] {
    match rotation {
        Rotation::None => [x, z],
        Rotation::Clockwise90 => [-z, x],
        Rotation::Rotate180 => [-x, -z],
        Rotation::CounterClockwise90 => [z, -x],
    }
}

fn surrounded_by_candy(region: &mut Start<'_>, x: i32, z: i32) -> bool {
    // Original checks all sampled quart biomes within 20 blocks of (+9,+9) at y=-30.
    (((x + 9 - 20) >> 2)..=((x + 9 + 20) >> 2)).all(|x| {
        (((z + 9 - 20) >> 2)..=((z + 9 + 20) >> 2))
            .all(|z| region.biome(Pos { x, y: -30 >> 2, z }) == Some(cake_cave::BIOME))
    })
}

pub(super) fn start(region: &mut Start<'_>, context: ProceduralStructureStart) -> Option<Pos> {
    let catalog = catalog()?;
    let templates = catalog.as_ref().as_ref()?;
    let x = context.chunk_x.checked_mul(CHUNK_SIZE)?;
    let z = context.chunk_z.checked_mul(CHUNK_SIZE)?;
    if !surrounded_by_candy(region, x, z) {
        return None;
    }
    let turn = u8::try_from(region.next_int(4)?).ok()?;
    let rotation = *ROTATIONS.get(usize::from(turn))?;
    let index = u8::try_from(region.next_int(i32::try_from(TEMPLATES.len()).ok()?)?).ok()?;
    let [w, h, d] = templates.get(usize::from(index))?.size;
    let [dx, dz] = rotate(w - 1, d - 1, rotation);
    let min = Pos {
        x: x + dx.min(0),
        y: START_Y,
        z: z + dz.min(0),
    };
    let max = Pos {
        x: x + dx.max(0),
        y: START_Y + h - 1,
        z: z + dz.max(0),
    };
    let mut payload = [0; 10];
    payload[0] = index;
    payload[1] = turn;
    payload[2..6].copy_from_slice(&context.bottom_y.to_le_bytes());
    payload[6..].copy_from_slice(&context.sea_level.to_le_bytes());
    let band = sample_band(context.bottom_y, context.top_y)?;
    region
        .add_prepared_piece_with_terrain(min, max, band, FLOOR_REVISION, &payload, cake_cave::ID)
        .then_some(Pos {
            x: x + CHUNK_SIZE / 2,
            y: START_Y,
            z: z + CHUNK_SIZE / 2,
        })
}

fn sample_band(bottom: i32, top: i32) -> Option<[i32; 2]> {
    // The center scans from bottom+3 to max(ocean floor, 63)-35.
    // Every footprint column sinks from the chosen anchor-1 to bottom+2.
    // Without a floor candidate, the release starts that sink at 19-1.
    let lowest = bottom.checked_add(2)?;
    let highest = (top.max(63) - MIN_DEPTH)
        .max(START_Y - 1)
        .max(bottom.checked_add(3)?);
    (highest < top && lowest <= highest).then_some([lowest, highest])
}

struct Layout {
    index: usize,
    rotation: Rotation,
    bottom: i32,
    sea: i32,
}

impl Layout {
    fn from_payload(bytes: &[u8]) -> Option<Self> {
        let &[index, turn, b0, b1, b2, b3, s0, s1, s2, s3] = <&[u8; 10]>::try_from(bytes).ok()?;
        let index = usize::from(index);
        TEMPLATES.get(index)?;
        Some(Self {
            index,
            rotation: *ROTATIONS.get(usize::from(turn))?,
            bottom: i32::from_le_bytes([b0, b1, b2, b3]),
            sea: i32::from_le_bytes([s0, s1, s2, s3]),
        })
    }

    fn accepts_floor(&self, floor: i32) -> bool {
        floor >= self.bottom
            && self
                .sea
                .checked_sub(MIN_DEPTH)
                .is_some_and(|cutoff| floor <= cutoff)
    }
}

fn floor_candidates(
    bottom: i32,
    ceiling: i32,
    mut replaceable: impl FnMut(i32) -> Option<bool>,
) -> Option<Vec<i32>> {
    let mut floors = Vec::new();
    let mut prior = replaceable(bottom + 3)?;
    for y in (bottom + 4)..=ceiling {
        let current = replaceable(y)?;
        if !prior && current {
            floors.push(y);
        }
        prior = current;
    }
    Some(floors)
}

fn sink(
    bounds: [Pos; 2],
    anchor: i32,
    bottom: i32,
    mut skip: impl FnMut(Pos) -> Option<bool>,
) -> Option<i32> {
    let [min, max] = bounds;
    let mut lowest = anchor - 1;
    for x in min.x..=max.x {
        for z in min.z..=max.z {
            let mut y = anchor - 1;
            while y > bottom + 1 && skip(Pos { x, y, z })? {
                y -= 1;
            }
            lowest = lowest.min(y);
        }
    }
    Some(lowest)
}

pub(super) fn prepare(plan: &mut FloorPlan<'_>, context: FloorContext<'_>) -> Option<i32> {
    let layout = Layout::from_payload(context.payload)?;
    let [w, _, d] = TEMPLATES[layout.index].size;
    let [dx, dz] = rotate(w - 1, d - 1, layout.rotation);
    let min = context.bounds[0];
    let [origin_x, origin_z] = [min.x - dx.min(0), min.z - dz.min(0)];
    let [cx, cz] = rotate(w / 2, d / 2, layout.rotation);
    let [x, z] = [origin_x + cx, origin_z + cz];
    let ceiling = plan.ocean_floor(x, z)?.max(63) - MIN_DEPTH;
    let choices = floor_candidates(layout.bottom, ceiling, |y| {
        let cell = plan.terrain(Pos { x, y, z })?;
        Some(cell.air || cell.replaceable)
    })?;
    let anchor = match choices.as_slice() {
        [] => START_Y,
        [only] => *only,
        many => {
            *many.get(usize::try_from(plan.next_int(i32::try_from(many.len()).ok()?)?).ok()?)?
        }
    };
    let tags = tags::require().ok()?;
    let floor = sink(context.bounds, anchor, layout.bottom, |pos| {
        let cell = plan.terrain(pos)?;
        Some(
            cell.air
                || cell.water
                || super::block_id(cell.state)
                    .is_some_and(|id| tags.contains("block", "minecraft:ice", &id)),
        )
    })?;
    layout.accepts_floor(floor).then_some(floor)
}

pub(super) fn place(piece: &mut Piece<'_>, context: PieceContext<'_>) {
    let Some(layout) = Layout::from_payload(context.payload) else {
        return;
    };
    let Some(templates) = catalog() else { return };
    let Some(template) = templates
        .as_ref()
        .as_ref()
        .and_then(|values| values.get(layout.index))
    else {
        return;
    };
    let rotation = layout.rotation;
    let Some(content) = crate::CONTENT.get() else {
        return;
    };
    let Some(palette) = template
        .palette
        .iter()
        .map(|state| {
            // The authored purple and orange concrete are both liquid markers.
            content.state(match state.name.as_str() {
                "minecraft:purple_concrete" | "minecraft:orange_concrete" => {
                    "alexscaves:purple_soda[level=0]"
                }
                name => name,
            })
        })
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let [w, _, d] = template.size;
    let [dx, dz] = rotate(w - 1, d - 1, rotation);
    let min = context.bounds[0];
    let [x, z] = [min.x - dx.min(0), min.z - dz.min(0)];
    // The read-only planner runs before mutable Features and this min Y has
    // already been aligned for every intersecting target chunk and cold continuation.
    let y = min.y;
    if !layout.accepts_floor(y) {
        return;
    }
    let [chunk_min, chunk_max] = context.chunk_bounds;
    for cell in &template.blocks {
        let [tx, ty, tz] = cell.pos;
        let [x0, z0] = rotate(tx, tz, rotation);
        let p = Pos {
            x: x + x0,
            y: y + ty,
            z: z + z0,
        };
        if (chunk_min.x..=chunk_max.x).contains(&p.x) && (chunk_min.z..=chunk_max.z).contains(&p.z)
        {
            let next = palette[cell.state];
            if let Some(state) = piece.read(p).filter(|&state| state != next) {
                piece.replace(p, state, next);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_band_covers_center_transitions_and_the_deepest_footprint_reads() {
        assert_eq!(sample_band(-64, 320), Some([-62, 285]));
        assert_eq!(sample_band(-64, 43), Some([-62, 28]));
        assert_eq!(sample_band(-64, 27), None);
    }

    #[test]
    fn sees_distinct_loaded_cave_floors_without_choosing_a_roof() {
        let layers = floor_candidates(-64, 2, |y| {
            Some((-55..=-50).contains(&y) || (-25..=-19).contains(&y))
        });
        assert_eq!(layers, Some(vec![-55, -25]));
        assert_eq!(
            floor_candidates(-64, 2, |y| (y != -28).then_some(true)),
            None
        );
    }

    #[test]
    fn seats_the_template_at_the_deepest_supported_footprint_cell() {
        let min = Pos { x: 0, y: 19, z: 0 };
        let max = Pos { x: 1, y: 44, z: 1 };
        let floor = sink([min, max], -24, -64, |p| Some(p.x == 1 && p.y > -30));
        assert_eq!(floor, Some(-30));
    }
}
