//! Passive boat physics for custom hulls. The caller owns propulsion and collision response.

use moddedmc_api::abi::{BoatPhysicsStep, BoatPhysicsV1, CollisionBox, Vec3, WorldRef};
use pumpkin_core::world::World;
use pumpkin_data::{Block, fluid::Fluid};
use pumpkin_util::math::{boundingbox::BoundingBox, position::BlockPos, vector3::Vector3};

pub static BOAT_PHYSICS: BoatPhysicsV1 = BoatPhysicsV1 {
    size: size_of::<BoatPhysicsV1>(),
    step,
};

const EPSILON: f64 = 0.001;
const AIR_DRAG: f64 = 0.9f32 as f64;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Medium {
    Air,
    Ground(f32),
    Surface(f64),
    Source,
    Flowing,
}

impl Medium {
    const fn water(self) -> bool {
        matches!(self, Self::Surface(_) | Self::Source | Self::Flowing)
    }

    fn apply(self, velocity: [f64; 3], height: f64) -> [f64; 3] {
        let (drag, gravity, buoyancy) = match self {
            Self::Air => (AIR_DRAG, -0.04, 0.),
            Self::Ground(friction) => (f64::from(friction), -0.04, 0.),
            Self::Surface(depth) => (AIR_DRAG, -0.04, depth / height),
            Self::Source => (f64::from(0.45f32), -0.04, f64::from(0.01f32)),
            Self::Flowing => (AIR_DRAG, -0.0007, 0.),
        };
        let vertical = velocity[1] + gravity;
        [
            velocity[0] * drag,
            if buoyancy > 0. {
                (vertical + buoyancy * (0.04 / 0.65)) * 0.75
            } else {
                vertical
            },
            velocity[2] * drag,
        ]
    }
}

unsafe extern "C" fn step(
    raw: WorldRef,
    body: CollisionBox,
    Vec3(velocity): Vec3,
    was_airborne: bool,
    Vec3(eye): Vec3,
    out: *mut BoatPhysicsStep,
) -> bool {
    // SAFETY: the world and output are borrowed for the call.
    let (Some(world), Some(out)) = (unsafe { crate::content::world(raw) }, unsafe {
        out.as_mut()
    }) else {
        return false;
    };
    if !valid_body(body, eye) || velocity.iter().any(|v| !(-64. ..=64.).contains(v)) {
        return false;
    }
    let Some(result) = step_loaded(world, body, velocity, was_airborne, eye) else {
        return false;
    };
    *out = result;
    true
}

fn valid_body(body: CollisionBox, eye: [f64; 3]) -> bool {
    (0..3).all(|axis| {
        let min = body.min[axis];
        let max = body.max[axis];
        (-30_000_000. ..=30_000_000.).contains(&min)
            && (-30_000_000. ..=30_000_000.).contains(&max)
            && (EPSILON..=16.).contains(&(max - min))
            && (min..=max).contains(&eye[axis])
    })
}

fn step_loaded(
    world: &World,
    body: CollisionBox,
    velocity: [f64; 3],
    was_airborne: bool,
    eye: [f64; 3],
) -> Option<BoatPhysicsStep> {
    let height = body.max[1] - body.min[1];
    let fluid = |pos| water(world, pos);
    let plane = |y| water_plane(body, y, fluid);
    let top = body.max[1] + EPSILON;
    let medium = if let Some(medium) = submerged(plane(top)?, top) {
        medium
    } else if let Some(surface) = bottom_surface(body.min[1], plane).ok()? {
        Medium::Surface(surface - body.min[1])
    } else {
        ground_friction(world, body)
            .ok()?
            .map_or(Medium::Air, Medium::Ground)
    };
    let (motion, entry) = if was_airborne && medium.water() {
        let surface = water_above(body, velocity[1], fluid)?;
        (
            [velocity[0], 0., velocity[2]],
            surface - body.max[1] + 0.101,
        )
    } else {
        (medium.apply(velocity, height), 0.)
    };
    let [x, y, z] = eye;
    let eye_submerged = medium.water()
        && fluid(BlockPos::floored_v(Vector3::new(x, y, z)))
            .ok()?
            .is_some_and(|(height, _)| height > y);
    Some(BoatPhysicsStep {
        motion: Vec3(motion),
        entry,
        airborne: medium == Medium::Air,
        eye_submerged,
    })
}

#[derive(Debug, PartialEq, Eq)]
struct Unloaded;

fn water(world: &World, pos: BlockPos) -> Result<Option<(f64, bool)>, Unloaded> {
    if pos.0.y < world.get_bottom_y() || pos.0.y > world.get_top_y() {
        return Ok(None);
    }
    let (fluid, state) =
        Fluid::fluid_state_of(world.get_block_state_id_if_loaded(&pos).ok_or(Unloaded)?);
    if state.is_empty || !fluid.matches_type(&Fluid::WATER) {
        return Ok(None);
    }
    let height = world.get_fluid_height(&pos, fluid, &state);
    Ok(Some((
        f64::from(pos.0.y) + f64::from(height),
        state.is_source,
    )))
}

// Flowing water takes precedence when both kinds overlap the carrier's top.
fn submerged(plane: (f64, f64), top: f64) -> Option<Medium> {
    if plane.1 > top {
        Some(Medium::Flowing)
    } else if plane.0 > top {
        Some(Medium::Source)
    } else {
        None
    }
}

