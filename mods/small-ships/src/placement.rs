//! Loaded solid/fluid placement and waterline support for non-vanilla actors.
use crate::{
    API, LIVE,
    ship::{Ship, profile},
};
use moddedmc_api::{Pos, abi::CollisionBox, content::World, entities::Entity};

// Parameter of the first intersection along a finite segment. Collision shapes
// are block-local; callers translate them before clipping.
fn clip_box(from: [f64; 3], to: [f64; 3], bounds: CollisionBox) -> Option<f64> {
    let mut near: f64 = 0.;
    let mut far: f64 = 1.;
    for axis in 0..3 {
        let delta = to[axis] - from[axis];
        if delta.abs() < 1e-12 {
            if from[axis] < bounds.min[axis] || from[axis] > bounds.max[axis] {
                return None;
            }
            continue;
        }
        let a = (bounds.min[axis] - from[axis]) / delta;
        let b = (bounds.max[axis] - from[axis]) / delta;
        near = near.max(a.min(b));
        far = far.min(a.max(b));
        if near > far {
            return None;
        }
    }
    Some(near)
}

/// First solid collider or actual fluid surface on the five-block eye ray.
/// A loaded cell is required for every part of the ray up to the chosen hit.
pub(crate) fn aimed(world: World<'_>, player: Entity<'_>) -> Option<[f64; 3]> {
    let api = API.get()?;
    let view = player.view()?;
    let from = [
        view.position[0],
        view.position[1] + player.eye_height()?,
        view.position[2],
    ];
    let (sin, cos) = f64::from(view.yaw).to_radians().sin_cos();
    let pitch = f64::from(view.pitch).to_radians();
    let direction = [-sin * pitch.cos(), -pitch.sin(), cos * pitch.cos()];
    let to = std::array::from_fn(|i| from[i] + direction[i] * 5.);
    if !from
        .iter()
        .chain(&to)
        .all(|v| v.is_finite() && v.abs() <= 30_000_000.)
    {
        return None;
    }
    let lo: [i32; 3] = std::array::from_fn(|i| from[i].min(to[i]).floor() as i32);
    let hi: [i32; 3] = std::array::from_fn(|i| from[i].max(to[i]).floor() as i32);
    let mut cells = Vec::new();
    for x in lo[0]..=hi[0] {
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                let min = [f64::from(x), f64::from(y), f64::from(z)];
                let max = min.map(|v| v + 1.);
                if let Some(t) = clip_box(from, to, CollisionBox { min, max }) {
                    cells.push((t, Pos { x, y, z }, min));
                }
            }
        }
    }
    cells.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut nearest: Option<f64> = None;
    for (entry, pos, offset) in cells {
        if nearest.is_some_and(|t| entry > t) {
            break;
        }
        for local in world.collision_shape(pos)? {
            let bounds = CollisionBox {
                min: std::array::from_fn(|i| local.min[i] + offset[i]),
                max: std::array::from_fn(|i| local.max[i] + offset[i]),
            };
            if let Some(t) = clip_box(from, to, bounds) {
                nearest = Some(nearest.map_or(t, |best| best.min(t)));
            }
        }
        if let Some(hit) = api.fluids.clip(world, pos, from, to) {
            let t = (0..3)
                .map(|i| (hit[i] - from[i]) * direction[i])
                .sum::<f64>()
                / 5.;
            if (0. ..=1.).contains(&t) {
                nearest = Some(nearest.map_or(t, |best| best.min(t)));
            }
        }
    }
    let t = nearest?;
    let hit = std::array::from_fn(|i| from[i] + direction[i] * 5. * t);
    // ShipItem follows BoatItem: only a pickable entity containing the eye
    // prevents placement. Crossing another entity farther along the ray is
    // not a veto; final hull occupancy is checked separately.
    let player_body = player.body()?;
    let min = std::array::from_fn(|i| player_body.min[i] + (direction[i] * 5.).min(0.) - 1.);
    let max = std::array::from_fn(|i| player_body.max[i] + (direction[i] * 5.).max(0.) + 1.);
    for id in api
        .entities
        .entities_matching(world, min, max, player.id(), 0)
    {
        let blocks = api.entities.with_entity(world, id, |entity| {
            let pickable = entity.is_pickable()?;
            let projectile = entity.is_projectile()?;
            let id = entity.type_id();
            let radius = pick_radius(pickable, projectile, id, || {
                api.tags
                    .contains("entity_type", "minecraft:redirectable_projectile", id)
            });
            let Some(radius) = radius else {
                return Some(false);
            };
            let bounds = entity.body()?;
            Some(contains_eye(from, bounds.min, bounds.max, radius))
        })??;
        if blocks {
            return None;
        }
    }
    Some(hit)
}

