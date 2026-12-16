//! Loaded solid/fluid placement and waterline support for non-vanilla actors.
use crate::{API, LIVE, boat_physics::HEIGHT, ship::Ship};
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
    for id in api.entities.entities_matching(
        world,
        min,
        max,
        player.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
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

pub(crate) fn parts(ship: &Ship, p: [f64; 3]) -> impl Iterator<Item = CollisionBox> {
    let (sin, cos) = f64::from(ship.yaw).to_radians().sin_cos();
    ship.hull_parts().iter().chain(ship.mast_parts()).map(
        move |&[fore, y, lateral, width, height]| {
            let x = p[0] - fore * sin - lateral * cos;
            let z = p[2] + fore * cos - lateral * sin;
            let half = width / 2.;
            CollisionBox {
                min: [x - half, p[1] + y, z - half],
                max: [x + half, p[1] + y + height, z + half],
            }
        },
    )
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
        .chain(parts(ship, position).take(ship.hull_parts().len()))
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

// Ships use interaction entities. Excluding piston-ignored entities hides every
// ship from the dockyard and from other hulls, including during placement.
pub(crate) const VESSEL_EXCLUSIONS: u32 =
    moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::abi::ENTITY_IS_PLAYER;

/// Include carriers whose built-in or add-on parts can reach this sweep.
pub(crate) fn nearby_vessels(
    world: World<'_>,
    origin: [f64; 3],
    motion: [f64; 3],
    except: i32,
) -> Vec<Vessel> {
    let Some(api) = API.get() else {
        return Vec::new();
    };
    let padding = [20., crate::ship::ADDON_VERTICAL_SPAN, 20.];
    let min = std::array::from_fn(|i| origin[i] + motion[i].min(0.) - padding[i]);
    let max = std::array::from_fn(|i| origin[i] + motion[i].max(0.) + padding[i]);
    let mut vessels = Vec::new();
    for id in api
        .entities
        .entities_matching(world, min, max, except, VESSEL_EXCLUSIONS)
    {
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

pub(crate) fn clamp_against(
    part: CollisionBox,
    blocker: CollisionBox,
    axis: usize,
    delta: f64,
) -> f64 {
    const EPSILON: f64 = 1e-7;
    if delta.abs() < EPSILON {
        return 0.;
    }
    if (0..3)
        .filter(|&i| i != axis)
        .any(|i| part.min[i] >= blocker.max[i] - EPSILON || part.max[i] <= blocker.min[i] + EPSILON)
    {
        return delta;
    }
    if delta > 0. && part.max[axis] <= blocker.min[axis] + EPSILON {
        return delta.min((blocker.min[axis] - part.max[axis]).max(0.));
    }
    if delta < 0. && part.min[axis] >= blocker.max[axis] - EPSILON {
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

pub(crate) fn clear(world: World<'_>, ship: &Ship, p: [f64; 3]) -> Option<bool> {
    let api = API.get()?;
    for bounds in parts(ship, p) {
        let min = bounds.min.map(|value| value + 1e-5);
        let max = bounds.max.map(|value| value - 1e-5);
        if api
            .volumes
            .inspect(world, min, max, 0., ignored(ship))?
            .blocked
        {
            return Some(false);
        }
    }
    Some(true)
}

pub(crate) fn horizontal_shapes(
    world: World<'_>,
    entity: Entity<'_>,
    ship: &Ship,
    current_yaw: f32,
    position: [f64; 3],
    reach: f64,
) -> Option<Vec<CollisionBox>> {
    let mut current = ship.clone();
    current.yaw = current_yaw;
    let mut envelope = immersion_bounds(ship.physical_carrier_width(), position, 0., HEIGHT);
    for part in parts(&current, position).chain(parts(ship, position)) {
        for i in 0..3 {
            envelope.min[i] = envelope.min[i].min(part.min[i]);
            envelope.max[i] = envelope.max[i].max(part.max[i]);
        }
    }
    // Include intermediate turn poses and the drive's possible new heading.
    for axis in [0, 2] {
        envelope.min[axis] -= reach + 0.5;
        envelope.max[axis] += reach + 0.5;
    }
    API.get()?
        .movement_shapes
        .blocks(world, entity, envelope, ignored(ship))
}

pub(crate) fn overlaps_parts(
    ship: &Ship,
    p: [f64; 3],
    terrain: &[CollisionBox],
    vessels: &[Vessel],
) -> bool {
    parts(ship, p).any(|part| {
        terrain
            .iter()
            .chain(vessels.iter().flat_map(|v| &v.boxes))
            .any(|&shape| overlaps(part, shape))
    })
}

/// Sweep each axis along the released square parts, largest component first.
pub(crate) fn horizontal(
    ship: &Ship,
    mut p: [f64; 3],
    motion: [f64; 3],
    terrain: &[CollisionBox],
    vessels: &[Vessel],
) -> [f64; 3] {
    let mut allowed = [0.; 3];
    let axes = if motion[0].abs() >= motion[2].abs() {
        [0, 2]
    } else {
        [2, 0]
    };
    for axis in axes {
        let mut delta = motion[axis];
        for part in parts(ship, p) {
            for blocker in terrain.iter().chain(vessels.iter().flat_map(|v| &v.boxes)) {
                delta = clamp_against(part, *blocker, axis, delta);
            }
            if delta == 0. {
                break;
            }
        }
        allowed[axis] = delta;
        p[axis] += delta;
    }
    allowed
}

pub(crate) fn placement_clear(
    world: World<'_>,
    ship: &Ship,
    p: [f64; 3],
    placer: i32,
) -> Option<bool> {
    let api = API.get()?;
    // ShipItem.java checks the native carrier before spawning the multipart hull.
    let bounds = immersion_bounds(ship.physical_carrier_width(), p, 0.0001, HEIGHT);
    if api
        .volumes
        .inspect(world, bounds.min, bounds.max, 0., &[])?
        .blocked
    {
        return Some(false);
    }
    if nearby_vessels(world, p, [0.; 3], placer)
        .iter()
        .any(|v| v.boxes.iter().any(|part| overlaps(bounds, *part)))
    {
        return Some(false);
    }
    Some(
        api.contacts
            .entities(
                world,
                moddedmc_api::abi::RotatedBox {
                    bounds,
                    yaw_degrees: 0.,
                },
                placer,
            )?
            .is_empty(),
    )
}

// ModEntityTypesImpl.java:69-108 registers an axis-aligned carrier separate
// from the multipart hull. Vanilla Boat's water queries use that carrier.
pub(crate) fn immersion_bounds(width: f64, p: [f64; 3], below: f64, above: f64) -> CollisionBox {
    let half = width * 0.5;
    CollisionBox {
        min: [p[0] - half, p[1] + below, p[2] - half],
        max: [p[0] + half, p[1] + above, p[2] + half],
    }
}

/// The native boat's body contacts fluid inside its contracted carrier box.
pub(crate) fn in_water(world: World<'_>, ship: &Ship, position: [f64; 3]) -> Option<bool> {
    let bounds = immersion_bounds(
        ship.physical_carrier_width(),
        position,
        0.001,
        crate::boat_physics::HEIGHT - 0.001,
    );
    let min = [bounds.min[0] + 0.001, bounds.min[1], bounds.min[2] + 0.001];
    let max = [bounds.max[0] - 0.001, bounds.max[1], bounds.max[2] - 0.001];
    let inspection = API.get()?.volumes.inspect(world, min, max, 0., &[])?;
    Some(inspection.water_volume > 0.)
}

/// After multipart horizontal clipping, the released boat runs its ordinary
/// carrier collision. This stage resolves Y before the horizontal axes.
pub(crate) fn carrier_motion(
    world: World<'_>,
    entity: Entity<'_>,
    ship: &Ship,
    p: [f64; 3],
    motion: [f64; 3],
) -> Option<[f64; 3]> {
    if motion == [0.; 3] {
        return Some(motion);
    }
    let mut body = immersion_bounds(ship.physical_carrier_width(), p, 0., HEIGHT);
    let mut envelope = body;
    for (axis, delta) in motion.into_iter().enumerate() {
        envelope.min[axis] += delta.min(0.);
        envelope.max[axis] += delta.max(0.);
    }
    let terrain = API
        .get()?
        .movement_shapes
        .blocks(world, entity, envelope, ignored(ship))?;
    let axes = if motion[0].abs() >= motion[2].abs() {
        [1, 0, 2]
    } else {
        [1, 2, 0]
    };
    let mut allowed = motion;
    for axis in axes {
        allowed[axis] = terrain.iter().fold(allowed[axis], |delta, &shape| {
            clamp_against(body, shape, axis, delta)
        });
        body.min[axis] += allowed[axis];
        body.max[axis] += allowed[axis];
    }
    Some(allowed)
}
