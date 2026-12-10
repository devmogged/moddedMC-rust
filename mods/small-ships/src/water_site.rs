//! Loaded terrain search of Small Ships 2.0.2 WaterSpawnFinder.java.
//! Reject overlapping loaded ships and vanilla boats across the full search.
use crate::{API, LIVE, ship::Ship};
use moddedmc_api::{Pos, abi::UNLOADED_STATE, content::World};
use std::collections::HashMap;

const RADIUS: i32 = 24;
// Bound synchronous host reads per requested hull. A budget exhausted scan
// must never be reported as proof that there is no site.
const COLUMN_BUDGET: usize = 4096;
const SHIP_CLEARANCE: f64 = 0.5;

#[derive(Clone, Copy)]
struct Bounds {
    min: [f64; 3],
    max: [f64; 3],
}

impl Bounds {
    fn valid(self) -> bool {
        (0..3).all(|i| {
            self.min[i].is_finite() && self.max[i].is_finite() && self.min[i] < self.max[i]
        })
    }

    fn overlaps(self, other: Self) -> bool {
        (0..3).all(|i| {
            self.min[i] < other.max[i] + SHIP_CLEARANCE
                && self.max[i] > other.min[i] - SHIP_CLEARANCE
        })
    }
}

fn hull_boxes(parts: &[[f64; 5]], position: [f64; 3], yaw: f64) -> impl Iterator<Item = Bounds> {
    let (sin, cos) = yaw.sin_cos();
    parts
        .iter()
        .map(move |&[fore, vertical, lateral, width, height]| {
            let x = position[0] - fore * sin - lateral * cos;
            let y = position[1] + vertical;
            let z = position[2] + fore * cos - lateral * sin;
            let half = width / 2.;
            Bounds {
                min: [x - half, y, z - half],
                max: [x + half, y + height, z + half],
            }
        })
}

fn site_boxes(parts: &[[f64; 5]], yard: Pos, site: Pos) -> impl Iterator<Item = Bounds> {
    let yaw = (-f64::from(site.x - yard.x)).atan2(f64::from(site.z - yard.z));
    hull_boxes(
        parts,
        [
            f64::from(site.x) + 0.5,
            f64::from(site.y) + 1.,
            f64::from(site.z) + 0.5,
        ],
        yaw,
    )
}

fn known_overlap(parts: &[[f64; 5]], yard: Pos, site: Pos, occupied: &[Bounds]) -> bool {
    site_boxes(parts, yard, site).any(|part| occupied.iter().any(|other| part.overlaps(*other)))
}

fn addon_clear(world: World<'_>, ship: &Ship, yard: Pos, site: Pos) -> bool {
    if ship.geometry.is_none() {
        return true;
    }
    let mut hull = ship.clone();
    hull.yaw = (-f64::from(site.x - yard.x))
        .atan2(f64::from(site.z - yard.z))
        .to_degrees() as f32;
    crate::placement::clear(
        world,
        &hull,
        [
            f64::from(site.x) + 0.5,
            f64::from(site.y) + 1.,
            f64::from(site.z) + 0.5,
        ],
    ) == Some(true)
}

pub(crate) fn vanilla_boat(id: &str) -> bool {
    // The host exposes Pumpkin's bare resource_name, not a namespaced ID.
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    !name.contains(':')
        && (name.ends_with("_boat")
            || name.ends_with("_raft")
            || matches!(name, "boat" | "chest_boat"))
}

fn observed_vessels(world: World<'_>, yard: Pos, except: i32) -> Vec<Bounds> {
    let Some(api) = API.get() else {
        return Vec::new();
    };
    // Cover the 24-block search plus the extents of both hulls.
    let center = [
        f64::from(yard.x) + 0.5,
        f64::from(yard.y) + 0.5,
        f64::from(yard.z) + 0.5,
    ];
    let extent = [48., crate::ship::ADDON_VERTICAL_SPAN + 4., 48.];
    let ids = api.entities.entities_matching(
        world,
        std::array::from_fn(|i| center[i] - extent[i]),
        std::array::from_fn(|i| center[i] + extent[i]),
        except,
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    );
    let mut occupied = Vec::new();
    for id in ids {
        let known = LIVE.lock().unwrap().get(&id).map(|ship| ship.uuid);
        api.entities.with_entity(world, id, |entity| {
            if let Some(uuid) = known
                && api.mobs.uuid(entity) == Some(uuid)
                && let Some(view) = entity.view()
            {
                if let Some(ship) = api
                    .actors
                    .data(entity)
                    .and_then(|bytes| serde_json::from_slice::<Ship>(&bytes).ok())
                    .filter(Ship::valid)
                {
                    occupied.extend(
                        hull_boxes(
                            ship.hull_parts(),
                            view.position,
                            f64::from(view.yaw).to_radians(),
                        )
                        .filter(|b| b.valid()),
                    );
                }
            } else if vanilla_boat(entity.type_id())
                && let Some(body) = entity.body()
            {
                let bounds = Bounds {
                    min: body.min,
                    max: body.max,
                };
                if bounds.valid() {
                    occupied.push(bounds);
                }
            }
        });
    }
    occupied
}