fn water_plane(
    body: CollisionBox,
    y: f64,
    read: impl Fn(BlockPos) -> Result<Option<(f64, bool)>, Unloaded>,
) -> Option<(f64, f64)> {
    let mut result = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for x in (body.min[0].floor() as i32)..(body.max[0].ceil() as i32) {
        for z in (body.min[2].floor() as i32)..(body.max[2].ceil() as i32) {
            if let Some((surface, still)) = read(BlockPos::new(x, y.floor() as i32, z)).ok()? {
                if still {
                    result.0 = result.0.max(surface);
                } else {
                    result.1 = result.1.max(surface);
                }
            }
        }
    }
    Some(result)
}

fn bottom_surface(
    bottom: f64,
    plane: impl Fn(f64) -> Option<(f64, f64)>,
) -> Result<Option<f64>, Unloaded> {
    let mut surface = f64::NEG_INFINITY;
    for y in (bottom.floor() as i32)..((bottom + EPSILON).ceil() as i32) {
        let (source, flow) = plane(f64::from(y)).ok_or(Unloaded)?;
        surface = surface.max(source).max(flow);
    }
    Ok((surface > bottom).then_some(surface))
}

fn water_above(
    body: CollisionBox,
    last_y: f64,
    read: impl Fn(BlockPos) -> Result<Option<(f64, bool)>, Unloaded>,
) -> Option<f64> {
    let top = body.max[1];
    let end = (top - last_y).ceil() as i32;
    for y in (top.floor() as i32)..end {
        let (source, flow) = water_plane(body, f64::from(y), &read)?;
        let surface = source.max(flow);
        if surface < f64::from(y + 1) {
            return Some(surface.max(f64::from(y)));
        }
    }
    Some(f64::from(end + 1))
}

fn ground_friction(world: &World, body: CollisionBox) -> Result<Option<f32>, Unloaded> {
    let [x0, y, z0] = body.min;
    let [x1, _, z1] = body.max;
    let bounds = BoundingBox {
        min: Vector3::new(x0, y - EPSILON, z0),
        max: Vector3::new(x1, y, z1),
    };
    let lo = [x0, y - EPSILON, z0].map(|v| v.floor() as i32 - 1);
    let hi = [x1, y, z1].map(|v| v.ceil() as i32);
    let mut total = 0.;
    let mut count = 0u16;
    for x in lo[0]..=hi[0] {
        for z in lo[2]..=hi[2] {
            let edges = u8::from(x == lo[0] || x == hi[0]) + u8::from(z == lo[2] || z == hi[2]);
            if edges == 2 {
                continue;
            }
            let bottom = (lo[1] + i32::from(edges)).max(world.get_bottom_y());
            let top = (hi[1] - i32::from(edges)).min(world.get_top_y());
            for y in bottom..=top {
                let pos = BlockPos::new(x, y, z);
                let state = world.get_block_state_if_loaded(&pos).ok_or(Unloaded)?;
                let block = Block::from_state_id(state.id);
                if block != &Block::LILY_PAD
                    && state
                        .get_block_collision_shapes_at(&pos)
                        .any(|shape| bounds.intersects(&shape.at_pos(pos)))
                {
                    total += block.slipperiness;
                    count += 1;
                }
            }
        }
    }
    Ok((count != 0).then(|| total / f32::from(count)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_contact_distinguishes_flowing_and_source_columns() -> Result<(), &'static str> {
        let body = CollisionBox {
            min: [-1.75, 20.5, -1.75],
            max: [1.75, 21.75, 1.75],
        };
        let plane = water_plane(body, 21.751, |pos| {
            Ok(if pos.0.x == -1 {
                Some((21.82, true))
            } else {
                Some((21.74, false))
            })
        })
        .ok_or("fixture water plane must be loaded")?;
        assert_eq!(submerged(plane, 21.751), Some(Medium::Source));
        assert_eq!(submerged(plane, 21.73), Some(Medium::Flowing));
        assert_eq!(submerged(plane, 21.82), None);
        assert_eq!(bottom_surface(20.5, |_| Some((20.5, 20.45))), Ok(None));
        assert_eq!(
            bottom_surface(20.5, |_| Some((20.6, 20.68))),
            Ok(Some(20.68))
        );
        assert_eq!(water_plane(body, 21.751, |_| Err(Unloaded)), None);
        Ok(())
    }

    #[test]
    fn boat_uses_medium_specific_friction_gravity_and_buoyancy() {
        let start = [0.3, 0., -0.2];
        let height = 1.25;
        let ice = Medium::Ground(0.98).apply(start, height);
        let stone = Medium::Ground(0.6).apply(start, height);
        assert!(ice[0] > stone[0]);
        assert_eq!(ice[1], -0.04);
        assert!(Medium::Surface(1.).apply(start, height)[1] > 0.);
        assert!(Medium::Surface(0.1).apply(start, height)[1] < 0.);
        assert_eq!(Medium::Flowing.apply(start, height)[1], -0.0007);
        assert!(Medium::Source.apply(start, height)[0] < Medium::Flowing.apply(start, height)[0]);
    }
}
