//! 2.0.2 NotorFlightGoal: directional flight in the actual loaded passage.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{EntityView, MobMoveTarget},
    content::{Content, World, WorldExtension},
    entities::Entity,
    mob_ai::{self, Goal, StatefulGoal, StatefulGoals, goal_control},
    mobs, worldgen_lookup,
};

use crate::flight_terrain::{over_fluid_or_void, support_below};

use super::{ID, Point, center, containing, distance_sq, is_idle};

// Scoped direct waypoint; the Host controller callback receives only the native
// navigator's path waypoint, not the vanilla controller's setWantedPosition.
const DIRECT: &str = "alexscaves:notor_direct_flight";

pub(super) fn direct(mob: Entity<'_>) -> Option<MobMoveTarget> {
    let bytes = mob.opaque_data(DIRECT)?;
    let x: &[u8; 24] = bytes.as_slice().try_into().ok()?;
    let position = [
        f64::from_le_bytes(x[..8].try_into().ok()?),
        f64::from_le_bytes(x[8..16].try_into().ok()?),
        f64::from_le_bytes(x[16..].try_into().ok()?),
    ];
    position
        .into_iter()
        .all(f64::is_finite)
        .then_some(MobMoveTarget {
            position,
            speed: 1.,
        })
}

pub(super) fn clear(mob: Entity<'_>) {
    mob.set_opaque_data(DIRECT, &[]);
}

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    worldgen_lookup::require()?;
    for ext in [
        WorldExtension::BlockSolid,
        WorldExtension::FluidId,
        WorldExtension::Surface,
    ] {
        content.require_extension(ext)?;
    }
    Ok(())
}

pub(super) fn register(
    reg: &mut Registry<'_>,
    goals: StatefulGoals,
) -> Result<(), RegistrationError> {
    goals.add::<Flight>(
        reg,
        &Goal {
            kind: ID,
            key: 0x6e6f_746f_725f_666c,
            priority: 3,
            // The released navigation goal uses the ordinary reduced callback cadence.
            controls: goal_control::MOVE | goal_control::REDUCED_TICK,
        },
    )
}

#[derive(Default)]
struct Flight {
    wanted: Option<Point>,
}

fn bumped(mob: Entity<'_>) -> (bool, bool) {
    (
        mob.horizontal_collision() == Some(true),
        mob.vertical_collision() == Some(true),
    )
}

fn forward(yaw: f32, pitch: f32, span: f32, draws: [f32; 2], distance: f64) -> Point {
    let (y_sin, y_cos) = f64::from(yaw.to_radians()).sin_cos();
    let (p_sin, p_cos) = f64::from(pitch.to_radians()).sin_cos();
    let (x_sin, x_cos) = f64::from((draws[0] * (span - span / 2.) * 0.5).to_radians()).sin_cos();
    let (z_sin, z_cos) = f64::from(draws[1].mul_add(span, -span / 2.).to_radians()).sin_cos();
    let [x, y, z] = [-y_sin * p_cos, -p_sin, y_cos * p_cos];
    let [y, z] = [y * x_cos + z * x_sin, z * x_cos - y * x_sin];
    [x * z_cos + z * z_sin, y, z * z_cos - x * z_sin].map(|axis| axis * distance)
}

fn choose(world: World<'_>, mob: Entity<'_>, view: EntityView) -> Option<Point> {
    let (bottom, top) = worldgen_lookup::require().ok()?.height_bounds(world)?;
    let (horizontal, vertical) = bumped(mob);
    let direction = forward(
        view.yaw,
        view.pitch,
        if horizontal || vertical { 360. } else { 40. },
        [mob.combat_random_float()?, mob.combat_random_float()?],
        f64::from(6 + mob.combat_random_int(6)?),
    );
    let target = std::array::from_fn(|i| view.position[i] + direction[i]);
    let column = containing(target);
    // Never create waypoints by looking through a missing chunk. A clamped
    // read handles an actor whose forward vector extends outside build height.
    let mut loaded_column = column;
    loaded_column.y = column.y.clamp(bottom, top - 1);
    world.block_state(loaded_column)?;
    let floor = support_below(world, loaded_column, bottom)?;
    // The release takes the centre of the cell *below* the first solid lookup.
    let ground = f64::from(floor.y) - 0.5;
    let height = if world.can_see_sky(loaded_column) {
        ground + f64::from(4 + mob.combat_random_int(3)?)
    } else {
        let mut ceiling = floor.offset(0, 1, 0);
        while ceiling.y < top && !world.block_solid(ceiling)? {
            ceiling.y += 1;
        }
        ground + (f64::from(ceiling.y) - ground) * f64::from(0.3 + mob.combat_random_float()? * 0.5)
    };
    let clip = world.clip_colliders(
        [
            view.position[0],
            view.position[1] + mob.eye_height()?,
            view.position[2],
        ],
        [target[0], height, target[2]],
    )?;
    let waypoint = clip.location.0;
    if mob.combat_random_int(20)? != 0
        || over_fluid_or_void(world, containing(view.position), bottom)?
    {
        return Some(waypoint);
    }
    let rest = support_below(world, containing(waypoint), bottom)?;
    Some(center(rest.offset(0, -1, 0)))
}

impl Flight {
    fn steer(&self, mob: Entity<'_>) {
        if let Some(to) = self.wanted {
            let encoded = to.map(f64::to_le_bytes);
            mob.set_opaque_data(DIRECT, encoded.as_flattened());
        }
    }
}

impl StatefulGoal for Flight {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(view), Ok(ai), Ok(native)) = (mob.view(), mob_ai::require(), mobs::require())
        else {
            return false;
        };
        if mob.vehicle().is_some()
            || !native.passengers(mob).is_empty()
            || !is_idle(ai, world, mob)
            || view.on_ground && mob.combat_random_int(45) != Some(0)
        {
            return false;
        }
        self.wanted = choose(world, mob, view);
        self.wanted.is_some()
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        self.wanted
            .zip(mob.view())
            .is_some_and(|(to, view)| !view.on_ground && distance_sq(view.position, to) > 5.)
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.steer(mob);
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(to), Some(view)) = (self.wanted, mob.view()) else {
            return;
        };
        let (horizontal, vertical) = bumped(mob);
        if (horizontal || vertical && !view.on_ground || distance_sq(view.position, to) < 3.)
            && let Some(next) = choose(world, mob, view)
        {
            self.wanted = Some(next);
            self.steer(mob);
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.wanted = None;
        clear(mob);
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unobstructed_waypoint_uses_native_yaw_pitch_and_radius() {
        let [x, y, z] = forward(90., 0., 40., [0., 0.5], 8.);
        assert!((x + 8.).abs() < 1e-5 && y.abs() < 1e-5 && z.abs() < 1e-5);
        let [x, y, z] = forward(0., 30., 40., [0., 0.5], 6.);
        assert!(x.abs() < 1e-5 && (y + 3.).abs() < 1e-5 && z > 5.);
    }
}
