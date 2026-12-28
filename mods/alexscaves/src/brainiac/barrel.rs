//! Pickup and private equipment state for the real Waste Drum encounter.
use std::sync::{Mutex, OnceLock, PoisonError};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{BlockUpdate, UPDATE_ALL},
    content::{World, WorldExtension},
    entities::{EntitiesExtension, Entity},
    equipment,
    living_death::Death,
    mob_ai::{self, Goal, StatefulGoal, goal_control},
    mobs, world_points,
};

use super::ID;
const DRUM: &str = "alexscaves:waste_drum";
const CARRY_KEY: &str = "alexscaves:brainiac_barrel";
const FACING: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
static DRUM_STATES: OnceLock<Vec<u32>> = OnceLock::new();
static CARRY_EDIT: Mutex<()> = Mutex::new(());

fn states() -> &'static [u32] {
    DRUM_STATES.get_or_init(|| {
        crate::CONTENT
            .get()
            .map(|content| {
                FACING
                    .iter()
                    .filter_map(|face| content.state(&format!("{DRUM}[facing={face}]")))
                    .collect()
            })
            .unwrap_or_default()
    })
}

pub(super) fn carried(mob: Entity<'_>) -> bool {
    mob.opaque_data(CARRY_KEY).as_deref() == Some(&[1])
}

pub(super) fn spend(mob: Entity<'_>) -> bool {
    let _guard = CARRY_EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    carried(mob) && mob.set_opaque_data(CARRY_KEY, &[])
}

pub(super) fn restore(mob: Entity<'_>) -> bool {
    let _guard = CARRY_EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    !carried(mob) && mob.set_opaque_data(CARRY_KEY, &[1])
}

pub(super) fn stack() -> Option<Vec<u8>> {
    fastnbt::to_bytes(&fastnbt::nbt!({ "id": DRUM, "count": 1i32 })).ok()
}

pub(super) fn death(death: &Death<'_>) -> Vec<Vec<u8>> {
    if crate::mob_catalog::logical_entity_id(death.victim) != ID
        || (death.direct.is_none() && death.causing.is_none())
        || !carried(death.victim)
    {
        return Vec::new();
    }
    let Some(stack) = stack() else {
        return Vec::new();
    };
    if spend(death.victim) {
        vec![stack]
    } else {
        Vec::new()
    }
}

pub(super) fn drink(mob: Entity<'_>) {
    if !spend(mob) {
        return;
    }
    if let Ok(api) = mobs::require() {
        api.heal(mob, 10.);
    }
    for (effect, amplifier) in [
        ("minecraft:strength", 0),
        ("minecraft:resistance", 0),
        ("minecraft:regeneration", 4),
    ] {
        mob.add_effect(effect, 400, amplifier, false, true);
    }
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    // Older hosts retain ordinary Brainiac combat rather than failing mod activation.
    let ready = crate::CONTENT.get().is_some_and(|content| {
        content
            .require_extension(WorldExtension::EntityBlockBreak)
            .is_ok()
            && content
                .require_extension(WorldExtension::CompareTransition)
                .is_ok()
    }) && world_points::require()
        .is_ok_and(|api| api.require_loaded_block_matching().is_ok())
        && moddedmc_api::entities::require()
            .is_ok_and(|api| api.require_extension(EntitiesExtension::Data).is_ok());
    if !ready {
        return Ok(());
    }
    mob_ai::require_stateful_goals()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add::<Pickup>(
            reg,
            &Goal {
                kind: ID,
                key: 0x6272_6169_6e62_6172,
                priority: 2,
                controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
            },
        )
}

struct Candidate {
    pos: Pos,
    state: u32,
    expires: i64,
    bite_from: Option<i64>,
}

#[derive(Default)]
struct Pickup {
    next_probe: i64,
    candidate: Option<Candidate>,
}

// MoveToBlockGoal visits 0,+1,-1,+2,-2... on each signed axis.
fn alternating_index(offset: i32) -> u32 {
    offset.unsigned_abs() * 2 - u32::from(offset > 0)
}

fn search_order(center: Pos, candidate: Pos) -> Option<(u32, u32, u32, u32)> {
    let dx = candidate.x.checked_sub(center.x)?;
    let dz = candidate.z.checked_sub(center.z)?;
    // The released vertical loop starts at 0 and tests k - 1, through ±6.
    let k = candidate.y.checked_sub(center.y)?.checked_add(1)?;
    let ring = dx.unsigned_abs().max(dz.unsigned_abs());
    if ring >= 20 || k.unsigned_abs() > 6 {
        return None;
    }
    Some((
        alternating_index(k),
        ring,
        alternating_index(dx),
        alternating_index(dz),
    ))
}

