//! Wild silverbacks charge and pound their chest at players staring at them.
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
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
        let candidate =
            entities
                .entities_in(
                    world,
                    body.min.map(|v| v - 20.),
                    body.max.map(|v| v + 20.),
                    mob.id(),
                )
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
    fn stare_cone_narrows_with_distance_and_uses_pitch() {
        assert!(staring(0., 0., [0.; 3], [0., 0., 20.]));
        assert!(staring(0., 0., [0.; 3], [0.4, 0., 5.]));
        assert!(!staring(0., 0., [0.; 3], [1.1, 0., 20.]));
        assert!(!staring(0., 0., [0.; 3], [0., 0., -5.]));
        assert!(staring(0., -45., [0.; 3], [0., 5., 5.]));
        assert!(!staring(0., 0., [0.; 3], [0., 5., 5.]));
    }
}
