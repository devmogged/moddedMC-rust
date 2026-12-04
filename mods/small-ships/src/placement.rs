//! Loaded solid/fluid placement and waterline support for non-vanilla actors.
use crate::{
    API,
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
    let (_, entity) = world.raycast(from, hit, Some(player.id()))?;
    entity.is_none().then_some(hit)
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

pub(crate) fn clear(world: World<'_>, ship: &Ship, p: [f64; 3]) -> Option<bool> {
    let bounds = body(ship, p, 0.0001, 1.5)?;
    let inspection =
        API.get()?
            .volumes
            .inspect(world, bounds.min, bounds.max, f64::from(ship.yaw), &[])?;
    Some(!inspection.blocked)
}

pub(crate) fn placement_clear(
    world: World<'_>,
    ship: &Ship,
    p: [f64; 3],
    placer: i32,
) -> Option<bool> {
    let api = API.get()?;
    let bounds = body(ship, p, 0.0001, 1.5)?;
    if !clear(world, ship, p)? {
        return Some(false);
    }
    Some(
        api.contacts
            .entities(
                world,
                moddedmc_api::abi::RotatedBox {
                    bounds,
                    yaw_degrees: f64::from(ship.yaw),
                },
                placer,
            )?
            .is_empty(),
    )
}

fn desired_vertical(y: f64, surface: Option<f64>) -> f64 {
    // Keep the actor's origin near the waterline. Underwater hulls float
    // upwards, while an unsupported dry hull settles under gravity.
    surface.map_or(-0.2, |surface| (surface - y).clamp(-0.2, 0.2))
}

/// Bounded vertical movement at the actual water surface. Sweep the proposed
/// displacement and settle at the last unobstructed height rather than
/// tunnelling through a quay or freezing a hull over a lowered water level.
pub(crate) fn vertical(world: World<'_>, ship: &Ship, p: [f64; 3]) -> Option<f64> {
    let bounds = body(ship, p, -1.25, 1.5)?;
    let inspection =
        API.get()?
            .volumes
            .inspect(world, bounds.min, bounds.max, f64::from(ship.yaw), &[])?;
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
}
