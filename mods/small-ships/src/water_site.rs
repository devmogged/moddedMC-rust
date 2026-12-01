//! Loaded terrain preview of Small Ships 2.0.2 WaterSpawnFinder.java.
//! This does not reserve a site, check occupancy, or authorize construction.
use crate::{API, dockyard::hull_parts, ship::TYPES};
use moddedmc_api::{Pos, abi::UNLOADED_STATE, content::World};
use std::collections::HashMap;

const RADIUS: i32 = 24;
// Bound synchronous host reads per requested hull. A budget exhausted scan
// must never be reported as proof that there is no site.
const COLUMN_BUDGET: usize = 4096;

fn depth(kind: usize) -> Option<i32> {
    let parts = hull_parts(kind);
    (!parts.is_empty()).then(|| (-parts.iter().map(|p| p[1]).fold(0., f64::min)).ceil() as i32 + 1)
}

fn footprint(kind: usize, yard: Pos, site: Pos, mut visit: impl FnMut(Pos) -> bool) -> bool {
    // The hull faces away from the yard. Square part AABBs are translated
    // exactly as in Definition.boxAt; a border touch excludes the next cell.
    let yaw = (-f64::from(site.x - yard.x)).atan2(f64::from(site.z - yard.z));
    let (sin, cos) = yaw.sin_cos();
    for &[fore, _, lateral, width, _] in hull_parts(kind) {
        let x = f64::from(site.x) + 0.5 - fore * sin - lateral * cos;
        let z = f64::from(site.z) + 0.5 + fore * cos - lateral * sin;
        let half = width / 2.;
        for bx in (x - half).floor() as i32..=(x + half - 1e-4).floor() as i32 {
            for bz in (z - half).floor() as i32..=(z + half - 1e-4).floor() as i32 {
                if !visit(Pos {
                    x: bx,
                    y: site.y,
                    z: bz,
                }) {
                    return false;
                }
            }
        }
    }
    true
}

#[derive(Debug, PartialEq, Eq)]
enum Search {
    Found(Pos),
    None,
    Incomplete,
}

fn search(
    kind: usize,
    yard: Pos,
    budget: usize,
    mut column: impl FnMut(Pos, i32, i32) -> Option<bool>,
) -> Search {
    let Some(depth) = depth(kind) else {
        return Search::Incomplete;
    };
    let mut cache = HashMap::new();
    let mut incomplete = false;
    let mut exhausted = false;
    let mut fits = |pos, depth, clearance| {
        let key = (pos, depth, clearance);
        if let Some(result) = cache.get(&key) {
            return *result;
        }
        if cache.len() >= budget {
            exhausted = true;
            return false;
        }
        let result = column(pos, depth, clearance);
        incomplete |= result.is_none();
        let fits = result == Some(true);
        cache.insert(key, fits);
        fits
    };
    for r in 1..=RADIUS {
        for dx in -r..=r {
            for dz in -r..=r {
                if dx.abs().max(dz.abs()) != r {
                    continue;
                }
                for dy in -4..=4 {
                    let site = Pos {
                        x: yard.x + dx,
                        y: yard.y + dy,
                        z: yard.z + dz,
                    };
                    // The center only needs to be a water surface: a hull
                    // whose parts leave a gap amidships need not cover it.
                    if fits(site, 1, 1) && footprint(kind, yard, site, |p| fits(p, depth, 3)) {
                        return Search::Found(site);
                    }
                }
            }
        }
    }
    if incomplete || exhausted {
        Search::Incomplete
    } else {
        Search::None
    }
}

fn water_column(
    world: World<'_>,
    surface: Pos,
    depth: i32,
    clearance: i32,
    air: &[u32; 3],
) -> Option<bool> {
    for dy in 0..depth {
        let fluid = world.fluid_id(Pos {
            y: surface.y - dy,
            ..surface
        })?;
        if !matches!(
            fluid.as_str(),
            "minecraft:water" | "minecraft:flowing_water"
        ) {
            return Some(false);
        }
    }
    let above = [1, 2, 3].map(|dy| Pos {
        y: surface.y + dy,
        ..surface
    });
    let mut states = [UNLOADED_STATE; 3];
    let count = clearance as usize;
    if !world.read(&above[..count], &mut states[..count])
        || states[..count].contains(&UNLOADED_STATE)
    {
        return None;
    }
    Some(states[..count].iter().all(|state| air.contains(state)))
}

pub fn preview(world: World<'_>, yard: Pos, kind: usize) -> String {
    let Some((name, depth)) = TYPES.get(kind).zip(depth(kind)) else {
        return "Water site preview unavailable.".into();
    };
    let Some(api) = API.get() else {
        return "Water site preview unavailable.".into();
    };
    let [Some(a), Some(b), Some(c)] = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
        .map(|id| api.content.state(id))
    else {
        return "Water site preview unavailable; air states unknown.".into();
    };
    let result = search(kind, yard, COLUMN_BUDGET, |p, depth, clearance| {
        water_column(world, p, depth, clearance, &[a, b, c])
    });
    let result = match result {
        Search::Found(p) => format!("Terrain candidate at {}, {}, {}.", p.x, p.y, p.z),
        Search::None => "No terrain candidate found in the search radius.".into(),
        Search::Incomplete => {
            "No terrain candidate confirmed; scan incomplete (unavailable cells or budget).".into()
        }
    };
    format!(
        "{name}: requires {depth} water blocks and 3 air blocks. {result}\nAdvisory only; ship occupancy unchecked. Construction unavailable."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_keel_depths_and_rotated_footprints() {
        assert_eq!(
            (0..7).map(depth).collect::<Vec<_>>(),
            vec![
                Some(1),
                Some(2),
                Some(1),
                Some(1),
                Some(1),
                Some(1),
                Some(3)
            ]
        );
        let yard = Pos::default();
        let mut north = Vec::new();
        let mut east = Vec::new();
        assert!(footprint(6, yard, Pos { z: -10, ..yard }, |p| {
            north.push(p);
            true
        }));
        assert!(footprint(6, yard, Pos { x: 10, ..yard }, |p| {
            east.push(p);
            true
        }));
        assert!(north.iter().any(|p| (p.z + 10).abs() > 5));
        assert!(east.iter().any(|p| (p.x - 10).abs() > 5));
        assert!(north.iter().all(|p| p.x.abs() <= 3));
        assert!(east.iter().all(|p| p.z.abs() <= 3));
    }

    #[test]
    fn search_requires_the_whole_hull_and_never_turns_unknown_into_success() {
        let yard = Pos::default();
        assert_eq!(
            search(0, yard, 4096, |p, _, _| Some(
                p.y == 0 && p.x.abs() <= 12 && p.z.abs() <= 12
            )),
            Search::Found(Pos { x: -1, y: 0, z: -1 })
        );
        assert_eq!(
            search(6, yard, 4096, |p, d, _| Some(p.y == 0 && d <= 1)),
            Search::Incomplete
        );
        assert_eq!(search(0, yard, 1, |_, _, _| Some(true)), Search::Incomplete);
        assert_eq!(search(0, yard, 4096, |_, _, _| None), Search::Incomplete);
        assert_eq!(search(0, yard, 24_000, |_, _, _| Some(false)), Search::None);
    }
}
