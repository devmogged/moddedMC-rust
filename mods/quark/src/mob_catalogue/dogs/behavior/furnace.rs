//! FoxhoundPlaceToRestGoal and the furnace part of Foxhound.tick.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    Pos, containers,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{ENTITY_ALIVE, Entity},
    mob_ai::goal_phase,
};

use super::{HOST, Host, State, block, center, distance_squared, is_air};
use crate::{
    mob_catalogue::{FOXHOUND, dogs::FOXHOUNDS, shared},
    oddities::tiny_potato,
};

type Pending = HashMap<usize, HashMap<Pos, i32>>;
static PENDING: LazyLock<Mutex<Pending>> = LazyLock::new(Mutex::default);

fn boost(progress: u16, total: u16) -> u16 {
    if progress == 0 || !progress.is_multiple_of(3) {
        return 0;
    }
    let amount = if progress == 3 { 2 } else { 1 };
    amount.min(total.saturating_sub(1).saturating_sub(progress))
}

pub(super) fn tick(
    host: &Host,
    world: World<'_>,
    mob: Entity<'_>,
    state: &mut State,
    at: [f64; 3],
    owner: Option<[u8; 16]>,
) {
    if state.sleep_delay > 0 || state.potato_timer > 0 {
        state.sleep_delay = (state.sleep_delay - 1).max(0);
        if state.potato_timer > 1 {
            state.potato_timer -= 1;
        } else if state.potato_timer == 1
            && let Some(stack) = tiny_potato::angry_item()
            && shared::drop_stack(host, world, at, &stack)
        {
            state.potato_timer = 0;
            host.effects
                .play_sound(world, at, "quark:block.potato.hurt", SOUND_NEUTRAL, 1., 1.);
        }
        state.save(host, mob);
    }
    if owner.is_none()
        || !FOXHOUNDS
            .get()
            .is_some_and(|config| config.speed_up_furnaces)
    {
        return;
    }
    let mut below = block(at);
    below.y -= 1;
    if containers::require()
        .ok()
        .and_then(|c| c.furnace_heat(world, below, 0, 0))
        .is_some()
    {
        PENDING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(world.id())
            .or_default()
            .entry(below)
            .or_insert(mob.id());
    }
}

// Only the serial world tick can change furnace progress. The first tamed
// occupant wins even if several foxhounds are on top of the same furnace.
pub(in crate::mob_catalogue::dogs) fn advance(world: World<'_>) {
    let Some(pending) = PENDING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&world.id())
    else {
        return;
    };
    let (Some(host), Ok(containers)) = (HOST.get(), containers::require()) else {
        return;
    };
    for (pos, id) in pending {
        let Some(owner) = host
            .entities
            .with_entity(world, id, |mob| {
                if mob.flags() & ENTITY_ALIVE == 0
                    || host.mobs.kind(mob) != Some(FOXHOUND)
                    || block(mob.view()?.position) != above(pos)
                {
                    return None;
                }
                host.mobs.pet_owner(mob)
            })
            .flatten()
        else {
            continue;
        };
        let Some(heat) = containers.furnace_heat(world, pos, 0, 0) else {
            continue;
        };
        let amount = boost(heat.progress, heat.total);
        if amount != 0
            && containers
                .furnace_heat(world, pos, amount, 0)
                .is_some_and(|next| next.progress > heat.progress)
            && let Some(player) = host.mobs.by_uuid(world, &owner)
        {
            host.entities.with_entity(world, player, |owner| {
                host.mobs.award_advancement(
                    owner,
                    "quark:content/foxhound_speed_up_furnace",
                    "foxhound_speed_up_furnace",
                );
            });
        }
    }
}

#[derive(Default)]
pub(super) struct Rest {
    search: [Search; 2],
}

#[derive(Default)]
struct Search {
    retry: u8,
    target: Option<Pos>,
    tries: i32,
    max_stay: i32,
}

fn above(pos: Pos) -> Pos {
    Pos {
        y: pos.y + 1,
        ..pos
    }
}

