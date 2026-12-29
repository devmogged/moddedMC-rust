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

// java.util.UUID.hashCode folds all four signed big-endian words by XOR.
fn uuid_heading(uuid: [u8; 16]) -> [f64; 2] {
    let (words, _) = uuid.as_chunks::<4>();
    let hash = words
        .iter()
        .copied()
        .map(i32::from_be_bytes)
        .fold(0, std::ops::BitXor::bitxor);
    let angle = f64::from(hash.rem_euclid(360)).to_radians();
    [angle.cos(), angle.sin()]
}

// DragonOwnerFollowTarget.groundTarget: away from the mount, then opposite
// horizontal movement, then opposite actual look, then the dragon's UUID.
fn mounted_direction(
    relative: [f64; 2],
    motion: [f64; 2],
    yaw: f32,
    pitch: f32,
    uuid: impl FnOnce() -> Option<[u8; 16]>,
) -> Option<[f64; 2]> {
    if !relative.iter().all(|n| n.is_finite()) {
        return None;
    }
    if let Some(direction) = horizontal(relative[0], relative[1]) {
        return Some(direction);
    }
    if !motion.iter().all(|n| n.is_finite()) {
        return None;
    }
    if let Some(direction) = horizontal(-motion[0], -motion[1]) {
        return Some(direction);
    }
    if !yaw.is_finite() || !pitch.is_finite() {
        return None;
    }
    let yaw = f64::from(yaw).to_radians();
    let projected = f64::from(pitch).to_radians().cos();
    horizontal(yaw.sin() * projected, -yaw.cos() * projected).or_else(|| uuid().map(uuid_heading))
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
        let Some([x, z]) = mounted_direction(
            [delta[0], delta[2]],
            [anchor.motion[0], anchor.motion[2]],
            anchor.yaw,
            anchor.pitch,
            || crate::MOBS.get().and_then(|mobs| mobs.uuid(mob)),
        ) else {
            return false;
        };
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

    fn assert_direction(actual: Option<[f64; 2]>, expected: [f64; 2]) {
        let actual = actual.expect("direction");
        for i in 0..2 {
            assert!((actual[i] - expected[i]).abs() < 1e-12);
        }
    }

    #[test]
    fn mounted_direction_preserves_position_motion_and_look_priority() {
        let unused_uuid = || panic!("nondegenerate direction must not query a UUID");
        assert_direction(
            mounted_direction([3.0, 4.0], [-1.0, 0.0], 90.0, 90.0, unused_uuid),
            [0.6, 0.8],
        );
        assert_direction(
            mounted_direction([0.0001, 0.0], [-3.0, 4.0], 90.0, 90.0, unused_uuid),
            [0.6, -0.8],
        );
        for pitch in [0.0, 60.0, -60.0, 89.9, -89.9] {
            assert_direction(
                mounted_direction([0.0; 2], [0.0; 2], 90.0, pitch, unused_uuid),
                [1.0, 0.0],
            );
        }
        assert_direction(
            mounted_direction([0.0; 2], [0.0; 2], 0.0, 0.0, unused_uuid),
            [0.0, -1.0],
        );
    }

    #[test]
    fn degenerate_look_uses_the_signed_uuid_angle_independent_of_mount_yaw() {
        let mut negative = [0; 16];
        negative[..4].copy_from_slice(&i32::MIN.to_be_bytes());
        let angle = 232.0_f64.to_radians();
        for pitch in [90.0, -90.0, 89.95, -89.95] {
            for yaw in [0.0, 90.0, 180.0, -90.0] {
                assert_direction(
                    mounted_direction([0.0; 2], [0.0; 2], yaw, pitch, || Some(negative)),
                    [angle.cos(), angle.sin()],
                );
            }
        }

        let mut minus_one = [0; 16];
        minus_one[..4].copy_from_slice(&(-1_i32).to_be_bytes());
        let angle = 359.0_f64.to_radians();
        assert_direction(Some(uuid_heading(minus_one)), [angle.cos(), angle.sin()]);

        let bytes = [
            0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xff, 0xfe, 0xdc, 0xba, 0x98, 0x76, 0x54,
            0x32, 0x10,
        ];
        let angle = 15.0_f64.to_radians();
        assert_direction(Some(uuid_heading(bytes)), [angle.cos(), angle.sin()]);
    }

    #[test]
    fn degenerate_or_invalid_direction_fails_closed_if_required_input_is_unavailable() {
        assert_eq!(
            mounted_direction([0.0; 2], [0.0; 2], 15.0, -90.0, || None),
            None
        );
        let unused_uuid = || panic!("invalid direction must not query a UUID");
        for (relative, motion, yaw, pitch) in [
            ([f64::NAN, 0.0], [0.0; 2], 0.0, 0.0),
            ([0.0; 2], [f64::INFINITY, 0.0], 0.0, 0.0),
            ([0.0; 2], [0.0; 2], f32::NAN, 0.0),
            ([0.0; 2], [0.0; 2], 0.0, f32::INFINITY),
        ] {
            assert_eq!(
                mounted_direction(relative, motion, yaw, pitch, unused_uuid),
                None
            );
        }
    }
}
