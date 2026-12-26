//! AbstractRecruitEntity registers the vanilla player glance (8 blocks) and
//! idle look at priorities 11/12. Let the selector yield to orders and combat:
//! these goals never pick an attack target, change an order or steer a path.
use moddedmc_api::{
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    mob_ai::goal_phase,
};

use crate::{ENTITIES, MOB_AI, MOBS};

use super::{WATCH_PLAYER, distance_squared, face_yaw, runtime};

const RANGE_SQUARED: f64 = 8.0 * 8.0;
const CHANCE: f32 = 0.02;

#[derive(Clone, Copy)]
enum Target {
    Player(i32),
    Direction(f64, f64),
}

#[derive(Clone, Copy)]
pub(super) struct Look {
    target: Target,
    remaining: u8,
    // Only couriers can begin a delivery while a glance is in progress.
    courier: bool,
}

impl Look {
    fn belongs_to(self, key: u64) -> bool {
        matches!(self.target, Target::Player(_)) == (key == WATCH_PLAYER)
    }

    fn point(self, world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
        match self.target {
            Target::Player(id) => {
                player(world, mob, mob.view()?.position, id, false).map(|(_, eyes)| eyes)
            }
            Target::Direction(dx, dz) => {
                let [x, y, z] = mob.view()?.position;
                Some([x + dx, y + mob.eye_height()?, z + dz])
            }
        }
    }
}

// A live creative player is visible, not hostile. Re-read their eyes every
// tick of the glance, but scan the online list only after the random gate.
fn player(
    world: World<'_>,
    mob: Entity<'_>,
    here: [f64; 3],
    id: i32,
    starting: bool,
) -> Option<(f64, [f64; 3])> {
    ENTITIES.get()?.with_entity(world, id, |other| {
        if other.flags() & ENTITY_ALIVE == 0
            || other.vehicle() == Some(mob.id())
            || MOBS.get()?.game_mode(other)? == 3
        {
            return None;
        }
        let mut at = other.view()?.position;
        let distance = distance_squared(here, at);
        if distance > RANGE_SQUARED || (starting && !MOB_AI.get()?.can_see(mob, other)) {
            return None;
        }
        at[1] += other.eye_height()?;
        Some((distance, at))
    })?
}

fn nearest(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let here = mob.view()?.position;
    ENTITIES
        .get()?
        .players(world)
        .into_iter()
        .filter_map(|id| player(world, mob, here, id, true).map(|(distance, _)| (distance, id)))
        .min_by(|(a, i), (b, j)| a.total_cmp(b).then_with(|| i.cmp(j)))
        .map(|(_, id)| id)
}

fn glance_updates(offset: u8) -> u8 {
    (40 + offset).div_ceil(2)
}

fn begin(key: u64, world: World<'_>, mob: Entity<'_>) -> Option<Look> {
    let state = super::state(mob)?;
    if crate::special::delivering(&state) {
        return None;
    }
    let courier = state.class == crate::model::Class::Messenger;
    if key == WATCH_PLAYER {
        let id = nearest(world, mob)?;
        // LookAtPlayerGoal uses adjustedTickDelay, not server ticks.
        let offset = u8::try_from(mob.combat_random_int(40)?).ok()?;
        Some(Look {
            target: Target::Player(id),
            remaining: glance_updates(offset),
            courier,
        })
    } else {
        let angle = f64::from(mob.combat_random_float()?) * std::f64::consts::TAU;
        // RandomLookAroundGoal ticks every tick and includes zero.
        Some(Look {
            target: Target::Direction(angle.cos(), angle.sin()),
            remaining: 21 + u8::try_from(mob.combat_random_int(20)?).ok()?,
            courier,
        })
    }
}

pub(super) fn goal(key: u64, phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START => {
            // Avoid decoding recruit payloads or enumerating players until
            // the mob's own random roll starts a glance.
            if mob.combat_random_float().is_none_or(|n| n >= CHANCE)
                || face_yaw(mob.id()).is_some()
                || super::state(mob).is_none_or(|state| crate::special::delivering(&state))
            {
                return false;
            }
            key != WATCH_PLAYER || nearest(world, mob).is_some()
        }
        goal_phase::START => {
            let Some(look) = begin(key, world, mob) else {
                return false;
            };
            runtime().entry(mob.id()).or_default().look = Some(look);
            true
        }
        goal_phase::CONTINUE | goal_phase::TICK => {
            let current = {
                let mut all = runtime();
                let Some(look) = all
                    .get_mut(&mob.id())
                    .filter(|rt| rt.face_rotation.is_none())
                    .and_then(|rt| rt.look.as_mut())
                    .filter(|look| look.belongs_to(key) && look.remaining > 0)
                else {
                    return false;
                };
                if phase == goal_phase::TICK {
                    look.remaining -= 1;
                }
                *look
            };

            // A dispatch may reach an already-glancing Messenger. Stop turning toward
            // the previous bystander once the delivery owns the actor.
            if current.courier
                && super::state(mob).is_none_or(|state| crate::special::delivering(&state))
            {
                return false;
            }
            let Some(point) = current.point(world, mob) else {
                return false;
            };
            if phase == goal_phase::TICK
                && let Some(ai) = MOB_AI.get()
            {
                ai.look_at(mob, point);
            }
            phase == goal_phase::CONTINUE
        }
        goal_phase::STOP => {
            if let Some(rt) = runtime().get_mut(&mob.id())
                && rt.look.is_some_and(|look| look.belongs_to(key))
            {
                rt.look = None;
            }
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::LOOK_AROUND;

    #[test]
    fn glance_uses_reduced_clock_and_does_not_own_the_roam_goal() {
        assert_eq!(
            (glance_updates(0), glance_updates(1), glance_updates(39)),
            (20, 21, 40)
        );
        let player = Look {
            target: Target::Player(8),
            courier: true,
            remaining: 20,
        };
        assert!(player.belongs_to(WATCH_PLAYER));
        assert!(!player.belongs_to(LOOK_AROUND));
        let roam = Look {
            target: Target::Direction(1.0, 0.0),
            courier: false,
            remaining: 20,
        };
        assert!(roam.belongs_to(LOOK_AROUND));
        assert!(!roam.belongs_to(WATCH_PLAYER));
    }
}