fn depth(parts: &[[f64; 5]]) -> Option<i32> {
    (!parts.is_empty()).then(|| (-parts.iter().map(|p| p[1]).fold(0., f64::min)).ceil() as i32 + 1)
}

fn footprint(parts: &[[f64; 5]], yard: Pos, site: Pos, mut visit: impl FnMut(Pos) -> bool) -> bool {
    // The hull faces away from the yard. Square part AABBs are translated
    // exactly as in Definition.boxAt; a border touch excludes the next cell.
    for part in site_boxes(parts, yard, site) {
        for bx in part.min[0].floor() as i32..=(part.max[0] - 1e-4).floor() as i32 {
            for bz in part.min[2].floor() as i32..=(part.max[2] - 1e-4).floor() as i32 {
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
    parts: &[[f64; 5]],
    yard: Pos,
    budget: usize,
    mut column: impl FnMut(Pos, i32, i32) -> Option<bool>,
    mut blocked: impl FnMut(Pos) -> bool,
) -> Search {
    let Some(depth) = depth(parts) else {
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
                    if fits(site, 1, 1)
                        && footprint(parts, yard, site, |p| fits(p, depth, 3))
                        && !blocked(site)
                    {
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

pub(crate) fn find(world: World<'_>, yard: Pos, ship: &Ship, previous: Option<Pos>) -> Option<Pos> {
    let parts = ship.hull_parts();
    let api = API.get()?;
    let [Some(a), Some(b), Some(c)] = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
        .map(|id| api.content.state(id))
    else {
        return None;
    };
    let air = [a, b, c];
    let occupied = observed_vessels(world, yard, -1);
    let draft = depth(parts)?;
    if let Some(site) = previous
        && water_column(world, site, 1, 1, &air) == Some(true)
        && footprint(parts, yard, site, |p| {
            water_column(world, p, draft, 3, &air) == Some(true)
        })
        && !known_overlap(parts, yard, site, &occupied)
        && addon_clear(world, ship, yard, site)
    {
        return Some(site);
    }
    match search(
        parts,
        yard,
        COLUMN_BUDGET,
        |p, depth, clearance| water_column(world, p, depth, clearance, &air),
        |site| known_overlap(parts, yard, site, &occupied) || !addon_clear(world, ship, yard, site),
    ) {
        Search::Found(site) => Some(site),
        _ => None,
    }
}

pub fn preview(world: World<'_>, yard: Pos, name: &str, ship: &Ship, except: i32) -> String {
    let parts = ship.hull_parts();
    let Some(depth) = depth(parts) else {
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
    let occupied = observed_vessels(world, yard, except);
    let mut rejected = 0;
    let result = search(
        parts,
        yard,
        COLUMN_BUDGET,
        |p, depth, clearance| water_column(world, p, depth, clearance, &[a, b, c]),
        |site| {
            let blocked = known_overlap(parts, yard, site, &occupied);
            rejected += usize::from(blocked);
            blocked || !addon_clear(world, ship, yard, site)
        },
    );
    let result = match result {
        Search::Found(p) => format!("Terrain candidate at {}, {}, {}.", p.x, p.y, p.z),
        Search::None => "No terrain candidate without a known vessel overlap found in the search radius.".into(),
        Search::Incomplete => {
            "No terrain candidate without a known overlap confirmed; terrain scan incomplete (unavailable cells or budget).".into()
        }
    };
    format!(
        "{name}: requires {depth} water blocks and 3 air blocks. {result}\nLoaded vessel overlaps skipped: {rejected}."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dockyard::hull_parts;

    #[test]
    fn released_keel_depths_and_rotated_footprints() {
        assert_eq!(
            (0..7)
                .map(|kind| depth(hull_parts(kind)))
                .collect::<Vec<_>>(),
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
        assert!(footprint(
            hull_parts(6),
            yard,
            Pos { z: -10, ..yard },
            |p| {
                north.push(p);
                true
            }
        ));
        assert!(footprint(hull_parts(6), yard, Pos { x: 10, ..yard }, |p| {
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
            search(
                hull_parts(0),
                yard,
                4096,
                |p, _, _| Some(p.y == 0 && p.x.abs() <= 12 && p.z.abs() <= 12),
                |_| false
            ),
            Search::Found(Pos { x: -1, y: 0, z: -1 })
        );
        assert_eq!(
            search(
                hull_parts(6),
                yard,
                30_000,
                |p, d, _| Some(p.y == 0 && d <= 1),
                |_| false
            ),
            Search::None
        );
        // A water surface with only two air blocks cannot fit even a cog.
        assert_eq!(
            search(
                hull_parts(0),
                yard,
                30_000,
                |p, _, air| Some(p.y == 0 && air <= 2),
                |_| false
            ),
            Search::None
        );
        assert_eq!(
            search(hull_parts(0), yard, 1, |_, _, _| Some(true), |_| false),
            Search::Incomplete
        );
        assert_eq!(
            search(hull_parts(0), yard, 4096, |_, _, _| None, |_| false),
            Search::Incomplete
        );
        assert_eq!(
            search(
                hull_parts(0),
                yard,
                24_000,
                |_, _, _| Some(false),
                |_| false
            ),
            Search::None
        );
    }

    #[test]
    fn observed_hulls_block_by_parts_and_clearance_not_center() {
        let yard = Pos::default();
        let site = Pos { z: 10, ..yard };
        // A galleon's stern extends into the cog's footprint despite widely
        // separated centers. Turning the galleon makes the overlap disappear.
        let long: Vec<_> = hull_boxes(hull_parts(6), [0.5, 1., 19.5], 0.).collect();
        assert!(known_overlap(hull_parts(0), yard, site, &long));
        let rotated: Vec<_> =
            hull_boxes(hull_parts(6), [0.5, 1., 19.5], std::f64::consts::FRAC_PI_2).collect();
        assert!(!known_overlap(hull_parts(0), yard, site, &rotated));
        let unit = Bounds {
            min: [0.; 3],
            max: [1.; 3],
        };
        assert!(unit.overlaps(Bounds {
            min: [1.49, 0., 0.],
            max: [2., 1., 1.]
        }));
        assert!(!unit.overlaps(Bounds {
            min: [1.5, 0., 0.],
            max: [2., 1., 1.]
        }));
        assert!(!unit.overlaps(Bounds {
            min: [0., 1.5, 0.],
            max: [1., 2., 1.]
        }));
        assert!(vanilla_boat("minecraft:oak_chest_boat"));
        assert!(vanilla_boat("minecraft:bamboo_chest_raft"));
        assert!(vanilla_boat("oak_boat"));
        assert!(vanilla_boat("bamboo_raft"));
        assert!(!vanilla_boat("minecraft:interaction"));
        assert!(!vanilla_boat("other:oak_boat"));
    }

    #[test]
    fn search_skips_an_observed_boat_and_continues_in_ring_order() {
        let yard = Pos::default();
        let first = Pos { x: -1, y: 0, z: -1 };
        let boat = Bounds {
            min: [-1., 1., -1.],
            max: [0., 1.5, 0.],
        };
        let mut skipped = 0;
        let result = search(
            hull_parts(0),
            yard,
            30_000,
            |p, _, _| Some(p.y == 0),
            |site| {
                let blocked = known_overlap(hull_parts(0), yard, site, &[boat]);
                skipped += usize::from(blocked);
                blocked
            },
        );
        assert!(known_overlap(hull_parts(0), yard, first, &[boat]));
        assert!(skipped > 0);
        let Search::Found(site) = result else {
            panic!("open water should have another site")
        };
        assert_ne!(site, first);
        assert!(!known_overlap(hull_parts(0), yard, site, &[boat]));
    }
}
