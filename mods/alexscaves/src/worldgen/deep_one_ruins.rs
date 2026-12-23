//! The four smaller Deep One ruins in the 2.0.2 Abyssal Chasm.
//! Only original local templates are accepted; the native mod ships no NBT.

use std::{collections::BTreeSet, sync::Arc};

use moddedmc_api::{
    Pos,
    resources::{self, RecipeCache},
    structure_cells::{self, Mirror, Rotation},
    worldgen_configured_features::{Context, Region},
};

use super::templates::{RawTemplate, State};

pub(super) const ID: &str = "alexscaves:deep_one_ruins";
const MUCK: &str = "alexscaves:muck";
const WATER: &str = "minecraft:water";
const BRICKS: &str = "alexscaves:abyssmarine_bricks";
const ALTAR: &str = "alexscaves:abyssal_altar";
const MAX_BYTES: usize = 128 * 1024;
const ROTATIONS: [Rotation; 4] = [
    Rotation::None,
    Rotation::Clockwise90,
    Rotation::Rotate180,
    Rotation::CounterClockwise90,
];
const TEMPLATES: [(&str, &str, [i32; 3], usize); 4] = [
    (
        "alexscaves:deep_one_ruins_0",
        "44ad25425f7fcba3ad317bbc092d88b62ff47650e09a62e40dff6c0900e312f2",
        [13, 11, 12],
        418,
    ),
    (
        "alexscaves:deep_one_ruins_1",
        "74f5869c1022254c9b7a19f893018efa13be41f0b015443ec58c6d36645af2aa",
        [12, 9, 12],
        317,
    ),
    (
        "alexscaves:deep_one_ruins_2",
        "be223655a7692b76ab1684159723ad1e3a83a8c2b419bbefaedc63ee55de4899",
        [7, 16, 7],
        241,
    ),
    (
        "alexscaves:deep_one_ruins_3",
        "8edf8cbc141231072b0c1eed9c536e9e62813622763038d060074e48f7f22789",
        [5, 8, 5],
        17,
    ),
];

#[derive(serde::Deserialize)]
struct Config {
    structures: Vec<String>,
    sink_by: i32,
}

type Catalog = [RawTemplate; TEMPLATES.len()];

fn catalog() -> Option<Arc<Option<Catalog>>> {
    static TEMPLATES_CACHE: RecipeCache<Option<Catalog>> = RecipeCache::new();
    let (_, value) = TEMPLATES_CACHE.current(resources::require().ok()?, |assets| {
        Some((|| {
            TEMPLATES
                .iter()
                .map(|&(name, digest, size, len)| {
                    let (_, path) = name.split_once(':')?;
                    let raw = RawTemplate::decode(
                        &assets.read(&format!("alexscaves:structure/{path}.nbt"))?,
                        digest,
                        MAX_BYTES,
                    )?;
                    valid(&raw, size, len).then_some(raw)
                })
                .collect::<Option<Vec<_>>>()?
                .try_into()
                .ok()
        })())
    })?;
    Some(value)
}

fn valid(raw: &RawTemplate, size: [i32; 3], len: usize) -> bool {
    if raw.size != size
        || raw.blocks.len() != len
        || raw.palette.is_empty()
        || !raw.entities.is_empty()
    {
        return false;
    }
    let mut seen = BTreeSet::new();
    raw.blocks.iter().all(|cell| {
        let Some(state) = raw.palette.get(cell.state) else {
            return false;
        };
        cell.pos
            .into_iter()
            .zip(size)
            .all(|(at, limit)| (0..limit).contains(&at))
            && seen.insert(cell.pos) && cell.nbt.as_ref().is_none_or(|nbt| {
            state.name == ALTAR
                && matches!(nbt.get("id"), Some(fastnbt::Value::String(id)) if id == ALTAR)
                && matches!(nbt.get("Items"), Some(fastnbt::Value::List(items)) if items.is_empty())
        })
    })
}

fn shift_y(pos: Pos, dy: i32) -> Pos {
    Pos {
        y: pos.y + dy,
        ..pos
    }
}

fn block_is(region: &Region<'_>, pos: Pos, name: &str) -> bool {
    region
        .read(pos)
        .and_then(super::block_id)
        .is_some_and(|id| id == name)
}

fn can_replace(region: &Region<'_>, pos: Pos, above_start: i32) -> bool {
    region.replaceable(pos)
        && (above_start < 3
            || region.fluid_at(pos).is_some_and(|(fluid, _)| {
                !matches!(
                    fluid.as_str(),
                    "alexscaves:acid" | "alexscaves:acid_flowing"
                )
            }))
}

fn floor(region: &mut Region<'_>, origin: Pos, bottom: i32) -> Option<Pos> {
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
    block_is(region, at, MUCK).then_some(at)
}

fn rotated_cell([x, y, z]: [i32; 3], [width, _, depth]: [i32; 3], rotation: Rotation) -> [i32; 3] {
    match rotation {
        Rotation::None => [x, y, z],
        Rotation::Clockwise90 => [depth - 1 - z, y, x],
        Rotation::Rotate180 => [width - 1 - x, y, depth - 1 - z],
        Rotation::CounterClockwise90 => [z, y, width - 1 - x],
    }
}

