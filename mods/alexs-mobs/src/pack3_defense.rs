//! Owner combat history, with separate selector priorities for defense and assistance.
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
    mob_ai::{self, goal_phase},
    mobs,
};

pub const DEFEND: u64 = 3007;
pub const ASSIST: u64 = 3008;

fn fresh(now: i64, hit: i64, consumed: i64) -> bool {
    hit > consumed && (0..=100).contains(&now.saturating_sub(hit))
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(entities), Ok(ai), Some(now), Some(owner)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        world.game_time(),
        super::pack3::owner(mob),
    ) else {
        return false;
    };
    let (pending, consumed, active) = if key == DEFEND {
        (
            "alexsmobs:owner_defend_pending",
            "alexsmobs:owner_defend_seen",
            "alexsmobs:owner_defend_active",
        )
    } else {
        (
            "alexsmobs:owner_assist_pending",
            "alexsmobs:owner_assist_seen",
            "alexsmobs:owner_assist_active",
        )
    };
    let read = |name| {
        mob.opaque_data(name)
            .and_then(|b| <[u8; 28]>::try_from(b).ok())
    };
    let sitting = super::pack3::ordered_sit(mob);
    let acceptable = |target: Entity<'_>| {
        target.id() != mob.id()
            && target.is_attackable() == Some(true)
            && !matches!(mobs.game_mode(target), Some(1 | 3))
            && mobs.uuid(target) != Some(owner)
            && mobs.pet_owner(target) != Some(owner)
            && super::pack3::owner(target) != Some(owner)
            && !mobs.allied(mob, target)
            && !mobs.by_uuid(world, &owner).is_some_and(|id| {
                entities
                    .with_entity(world, id, |player| mobs.allied(player, target))
                    .unwrap_or(false)
            })
    };
    let unpack = |b: [u8; 28]| {
        (
            i32::from_le_bytes(b[..4].try_into().unwrap()),
            <[u8; 16]>::try_from(&b[4..20]).unwrap(),
            i64::from_le_bytes(b[20..].try_into().unwrap()),
        )
    };
    let matches_target = |id, uuid| {
        entities
            .with_entity(world, id, |target| {
                mobs.uuid(target) == Some(uuid) && acceptable(target)
            })
            .unwrap_or(false)
    };
    match phase {
        goal_phase::CAN_START if !sitting => {
            let Some(id) = mobs.by_uuid(world, &owner) else {
                return false;
            };
            let Some((target, time)) = entities
                .with_entity(world, id, |player| {
                    if key == DEFEND {
                        mobs.last_hurt_by_mob(player)
                    } else {
                        mobs.last_hurt_mob(player)
                    }
                })
                .flatten()
            else {
                return false;
            };
            let seen = mob
                .opaque_data(consumed)
                .and_then(|b| <[u8; 8]>::try_from(b).ok())
                .map(i64::from_le_bytes)
                .unwrap_or(i64::MIN);
            if !fresh(now, time, seen) {
                return false;
            }
            let Some(uuid) = entities
                .with_entity(world, target, |other| {
                    acceptable(other).then(|| mobs.uuid(other)).flatten()
                })
                .flatten()
            else {
                return false;
            };
            let mut data = [0; 28];
            data[..4].copy_from_slice(&target.to_le_bytes());
            data[4..20].copy_from_slice(&uuid);
            data[20..].copy_from_slice(&time.to_le_bytes());
            mob.set_opaque_data(pending, &data)
        }
        goal_phase::START if !sitting => {
            if let Some(data) = read(pending) {
                let (id, uuid, time) = unpack(data);
                if matches_target(id, uuid) && ai.set_target(world, mob, Some(id)) {
                    mob.set_opaque_data(consumed, &time.to_le_bytes());
                    mob.set_opaque_data(active, &data);
                }
            }
            mob.set_opaque_data(pending, &[]);
            false
        }
        goal_phase::CONTINUE if !sitting => {
            let Some(data) = read(active) else {
                return false;
            };
            let (id, uuid, _) = unpack(data);
            ai.target(mob) == Some(id)
                && matches_target(id, uuid)
                && mob.view().is_some_and(|from| {
                    entities
                        .with_entity(world, id, |target| {
                            target.view().is_some_and(|to| {
                                let range =
                                    mob.attribute_value("minecraft:follow_range").unwrap_or(32.);
                                from.position
                                    .into_iter()
                                    .zip(to.position)
                                    .map(|(a, b)| (a - b).powi(2))
                                    .sum::<f64>()
                                    <= range * range
                            })
                        })
                        .unwrap_or(false)
                })
        }
        goal_phase::STOP => {
            if let Some(data) = read(active)
                && ai.target(mob) == Some(unpack(data).0)
            {
                ai.set_target(world, mob, None);
            }
            mob.set_opaque_data(active, &[]);
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn owner_hits_are_consumed_once_and_expire() {
        assert!(fresh(100, 100, 99));
        assert!(!fresh(100, 100, 100));
        assert!(fresh(200, 100, 99));
        assert!(!fresh(201, 100, 99));
        assert!(!fresh(99, 100, 98));
    }
}