fn prepare(world: World<'_>, center: Pos, now: i64) -> Option<Candidate> {
    let pool = states();
    if pool.is_empty() {
        return None;
    }
    let matches = world_points::require()
        .ok()?
        .match_loaded_blocks(world, center, 30, pool, 4096)?;
    let selected = matches
        .into_iter()
        // The loaded palette query is unordered and refuses overflow. Its
        // radius contains all released offsets; rank the actual hits in the
        // released vertical/ring order rather than by Euclidean distance.
        .filter_map(|entry| search_order(center, entry.pos).map(|rank| (rank, entry)))
        .min_by_key(|(rank, _)| *rank)?
        .1;
    Some(Candidate {
        pos: selected.pos,
        state: selected.state,
        expires: now.saturating_add(1200),
        bite_from: None,
    })
}

impl StatefulGoal for Pickup {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(now), Some(at)) = (world.game_time(), mob.view()) else {
            return false;
        };
        if now < self.next_probe || carried(mob) {
            return false;
        }
        let [x, y, z] = at.position.map(|axis| axis.floor() as i32);
        let Some(roll) = mob.combat_random_int(40) else {
            return false;
        };
        self.next_probe = now.saturating_add(2 * i64::from(40 + roll));
        self.candidate = prepare(world, Pos { x, y, z }, now);
        self.candidate.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.candidate.as_ref().is_some_and(|target| {
            !carried(mob)
                && world.game_time().is_some_and(|now| now < target.expires)
                && world.block_state(target.pos) == Some(target.state)
        })
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(target), Some(now), Some(at), Some(body), Ok(ai)) = (
            self.candidate.as_mut(),
            world.game_time(),
            mob.view(),
            mob.body(),
            mob_ai::require(),
        ) else {
            return;
        };
        let [x, _, z] = target.pos.center();
        let route = [x, f64::from(target.pos.y) + 1., z];
        let reach = body.max[0] - body.min[0] + 1.;
        let distance = route
            .into_iter()
            .zip(at.position)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>();
        ai.look_at(mob, target.pos.center());
        if distance >= reach * reach {
            target.bite_from = None;
            if !ai.navigating(mob) || now % 40 < 2 {
                ai.walk_to(mob, route, 1.);
            }
            return;
        }
        ai.stop(mob);
        let elapsed = if let Some(start) = target.bite_from {
            now.saturating_sub(start)
        } else {
            target.bite_from = Some(now);
            if let Ok(api) = equipment::require() {
                api.swing_living_arm(mob, true);
            }
            return;
        };
        if elapsed > 15 {
            self.candidate = None;
        } else if elapsed >= 10 {
            // Consume the same real block only after the native protected-block
            // veto. Its carried state must not coexist with an ordinary drop.
            let pos = target.pos;
            let state = target.state;
            if world.break_block_as_entity(mob, pos, state, false) == Some(true)
                && !restore(mob)
                && let Some(air) = crate::CONTENT
                    .get()
                    .and_then(|content| content.state("minecraft:air"))
            {
                world.compare_transition(
                    BlockUpdate {
                        position: pos,
                        state,
                        flags: UPDATE_ALL,
                    },
                    air,
                    None,
                );
            }
            self.candidate = None;
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.candidate = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next_signed(offset: i32) -> i32 {
        if offset > 0 { -offset } else { 1 - offset }
    }

    #[test]
    fn indexed_rank_matches_every_released_move_to_block_offset() {
        let center = Pos {
            x: -32,
            y: 150,
            z: 17,
        };
        let mut expected = Vec::new();
        let mut k = 0;
        while k <= 6 {
            for ring in 0..20 {
                let mut m = 0;
                while m <= ring {
                    let mut n = if m < ring && m > -ring { ring } else { 0 };
                    while n <= ring {
                        expected.push(Pos {
                            x: center.x + m,
                            y: center.y + k - 1,
                            z: center.z + n,
                        });
                        n = next_signed(n);
                    }
                    m = next_signed(m);
                }
            }
            k = next_signed(k);
        }
        assert_eq!(expected.len(), 13 * 39 * 39);
        let mut indexed = expected.clone();
        indexed.reverse();
        indexed.sort_by_key(|pos| search_order(center, *pos).unwrap());
        assert_eq!(indexed, expected);
        assert!(
            search_order(
                center,
                Pos {
                    y: center.y - 7,
                    ..center
                }
            )
            .is_some()
        );
        assert!(
            search_order(
                center,
                Pos {
                    y: center.y + 6,
                    ..center
                }
            )
            .is_none()
        );
        assert!(
            search_order(
                center,
                Pos {
                    x: center.x - 20,
                    ..center
                }
            )
            .is_none()
        );
    }
}
