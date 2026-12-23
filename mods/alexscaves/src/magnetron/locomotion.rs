use moddedmc_api::{
    abi::{ENTITY_AGGRESSIVE, ENTITY_ALIVE, EntityChange, MobNavigator, SET_MOTION, SET_YAW},
    content::World,
    entities::Entity,
    mob_ai::{self, StatefulGoal},
    mobs::{self, MobMoveTarget},
};

use super::SAVED;

const DESTINATION_DEPTH: f64 = 6.;
const HOVER_DEPTH: f64 = 7.;
const RESTING_FOOT: f64 = -3.;

#[derive(Default)]
pub(super) struct Hover {
    flying: bool,
}

impl StatefulGoal for Hover {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        mob.opaque_data(SAVED).is_some() && mob.flags() & ENTITY_ALIVE != 0
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        mob.flags() & ENTITY_ALIVE != 0
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if self.flying {
            if let Ok(ai) = mob_ai::require() {
                ai.set_navigator(mob, MobNavigator::Ground);
            }
            if let Ok(native) = mobs::require() {
                native.set_no_gravity(mob, false);
            }
            self.flying = false;
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(view), Some(body), Ok(native), Ok(ai)) =
            (mob.view(), mob.body(), mobs::require(), mob_ai::require())
        else {
            return;
        };
        if !self.flying {
            // A new selector instance also reruns this after a cold mob load.
            if !ai.set_navigator(mob, MobNavigator::Flying) {
                return;
            }
            self.flying = true;
        }
        native.set_no_gravity(mob, true);

        let pos = view.position;
        let from = [pos[0], body.max[1], pos[2]];
        let floor = ground_below(world, from, HOVER_DEPTH + body.max[1] - body.min[1]);
        let floor = floor
            .filter(|floor| length(delta([pos[0], body.min[1], pos[2]], *floor)) < HOVER_DEPTH);
        let motion = if let Some(floor) = floor {
            let mut toward = delta(
                [pos[0], body.min[1], pos[2]],
                [floor[0], floor[1] - RESTING_FOOT, floor[2]],
            );
            let length = length(toward);
            if length > 1. {
                toward = toward.map(|n| n / length);
            }
            let vertical = view.motion[1] * f64::from(0.7_f32) + toward[1] * 0.25;
            if mob.flags() & ENTITY_AGGRESSIVE != 0 {
                [0., vertical, 0.]
            } else {
                [view.motion[0] * 0.98, vertical, view.motion[2] * 0.98]
            }
        } else {
            // Formed gravity is explicit, even without a path or nearby floor.
            [view.motion[0], view.motion[1] - 0.08, view.motion[2]]
        };
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion,
            ..EntityChange::default()
        });
    }
}

fn delta(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| to[i] - from[i])
}

fn length(v: [f64; 3]) -> f64 {
    v.into_iter().map(|n| n * n).sum::<f64>().sqrt()
}

fn ground_below(world: World<'_>, from: [f64; 3], reach: f64) -> Option<[f64; 3]> {
    let start = moddedmc_api::Pos::from_coords(from);
    let bottom = world.min_y()?;
    let stop = ((from[1] - reach).floor() as i32).max(bottom.saturating_add(1));
    for y in (stop..=start.y).rev() {
        let boxes = world.collision_shape(moddedmc_api::Pos { y, ..start })?;
        if boxes.is_empty() {
            continue;
        }
        // The release chooses the point on the shape nearest to
        // (x % 1, 1, z % 1) before returning its height at the block centre.
        let query = [from[0].fract(), 1., from[2].fract()];
        let closest = boxes
            .iter()
            .map(|shape| std::array::from_fn(|i| query[i].clamp(shape.min[i], shape.max[i])))
            .min_by(|a, b| length(delta(query, *a)).total_cmp(&length(delta(query, *b))))?;
        return Some([
            f64::from(start.x) + 0.5,
            f64::from(y) + f64::from(closest[1] as f32),
            f64::from(start.z) + 0.5,
        ]);
    }
    None
}

pub(super) fn valid_destination(world: World<'_>, own: [f64; 3], target: [f64; 3]) -> bool {
    let at = moddedmc_api::Pos::from_coords(target);
    let column = [
        f64::from(at.x) + 0.5,
        f64::from(own[1] as i32) + 0.5,
        f64::from(at.z) + 0.5,
    ];
    ground_below(world, column, DESTINATION_DEPTH)
        .is_some_and(|floor| column[1] - floor[1] < DESTINATION_DEPTH)
}

fn turn(current: f32, wanted: f32) -> f32 {
    current + ((wanted - current + 180.).rem_euclid(360.) - 180.).clamp(-15., 15.)
}

pub(crate) fn move_control(
    world: World<'_>,
    mob: Entity<'_>,
    wanted: Option<MobMoveTarget>,
) -> bool {
    if mob.opaque_data(SAVED).is_none() {
        return false;
    }
    let (Ok(steering), Some(view), Some(body)) =
        (mob_ai::require_steering(), mob.view(), mob.body())
    else {
        return false;
    };
    let Some(wanted) = wanted.filter(|wanted| {
        mob.flags() & ENTITY_AGGRESSIVE == 0
            && valid_destination(world, view.position, wanted.position)
    }) else {
        steering.set_speed(mob, 0.);
        return true;
    };
    let [dx, dy, dz] = delta(view.position, wanted.position);
    let horizontal_squared = dx * dx + dz * dz;
    if horizontal_squared < f64::from(0.01_f32) {
        steering.set_speed(mob, 0.);
        return true;
    }
    if horizontal_squared > body.max[0] - body.min[0] {
        mob.change(&EntityChange {
            mask: SET_YAW,
            yaw: turn(view.yaw, (dz.atan2(dx).to_degrees() as f32) - 90.),
            ..EntityChange::default()
        });
    }
    if let Some(speed) = mob.attribute_value("minecraft:movement_speed") {
        steering.set_speed(mob, (wanted.speed * speed) as f32 * 3.);
    }
    let horizontal = horizontal_squared.sqrt();
    if dy.abs() > f64::from(0.000_01_f32) || horizontal.abs() > f64::from(0.000_01_f32) {
        mob.set_pitch(turn(
            view.pitch,
            -(dy.atan2(horizontal).to_degrees() as f32),
        ));
    }
    true
}
