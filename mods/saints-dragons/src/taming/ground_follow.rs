//! Ground owner following, mounted clearance and safe teleport from 0.9.88.

use moddedmc_api::{
    abi::{ENTITY_ALIVE, ENTITY_IN_WATER, EntityBody, EntityView},
    content::World,
    entities::Entity,
    mob_ai::goal_phase,
};

use crate::{
    ENTITIES, MOB_AI,
    flight::{add, cell, offset},
};

fn width(body: EntityBody) -> f64 {
    body.max[0] - body.min[0]
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    offset(a, b).iter().map(|n| n * n).sum()
}

fn clearance(dragon_width: f64, mount_width: f64) -> f64 {
    (2.0 + std::f64::consts::SQRT_2 * (dragon_width + mount_width) * 0.5).max(4.0)
}

fn mounted_thresholds(start: f64, stop: f64, clearance: f64) -> (f64, f64) {
    let stop = stop.max(clearance + 1.25);
    (start.min(12.0).max(stop + 2.5), stop)
}

fn horizontal(x: f64, z: f64) -> Option<[f64; 2]> {
    let length = x.hypot(z);
    (length * length >= 1e-6).then(|| [x / length, z / length])
}

fn standable(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    body: EntityBody,
    anchor: [f64; 3],
    teleport: bool,
) -> Option<[f64; 3]> {
    let spacing = (width(body) * 0.75).ceil().max(2.0) as i32;
    let offsets = [
        [0, 0],
        [1, 0],
        [-1, 0],
        [0, 1],
        [0, -1],
        [1, 1],
        [1, -1],
        [-1, 1],
        [-1, -1],
        [2, 0],
        [-2, 0],
        [0, 2],
        [0, -2],
    ];
    let origin = cell(anchor);
    for [dx, dz] in offsets.into_iter().take(if teleport { 13 } else { 9 }) {
        for y in ((origin.y - 32)..=(origin.y + 1)).rev() {
            let floor = moddedmc_api::abi::Pos {
                x: origin.x + dx * spacing,
                y: y - 1,
                z: origin.z + dz * spacing,
            };
            if !world.face_sturdy(floor, 1) {
                continue;
            }
            let candidate = [
                f64::from(floor.x) + 0.5,
                f64::from(y),
                f64::from(floor.z) + 0.5,
            ];
            let delta = offset(candidate, view.position);
            if mob.collision_box_clear(candidate, add(body.min, delta), add(body.max, delta))
                == Some(true)
            {
                return Some(candidate);
            }
        }
    }
    None
}

pub(super) fn follow(phase: u32, world: World<'_>, mob: Entity<'_>, owner_id: i32) -> bool {
    if !crate::ai::can_use_ground_navigation(world, mob) {
        return false;
    }
    let (Some(entities), Some(ai), Some(view), Some(body)) =
        (ENTITIES.get(), MOB_AI.get(), mob.view(), mob.body())
    else {
        return false;
    };
    let Some((owner, eye, mut vehicle)) = entities
        .with_entity(world, owner_id, |e| {
            (e.flags() & ENTITY_ALIVE != 0)
                .then(|| (e.view(), e.eye_height().unwrap_or(0.0), e.vehicle()))
        })
        .flatten()
    else {
        return false;
    };
    let Some(owner) = owner else {
        return false;
    };
    let mut anchor = owner;
    let mut mount_width = 0.0;
    let mut mounted = false;
    let mut wet = false;
    // Follow the outer movement anchor, including nested mounts.
    for _ in 0..16 {
        let Some(id) = vehicle else {
            break;
        };
        let Some((Some(v), Some(b), next, flags)) =
            entities.with_entity(world, id, |e| (e.view(), e.body(), e.vehicle(), e.flags()))
        else {
            break;
        };
        if id == mob.id() {
            return false;
        }
        anchor = v;
        mount_width = width(b);
        vehicle = next;
        mounted = true;
        wet = flags & ENTITY_IN_WATER != 0;
    }
    let mut target = owner.position;
    let mut look = add(owner.position, [0.0, eye, 0.0]);
    let flying_species = crate::MOBS
        .get()
        .and_then(|m| m.kind(mob))
        .is_some_and(super::air_follow::supported);
    let (mut start, mut stop, _) =
        super::ground_follow_tuning(crate::eggs::is_juvenile(mob), 0.0, flying_species);
    if mounted {
        let clear = clearance(width(body), mount_width);
        (start, stop) = mounted_thresholds(start, stop, clear);
        let delta = offset(view.position, anchor.position);
        let yaw = f64::from(anchor.yaw).to_radians();
        let [x, z] = horizontal(delta[0], delta[2])
            .or_else(|| horizontal(-anchor.motion[0], -anchor.motion[2]))
            .unwrap_or([yaw.sin(), -yaw.cos()]);
        let preferred = add(anchor.position, [x * clear, 0.0, z * clear]);
        let projection_y = if anchor.on_ground {
            anchor.position[1] + 3.0
        } else {
            anchor.position[1].min(view.position[1] + 12.0)
        };
        target = standable(
            world,
            mob,
            view,
            body,
            [preferred[0], projection_y, preferred[2]],
            false,
        )
        .unwrap_or([preferred[0], view.position[1], preferred[2]]);
        look = [
            anchor.position[0],
            target[1] + ((body.max[1] - body.min[1]) * 0.6).clamp(1.0, 3.0),
            anchor.position[2],
        ];
    }
    let distance = distance_squared(
        view.position,
        if mounted && (anchor.on_ground || wet) {
            anchor.position
        } else {
            target
        },
    );
    match phase {
        goal_phase::CAN_START => distance > start * start,
        goal_phase::CONTINUE => distance > stop * stop,
        goal_phase::START | goal_phase::TICK => {
            let inset = (width(body) * 0.08).clamp(0.05, 0.5);
            let grounded = view.on_ground
                || mob.collision_box_clear(
                    view.position,
                    [body.min[0] + inset, body.min[1] - 0.35, body.min[2] + inset],
                    [body.max[0] - inset, body.min[1] + 0.05, body.max[2] - inset],
                ) == Some(false);
            if distance > 64.0 * 64.0
                && grounded
                && let Some(destination) =
                    standable(world, mob, view, body, add(target, [0.0, 4.0, 0.0]), true)
            {
                mob.set_position(destination);
                ai.stop(mob);
                return false;
            }
            ai.look_at(mob, look);
            if distance <= stop * stop
                || crate::ai::ground_arrived(
                    view.position,
                    target,
                    if mounted { 1.0 } else { stop },
                    mounted,
                )
            {
                ai.stop(mob);
            } else {
                let (_, _, speed) = super::ground_follow_tuning(
                    crate::eggs::is_juvenile(mob),
                    distance,
                    flying_species,
                );
                ai.walk_to(mob, target, speed);
            }
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mounted_follow_expands_hysteresis_for_large_dragons() {
        assert_eq!(
            mounted_thresholds(20.0, 8.0, clearance(1.0, 1.0)),
            (12.0, 8.0)
        );
        let clear = clearance(10.0, 10.0);
        let (start, stop) = mounted_thresholds(10.0, 8.0, clear);
        assert_eq!(stop, clear + 1.25);
        assert_eq!(start, stop + 2.5);
    }
}
