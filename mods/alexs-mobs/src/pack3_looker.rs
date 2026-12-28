//! Wild silverbacks charge and pound their chest at players staring at them.
use moddedmc_api::{
    content::World,
    entities::{self, ENTITY_NON_LIVING, Entity},
    mob_ai::{self, goal_phase},
    mobs,
};

pub const CHARGE: u64 = 3013;
const DELAY: &str = "alexsmobs:gorilla_looker_delay";
const STARER: &str = "alexsmobs:gorilla_looker_starer";
const POUND: &str = "alexsmobs:gorilla_pound_start";
const COOLDOWN: &str = "alexsmobs:gorilla_pound_cooldown";

fn read_time(mob: Entity<'_>, key: &str) -> Option<i64> {
    mob.opaque_data(key)
        .and_then(|v| v.try_into().ok())
        .map(i64::from_le_bytes)
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

fn staring(yaw: f32, pitch: f32, from: [f64; 3], to: [f64; 3]) -> bool {
    let (yaw, pitch) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    let forward = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    let length = distance(from, to).sqrt();
    length > 0.
        && (0..3)
            .map(|i| forward[i] * (to[i] - from[i]) / length)
            .sum::<f64>()
            > 1. - 0.025 / length
}

fn pounding(mob: Entity<'_>, now: i64) -> Option<i64> {
    read_time(mob, POUND)
        .and_then(|start| now.checked_sub(start))
        .filter(|tick| (0..40).contains(tick))
}

pub fn pose(world: World<'_>, mob: Entity<'_>) -> bool {
    world
        .game_time()
        .is_some_and(|now| pounding(mob, now).is_some())
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let Some(now) = world.game_time() else { return };
    if pounding(mob, now).is_none()
        && read_time(mob, COOLDOWN).is_none_or(|until| now >= until)
        && super::pack3::silverback(mob)
        && !super::pack3::ordered_sit(mob)
        && !super::pack3::has_meal(mob)
        && !super::pack3::gorilla_attacking(mob, now)
        && mob
            .opaque_data(STARER)
            .is_none_or(|bytes| bytes.len() != 16)
        && super::random(800) == 0
    {
        mob.set_opaque_data(POUND, &now.to_le_bytes());
    }
}

fn looker_candidates(
    min: [f64; 3],
    max: [f64; 3],
    query: impl FnOnce([f64; 3], [f64; 3], u32) -> Vec<i32>,
) -> Vec<i32> {
    if (0..3).any(|axis| !min[axis].is_finite() || !max[axis].is_finite() || min[axis] > max[axis])
    {
        return Vec::new();
    }
    let min = min.map(|value| value - 20.);
    let max = max.map(|value| value + 20.);
    if min.into_iter().chain(max).any(|value| !value.is_finite()) {
        return Vec::new();
    }
    // The original queries Player.class; all native players are living.
    query(min, max, ENTITY_NON_LIVING)
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(entities), Ok(mobs), Some(now), Some(view), Some(body)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        world.game_time(),
        mob.view(),
        mob.body(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_opaque_data(STARER, &[]);
        mob.set_opaque_data(DELAY, &(300 + super::random(200) as i64).to_le_bytes());
        ai.stop(mob);
        return false;
    }
    if phase == goal_phase::CAN_START {
        if !super::pack3::silverback(mob) || super::pack3::owner(mob).is_some() {
            return false;
        }
        let delay = read_time(mob, DELAY).unwrap_or(0);
        if delay > 0 {
            mob.set_opaque_data(DELAY, &(delay - 1).to_le_bytes());
            return false;
        }
        mob.set_opaque_data(DELAY, &(100 + super::random(200) as i64).to_le_bytes());
        let Some(eye_height) = mob.eye_height() else {
            return false;
        };
        let mut eyes = view.position;
        eyes[1] += eye_height;
        let candidates = looker_candidates(body.min, body.max, |min, max, exclude| {
            entities.entities_matching(world, min, max, mob.id(), exclude)
        });
        let candidate =
            candidates
                .into_iter()
                .filter_map(|id| {
                    entities
                        .with_entity(world, id, |player| {
                            if player.registry_id() != "minecraft:player"
                                || mobs.game_mode(player) == Some(3)
                            {
                                return None;
                            }
                            let p = player.view()?;
                            let mut from = p.position;
                            from[1] += player.eye_height()?;
                            if !staring(p.yaw, p.pitch, from, eyes)
                                || !world.raycast(from, eyes, Some(id)).is_some_and(
                                    |(block, hit)| block.is_none() || hit == Some(mob.id()),
                                )
                            {
                                return None;
                            }
                            Some((mobs.uuid(player)?, distance(view.position, p.position)))
                        })
                        .flatten()
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
        return candidate.is_some_and(|(uuid, _)| mob.set_opaque_data(STARER, &uuid));
    }
    let Some(uuid) = mob
        .opaque_data(STARER)
        .and_then(|b| <[u8; 16]>::try_from(b).ok())
    else {
        return false;
    };
    let Some(id) = mobs.by_uuid(world, &uuid) else {
        return false;
    };
    let Some((position, width)) = entities
        .with_entity(world, id, |player| {
            if mobs.uuid(player) != Some(uuid) {
                return None;
            }
            let body = player.body()?;
            Some((player.view()?.position, body.max[0] - body.min[0]))
        })
        .flatten()
    else {
        return false;
    };
    if phase != goal_phase::TICK {
        return true;
    }
    super::pack3::clear_gorilla_sit(mob);
    mob.set_opaque_data(COOLDOWN, &now.saturating_add(50).to_le_bytes());
    if distance(view.position, position) > (1. + width + body.max[0] - body.min[0]).powi(2) {
        ai.walk_to(mob, position, 1.6);
    } else {
        ai.stop(mob);
        ai.look_at(mob, position);
        match pounding(mob, now) {
            Some(tick) if tick >= 10 => {
                mob.set_opaque_data(STARER, &[]);
            }
            None if !super::pack3::gorilla_attacking(mob, now) && !super::pack3::has_meal(mob) => {
                mob.set_opaque_data(POUND, &now.to_le_bytes());
            }
            _ => {}
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looker_census_keeps_the_existing_body_envelope_and_late_candidates() {
        let candidates = looker_candidates([-4., 12., 6.], [-2., 15., 8.], |min, max, exclude| {
            assert_eq!(min, [-24., -8., -14.]);
            assert_eq!(max, [18., 35., 28.]);
            assert_eq!(exclude, ENTITY_NON_LIVING);
            (0..300).collect()
        });
        assert_eq!(candidates.len(), 300);
        assert_eq!(candidates[299], 299);
    }

    #[test]
    fn looker_census_refuses_invalid_body_without_querying() {
        for (min, max) in [
            ([f64::NAN, 0., 0.], [1., 1., 1.]),
            ([0., 0., 0.], [1., f64::INFINITY, 1.]),
            ([2., 0., 0.], [1., 1., 1.]),
        ] {
            assert!(looker_candidates(min, max, |_, _, _| panic!("invalid bounds")).is_empty());
        }
    }
}