// Projectile.getPickRadius returns one for pickable projectiles, while
// ordinary entities use zero. Shulker bullets override tag-based pickability.
fn pick_radius(
    native_pickable: bool,
    projectile: bool,
    id: &str,
    redirectable: impl FnOnce() -> bool,
) -> Option<f64> {
    if !projectile {
        return native_pickable.then_some(0.);
    }
    if id == "minecraft:shulker_bullet" {
        return native_pickable.then_some(1.);
    }
    // AbstractArrow also excludes embedded arrows. Pumpkin does not expose
    // their exact in-ground state to placement yet.
    if matches!(
        id,
        "minecraft:arrow" | "minecraft:spectral_arrow" | "minecraft:trident"
    ) {
        return (native_pickable && redirectable()).then_some(1.);
    }
    redirectable().then_some(1.)
}

fn contains_eye(eye: [f64; 3], min: [f64; 3], max: [f64; 3], radius: f64) -> bool {
    (0..3).all(|i| eye[i] >= min[i] - radius && eye[i] < max[i] + radius)
}

fn body(ship: &Ship, p: [f64; 3], below: f64, above: f64) -> Option<CollisionBox> {
    let pr = profile(ship.kind)?;
    let x = f64::from(pr.width) * 0.5;
    let z = f64::from(pr.length) * 0.5;
    Some(CollisionBox {
        min: [p[0] - x, p[1] + below, p[2] - z],
        max: [p[0] + x, p[1] + above, p[2] + z],
    })
}

fn parts(ship: &Ship, p: [f64; 3]) -> impl Iterator<Item = CollisionBox> {
    let (sin, cos) = f64::from(ship.yaw).to_radians().sin_cos();
    crate::dockyard::hull_parts(ship.kind)
        .iter()
        .chain(crate::damage::mast_parts(ship.kind))
        .map(move |&[fore, y, lateral, width, height]| {
            let x = p[0] - fore * sin - lateral * cos;
            let z = p[2] + fore * cos - lateral * sin;
            let half = width / 2.;
            CollisionBox {
                min: [x - half, p[1] + y, z - half],
                max: [x + half, p[1] + y + height, z + half],
            }
        })
}

pub(crate) struct Vessel {
    pub id: i32,
    pub uuid: Option<[u8; 16]>,
    pub boxes: Vec<CollisionBox>,
}

fn overlaps(a: CollisionBox, b: CollisionBox) -> bool {
    (0..3).all(|i| a.min[i] < b.max[i] - 1e-5 && a.max[i] > b.min[i] + 1e-5)
}

// Ship#getBoardingCandidates searches the carrier and the hull parts, never
// the masts. Expand horizontally and contract vertically as in the release.
pub(crate) fn boarding_boxes(
    ship: &Ship,
    position: [f64; 3],
    carrier: CollisionBox,
) -> Vec<CollisionBox> {
    std::iter::once(carrier)
        .chain(parts(ship, position).take(crate::dockyard::hull_parts(ship.kind).len()))
        .map(|mut bounds| {
            for axis in [0, 2] {
                bounds.min[axis] -= 0.2;
                bounds.max[axis] += 0.2;
            }
            bounds.min[1] += 0.01;
            bounds.max[1] -= 0.01;
            bounds
        })
        .collect()
}

pub(crate) fn intersects_boarding(boxes: &[CollisionBox], body: CollisionBox) -> bool {
    boxes.iter().any(|bounds| overlaps(*bounds, body))
}

pub(crate) fn touches(ship: &Ship, position: [f64; 3], vessel: &Vessel) -> bool {
    parts(ship, position).any(|part| vessel.boxes.iter().any(|other| overlaps(part, *other)))
}