fn valid(world: World<'_>, pos: Pos, lit: bool) -> bool {
    world.block_state(above(pos)).is_some_and(is_air)
        && containers::require()
            .ok()
            .and_then(|c| c.furnace_heat(world, pos, 0, 0))
            .is_some_and(|heat| (heat.lit > 0) == lit)
}

fn ring(radius: i32) -> impl Iterator<Item = (i32, i32)> {
    // MoveToBlockGoal alternates positive and negative offsets around each square.
    let sequence = |i: i32| if i % 2 == 0 { -i / 2 } else { (i + 1) / 2 };
    (0..=2 * radius).map(sequence).flat_map(move |dx| {
        let start = if dx.abs() == radius {
            0
        } else {
            2 * radius - 1
        };
        (start..=2 * radius).map(sequence).map(move |dz| (dx, dz))
    })
}

fn find(world: World<'_>, origin: Pos, lit: bool) -> Option<Pos> {
    for dy in [-1, 0, -2] {
        for (dx, dz) in (0..8).flat_map(ring) {
            let pos = Pos {
                x: origin.x + dx,
                y: origin.y + dy,
                z: origin.z + dz,
            };
            if valid(world, pos, lit) {
                return Some(pos);
            }
        }
    }
    None
}

impl Rest {
    pub(super) fn goal(
        &mut self,
        host: &Host,
        world: World<'_>,
        mob: Entity<'_>,
        phase: u32,
        lit: bool,
        at: [f64; 3],
    ) -> bool {
        let search = &mut self.search[usize::from(lit)];
        if phase == goal_phase::STOP {
            search.target = None;
            super::super::wake(host, mob);
            return false;
        }
        if host.mobs.pet_owner(mob).is_none() {
            return false;
        }
        let Some(mut state) = State::read(host, mob).filter(|s| !s.sitting) else {
            return false;
        };
        if phase == goal_phase::CAN_START {
            if search.retry > 0 {
                search.retry -= 1;
                return false;
            }
            search.retry = 40;
            search.target = find(world, block(at), lit);
            return search.target.is_some();
        }
        let Some(pos) = search.target else {
            return false;
        };
        let target = center(above(pos));
        match phase {
            goal_phase::START => {
                search.tries = 0;
                let bound = mob.world_random_int(1200).unwrap_or_default() + 1200;
                search.max_stay = mob.world_random_int(bound).unwrap_or_default() + 1200;
                host.ai.walk_to(mob, target, 0.8);
            }
            goal_phase::CONTINUE => {
                return (-search.max_stay..=1200).contains(&search.tries) && valid(world, pos, lit);
            }
            goal_phase::TICK => {
                if distance_squared(target, at) >= 0.85 * 0.85 {
                    search.tries += 1;
                    if search.tries % 40 == 0 {
                        host.ai.walk_to(mob, target, 0.8);
                    }
                    if state.resting || state.sleep_delay != 100 {
                        state.wake();
                        state.save(host, mob);
                    }
                } else {
                    search.tries -= 1;
                    if !state.resting && state.sleep_delay <= 0 {
                        state.resting = true;
                        state.save(host, mob);
                    }
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bonus_skips_the_first_extra_tick_and_never_completes_the_recipe() {
        for (progress, total, amount) in [
            (0, 200, 0),
            (3, 200, 2),
            (5, 200, 0),
            (6, 200, 1),
            (198, 200, 1),
            (99, 100, 0),
            (3, 4, 0),
        ] {
            assert_eq!(boost(progress, total), amount);
        }
    }
    #[test]
    fn visits_each_rest_candidate_once_from_the_center_out() {
        let offsets: Vec<_> = (0..8).flat_map(ring).collect();
        assert_eq!(&offsets[..5], &[(0, 0), (0, 1), (0, -1), (1, 0), (1, 1)]);
        assert_eq!(offsets.len(), 15 * 15);
        assert_eq!(
            offsets
                .into_iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            15 * 15
        );
    }
}