fn rotated_size([width, height, depth]: [i32; 3], rotation: Rotation) -> [i32; 3] {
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

fn native_variant<'a>(key: &'a str, value: &'a str, rotation: Rotation) -> (&'a str, &'a str) {
    let value = match (key, value, rotation) {
        ("facing", value, rotation) => side(value, rotation),
        ("axis", "x", Rotation::Clockwise90 | Rotation::CounterClockwise90) => "z",
        ("axis", "z", Rotation::Clockwise90 | Rotation::CounterClockwise90) => "x",
        _ => value,
    };
    (side(key, rotation), value)
}

fn state_id(state: &State, rotation: Rotation) -> Option<u32> {
    let content = crate::CONTENT.get()?;
    let native = state.name.starts_with("alexscaves:");
    let mut selector = state.name.clone();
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

fn foundations(region: &mut Region<'_>, min: Pos, [width, _, depth]: [i32; 3], bottom: i32) {
    let Some(bricks) = crate::CONTENT
        .get()
        .and_then(|content| content.state(BRICKS))
    else {
        return;
    };
    let can_fill = |region: &Region<'_>, at: Pos| {
        region
            .read(at)
            .filter(|_| block_is(region, at, WATER) || region.collision_full(at) == Some(false))
    };
    let mut starts = Vec::new();
    for dy in 0..=1 {
        for dz in 0..depth {
            for dx in 0..width {
                let p = Pos {
                    x: min.x + dx,
                    y: min.y + dy,
                    z: min.z + dz,
                };
                if region.read(p).is_some()
                    && !block_is(region, p, MUCK)
                    && !block_is(region, p, WATER)
                    && can_fill(region, shift_y(p, -1)).is_some()
                {
                    starts.push(shift_y(p, -1));
                }
            }
        }
    }
    for mut at in starts {
        while at.y > bottom {
            let Some(before) = can_fill(region, at) else {
                break;
            };
            if !region.replace(at, before, bricks) {
                break;
            }
            at.y -= 1;
        }
    }
}

pub(super) fn place(region: &mut Region<'_>, context: Context<'_>) -> bool {
    place_exact(region, context).unwrap_or(false)
}

fn place_exact(region: &mut Region<'_>, context: Context<'_>) -> Option<bool> {
    let config: Config = serde_json::from_str(context.config).ok()?;
    if config.structures.is_empty()
        || config.structures.len() > TEMPLATES.len()
        || !(-32..=32).contains(&config.sink_by)
    {
        return None;
    }
    let floor = floor(region, context.origin, context.bottom_y)?;
    let rotation = ROTATIONS[usize::try_from(region.next_int(4)?).ok()?];
    let chosen = config.structures.get(
        usize::try_from(region.next_int(i32::try_from(config.structures.len()).ok()?)?).ok()?,
    )?;
    let index = TEMPLATES.iter().position(|&(id, _, _, _)| id == chosen)?;
    let catalog = catalog()?;
    let template = catalog.as_ref().as_ref()?.get(index)?;
    let size = rotated_size(template.size, rotation);
    let min = Pos {
        x: floor.x - size[0] / 2,
        y: floor.y - config.sink_by,
        z: floor.z - size[2] / 2,
    };
    let palette = template
        .palette
        .iter()
        .map(|state| state_id(state, rotation))
        .collect::<Option<Vec<_>>>()?;
    let cells = template
        .blocks
        .iter()
        .map(|cell| {
            let [x, y, z] = rotated_cell(cell.pos, template.size, rotation);
            let at = Pos {
                x: min.x + x,
                y: min.y + y,
                z: min.z + z,
            };
            Some((at, region.read(at)?, *palette.get(cell.state)?))
        })
        .collect::<Option<Vec<_>>>()?;

    let mut placed = false;
    for (at, previous, next) in cells {
        // The only authored block entity is an inactive, empty altar. Native
        // placement initializes its registered empty gameplay state. The
        // release's dormant angle and donor decoration are not simulated.
        placed |= region.replace(at, previous, next);
    }
    if placed {
        foundations(region, min, size, context.bottom_y);
    }
    Some(placed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abyssal_biome_starts_the_released_surface_feature() {
        let biome: serde_json::Value = serde_json::from_str(include_str!(
            "../../resources/data/alexscaves/worldgen/biome/abyssal_chasm.json"
        ))
        .unwrap();
        assert_eq!(biome["features"][4][0], ID);
    }

    #[test]
    fn deep_one_ruins_rotate_footprints_facing_connections_and_pillar_axes() {
        assert_eq!(
            rotated_cell([12, 3, 11], [13, 11, 12], Rotation::Clockwise90),
            [0, 3, 12],
        );
        assert_eq!(
            rotated_size([13, 11, 12], Rotation::Clockwise90),
            [12, 11, 13],
        );
        assert_eq!(
            native_variant("axis", "x", Rotation::Clockwise90),
            ("axis", "z"),
        );
        assert_eq!(
            native_variant("facing", "north", Rotation::CounterClockwise90),
            ("facing", "west"),
        );
        assert_eq!(
            native_variant("east", "tall", Rotation::Rotate180),
            ("west", "tall"),
        );
    }
}