/// Use a complete entity query padded for the largest built-in hull rather
/// than the native carrier's much smaller bounding box.
pub(crate) fn nearby_vessels(
    world: World<'_>,
    origin: [f64; 3],
    motion: [f64; 3],
    except: i32,
) -> Vec<Vessel> {
    let Some(api) = API.get() else {
        return Vec::new();
    };
    let padding = [20., 20., 20.];
    let min = std::array::from_fn(|i| origin[i] + motion[i].min(0.) - padding[i]);
    let max = std::array::from_fn(|i| origin[i] + motion[i].max(0.) + padding[i]);
    let mut vessels = Vec::new();
    for id in api.entities.entities_matching(world, min, max, except, 0) {
        let known = LIVE.lock().unwrap().get(&id).map(|live| live.uuid);
        api.entities.with_entity(world, id, |entity| {
            if let Some(uuid) = known {
                if api.mobs.uuid(entity) != Some(uuid) {
                    return;
                }
                let Some(ship) = api
                    .actors
                    .data(entity)
                    .and_then(|bytes| serde_json::from_slice::<Ship>(&bytes).ok())
                    .filter(Ship::valid)
                else {
                    return;
                };
                let Some(view) = entity.view() else {
                    return;
                };
                vessels.push(Vessel {
                    id,
                    uuid: Some(uuid),
                    boxes: parts(&ship, view.position).collect(),
                });
            } else if crate::water_site::vanilla_boat(entity.type_id())
                && let Some(body) = entity.body()
            {
                vessels.push(Vessel {
                    id,
                    uuid: None,
                    boxes: vec![CollisionBox {
                        min: body.min,
                        max: body.max,
                    }],
                });
            }
        });
    }
    vessels
}

fn clamp_against(part: CollisionBox, blocker: CollisionBox, axis: usize, delta: f64) -> f64 {
    if (0..3)
        .filter(|&i| i != axis)
        .any(|i| part.min[i] >= blocker.max[i] - 1e-5 || part.max[i] <= blocker.min[i] + 1e-5)
    {
        return delta;
    }
    if delta > 0. && part.max[axis] <= blocker.min[axis] + 1e-5 {
        return delta.min((blocker.min[axis] - part.max[axis]).max(0.));
    }
    if delta < 0. && part.min[axis] >= blocker.max[axis] - 1e-5 {
        return delta.max((blocker.max[axis] - part.min[axis]).min(0.));
    }
    delta
}

fn ignored(ship: &Ship) -> &'static [&'static str] {
    if ship.kind == 4 {
        &[
            "minecraft:lily_pad",
            "minecraft:ice",
            "minecraft:frosted_ice",
        ]
    } else {
        &["minecraft:lily_pad"]
    }
}

fn swept_box(mut bounds: CollisionBox, axis: usize, delta: f64) -> CollisionBox {
    if delta >= 0. {
        bounds.max[axis] += delta;
    } else {
        bounds.min[axis] += delta;
    }
    bounds
}

fn clear_parts(
    world: World<'_>,
    ship: &Ship,
    p: [f64; 3],
    sweep: Option<(usize, f64)>,
    ignored: &[&str],
) -> Option<bool> {
    let api = API.get()?;
    for mut bounds in parts(ship, p) {
        // Merely touching a floor or quay is not an overlap.
        for i in 0..3 {
            bounds.min[i] += 1e-5;
            bounds.max[i] -= 1e-5;
        }
        if let Some((axis, delta)) = sweep {
            bounds = swept_box(bounds, axis, delta);
        }
        if api
            .volumes
            .inspect(world, bounds.min, bounds.max, 0., ignored)?
            .blocked
        {
            return Some(false);
        }
    }
    Some(true)
}

pub(crate) fn clear(world: World<'_>, ship: &Ship, p: [f64; 3]) -> Option<bool> {
    clear_parts(world, ship, p, None, ignored(ship))
}

/// Sweep each axis along the released square parts, largest horizontal
/// component first, as vanilla collision resolution does.
pub(crate) fn horizontal(
    world: World<'_>,
    ship: &Ship,
    mut p: [f64; 3],
    motion: [f64; 3],
    vessels: &[Vessel],
) -> Option<[f64; 3]> {
    let mut allowed = [0.; 3];
    let axes = if motion[0].abs() >= motion[2].abs() {
        [0, 2]
    } else {
        [2, 0]
    };
    for axis in axes {
        let delta = motion[axis];
        if delta == 0. {
            continue;
        }
        if clear_parts(world, ship, p, Some((axis, delta)), ignored(ship))? {
            allowed[axis] = delta;
        } else {
            let mut low = 0.;
            let mut high = 1.;
            for _ in 0..8 {
                let middle = (low + high) * 0.5;
                if clear_parts(world, ship, p, Some((axis, delta * middle)), ignored(ship))? {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            allowed[axis] = delta * low;
        }
        for part in parts(ship, p) {
            for blocker in vessels.iter().flat_map(|v| &v.boxes) {
                allowed[axis] = clamp_against(part, *blocker, axis, allowed[axis]);
            }
        }
        p[axis] += allowed[axis];
    }
    Some(allowed)
}

pub(crate) fn placement_clear(
    world: World<'_>,
    ship: &Ship,
    p: [f64; 3],
    placer: i32,
) -> Option<bool> {
    let api = API.get()?;
    let bounds = body(ship, p, 0.0001, 1.5)?;
    if !clear_parts(world, ship, p, None, &[])? {
        return Some(false);
    }
    if nearby_vessels(world, p, [0.; 3], placer)
        .iter()
        .any(|v| touches(ship, p, v))
    {
        return Some(false);
    }
    for bounds in parts(ship, p).chain(std::iter::once(bounds)) {
        if !api
            .contacts
            .entities(
                world,
                moddedmc_api::abi::RotatedBox {
                    bounds,
                    yaw_degrees: 0.,
                },
                placer,
            )?
            .is_empty()
        {
            return Some(false);
        }
    }
    Some(true)
}

fn desired_vertical(y: f64, surface: Option<f64>) -> f64 {
    // Keep the actor's origin near the waterline. Underwater hulls float
    // upwards, while an unsupported dry hull settles under gravity.
    surface.map_or(-0.2, |surface| (surface - y).clamp(-0.2, 0.2))
}

// ModEntityTypesImpl.java:69-108 registers an axis-aligned carrier separate
// from the multipart hull. Vanilla Boat's water queries use that carrier.
fn immersion_bounds(kind: usize, p: [f64; 3], below: f64, above: f64) -> Option<CollisionBox> {
    let half = crate::ship::carrier_width(kind)? * 0.5;
    Some(CollisionBox {
        min: [p[0] - half, p[1] + below, p[2] - half],
        max: [p[0] + half, p[1] + above, p[2] + half],
    })
}

/// The actor rests at the fluid surface, so sample the immersed strip just
/// below the origin rather than requiring its origin block to be water.
/// Water farther below a falling hull must not enable propulsion in midair.
pub(crate) fn in_water(world: World<'_>, ship: &Ship, position: [f64; 3]) -> Option<bool> {
    let bounds = immersion_bounds(ship.kind, position, -0.25, 0.1)?;
    let inspection = API
        .get()?
        .volumes
        .inspect(world, bounds.min, bounds.max, 0., &[])?;
    Some(inspection.water_volume > 1e-6)
}

/// Bounded vertical movement at the actual water surface. Sweep the proposed
/// displacement and settle at the last unobstructed height rather than
/// tunnelling through a quay or freezing a hull over a lowered water level.
pub(crate) fn vertical(world: World<'_>, ship: &Ship, p: [f64; 3]) -> Option<f64> {
    let bounds = immersion_bounds(ship.kind, p, -1.25, 1.5)?;
    let inspection = API
        .get()?
        .volumes
        .inspect(world, bounds.min, bounds.max, 0., &[])?;
    let delta = desired_vertical(p[1], inspection.water_surface);
    if delta.abs() < 1e-5 {
        return Some(0.);
    }
    let at = |t: f64| [p[0], p[1] + delta * t, p[2]];
    if clear(world, ship, at(1.))? {
        return Some(delta);
    }
    let mut lo = 0.;
    let mut hi = 1.;
    for _ in 0..8 {
        let middle = (lo + hi) * 0.5;
        if clear(world, ship, at(middle))? {
            lo = middle;
        } else {
            hi = middle;
        }
    }
    Some(delta * lo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immersion_uses_released_carrier_not_multipart_hull() {
        for (kind, width) in [1., 3.5, 3.5, 1., 3.5, 3.5, 3.5].into_iter().enumerate() {
            let bounds = immersion_bounds(kind, [10., 64., -5.], -0.25, 0.1).unwrap();
            assert_eq!(bounds.max[0] - bounds.min[0], width);
            assert_eq!(bounds.max[2] - bounds.min[2], width);
            assert_eq!(bounds.min[1], 63.75);
            assert_eq!(bounds.max[1], 64.1);
        }
        assert!(immersion_bounds(7, [0.; 3], -0.25, 0.1).is_none());
    }

    #[test]
    fn placement_veto_only_contains_the_eye() {
        let min = [0., 0., 0.];
        let max = [1., 2., 1.];
        assert!(contains_eye([0.5, 1.6, 0.5], min, max, 0.));
        assert!(!contains_eye([0.5, 1.6, 1.], min, max, 0.));
        assert!(!contains_eye([0.5, 1.6, -1.], min, max, 0.));
    }

    #[test]
    fn only_pickable_projectiles_inflate_placement_bounds() {
        assert_eq!(pick_radius(true, false, "minecraft:pig", || true), Some(0.));
        assert_eq!(
            pick_radius(false, true, "minecraft:wind_charge", || true),
            Some(1.)
        );
        assert_eq!(
            pick_radius(true, true, "minecraft:shulker_bullet", || false),
            Some(1.)
        );
        assert_eq!(
            pick_radius(true, true, "minecraft:dragon_fireball", || false),
            None
        );
        assert_eq!(pick_radius(false, true, "minecraft:arrow", || true), None);
        let min = [0., 0., 0.];
        let max = [1., 1., 1.];
        assert!(!contains_eye([1.75, 0.5, 0.5], min, max, 0.));
        assert!(contains_eye([1.75, 0.5, 0.5], min, max, 1.));
        assert!(!contains_eye([2., 0.5, 0.5], min, max, 1.));
    }

    #[test]
    fn placement_clips_partial_blocks_and_immersion_moves_toward_surface() {
        let slab = CollisionBox {
            min: [0., 0., 0.],
            max: [1., 0.5, 1.],
        };
        assert_eq!(clip_box([0.5, 2., 0.5], [0.5, -1., 0.5], slab), Some(0.5));
        assert!(clip_box([-1., 0.75, 0.5], [2., 0.75, 0.5], slab).is_none());
        assert!((desired_vertical(5., Some(5.1)) - 0.1).abs() < 1e-9);
        assert_eq!(desired_vertical(2., Some(5.)), 0.2);
        assert_eq!(desired_vertical(5., None), -0.2);
    }

    #[test]
    fn released_parts_rotate_offsets_but_keep_square_footprints() {
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        let at = [0., 64., 0.];
        let before = parts(&ship, at).next().unwrap();
        ship.yaw = 90.;
        let after = parts(&ship, at).next().unwrap();
        assert!((before.min[2] + 3.5).abs() < 1e-6);
        assert!((after.min[0] - 0.7).abs() < 1e-6);
        assert!((after.max[0] - after.min[0] - 2.8).abs() < 1e-6);
        let swept = swept_box(after, 2, -0.4);
        assert!((swept.min[2] - after.min[2] + 0.4).abs() < 1e-6);
        assert_eq!(swept.max, after.max);
    }

    #[test]
    fn boarding_areas_include_rotated_hull_but_exclude_masts() {
        let ship = Ship::new(0, 0, 90.).unwrap();
        let origin = [0., 64., 0.];
        let carrier = CollisionBox {
            min: [-1.5, 64., -1.5],
            max: [1.5, 65.5, 1.5],
        };
        let boxes = boarding_boxes(&ship, origin, carrier);
        assert_eq!(boxes.len(), 1 + crate::dockyard::hull_parts(0).len());
        let part = parts(&ship, origin).next().unwrap();
        let hull_edge = CollisionBox {
            min: [part.max[0] + 0.05, part.min[1] + 0.02, part.min[2] + 0.1],
            max: [part.max[0] + 0.15, part.max[1] - 0.02, part.max[2] - 0.1],
        };
        assert!(intersects_boarding(&boxes, hull_edge));
        let mast_only = CollisionBox {
            min: [-0.1, 75., -0.1],
            max: [0.1, 76., 0.1],
        };
        assert!(!intersects_boarding(&boxes, mast_only));
    }

    #[test]
    fn foreign_hull_clamps_crossing_motion_but_allows_sliding_and_escape() {
        let part = CollisionBox {
            min: [0., 0., 0.],
            max: [1., 1., 1.],
        };
        let other = CollisionBox {
            min: [1.25, 0., 0.],
            max: [2.25, 1., 1.],
        };
        assert_eq!(clamp_against(part, other, 0, 1.), 0.25);
        assert_eq!(clamp_against(part, other, 0, -1.), -1.);
        assert_eq!(clamp_against(part, other, 2, 1.), 1.);
    }
}
