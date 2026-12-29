//! DragonFollowParentBehaviour for the remaining species that register it.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    content::World,
    entities::{ENTITY_ALIVE, Entity, EntityBody, EntityChange, SET_MOTION},
    mob_ai::goal_phase,
    tick_count,
};

use crate::{ENTITIES, MOB_AI, MOBS, cindervane_wild, eggs, flight, flight_route, taming};

pub const GOAL: u64 = 350;

const PENDING: &str = "saintsdragons:family_spawn";

#[derive(serde::Serialize, serde::Deserialize)]
struct Pending {
    count: i32,
}

#[derive(Debug, PartialEq, Eq)]
enum HakugumaSpawn {
    RoamingMale,
    RoostFemale { cub: bool },
}

fn hakuguma_spawn(reason: u32, roll: impl FnOnce() -> f32) -> Option<HakugumaSpawn> {
    use moddedmc_api::abi::vanilla_spawn_reason::{CHUNK_GENERATION, NATURAL, STRUCTURE};

    match reason {
        NATURAL | CHUNK_GENERATION => Some(HakugumaSpawn::RoamingMale),
        STRUCTURE => Some(HakugumaSpawn::RoostFemale { cub: roll() < 0.05 }),
        _ => None,
    }
}

fn save_pending(mob: Entity<'_>, count: i32) -> bool {
    fastnbt::to_bytes(&Pending { count }).is_ok_and(|bytes| mob.set_data(PENDING, &bytes))
}

/// Hakuguma.finalizeSpawn forces the sex of roaming and roost spawns.
/// Hatchlings and spawn eggs keep the appearance selected by their caller.
pub(crate) fn hakuguma_spawned(
    world: World<'_>,
    mob: Entity<'_>,
    reason: u32,
    mut random: moddedmc_api::equipment::SpawnRandom<'_>,
) {
    let Some(spawn) = hakuguma_spawn(reason, || random.next_f32()) else {
        return;
    };
    crate::appearance::ensure(world, mob, "hakuguma");
    let female = matches!(spawn, HakugumaSpawn::RoostFemale { .. });
    if !crate::appearance::change_gender(mob, female) {
        return;
    }
    if let HakugumaSpawn::RoostFemale { cub } = spawn {
        if let Some(view) = mob.view() {
            crate::roost::set_home(mob, view.position);
        }
        if cub {
            save_pending(mob, 1);
        }
    }
    // Structure template health can override the configured initial health.
    if let (Some(health), Some((current, max))) = (
        crate::MOB_HEALTH.get(),
        MOBS.get().and_then(|mobs| mobs.health(mob)),
    ) && current < max
    {
        health.set(mob, max);
    }
}

fn family_count(name: &str, reason: u8, claimed: bool, roll: u64, extra: u64) -> i32 {
    use moddedmc_api::abi::natural_spawn_reason::{CHUNK_GENERATION, NATURAL};
    if claimed || roll >= 5 {
        return 0;
    }
    match (name, reason) {
        ("cindervane", NATURAL | CHUNK_GENERATION) => 1,
        ("raevyx", CHUNK_GENERATION) => 2 + (extra % 2) as i32,
        _ => 0,
    }
}

/// Cindervane/Raevyx.finalizeSpawn: mark the group only when a family was selected.
pub(crate) fn spawned(
    world: World<'_>,
    mob: Entity<'_>,
    reason: u8,
    _group: u64,
    claimed: bool,
) -> bool {
    let Some(name) = MOBS
        .get()
        .and_then(|mobs| mobs.kind(mob))
        .and_then(|kind| kind.strip_prefix("saintsdragons:"))
    else {
        return false;
    };
    if name == "mossback" {
        use moddedmc_api::abi::natural_spawn_reason::{CHUNK_GENERATION, NATURAL};
        if !matches!(reason, NATURAL | CHUNK_GENERATION) {
            return false;
        }
        // Animal.finalizeSpawn: the first group member is an adult; later members
        // can be babies with the default AgeableMobGroupData 5% chance.
        if claimed && crate::ai::random(100) < 5 {
            crate::mossback::set_baby(mob);
        }
        return true;
    }
    crate::appearance::ensure(world, mob, name);
    if name == "raevyx" {
        mob.set_air_supply(crate::roster::RAEVYX_MAX_AIR);
    }
    let count = family_count(
        name,
        reason,
        claimed,
        crate::ai::random(100),
        crate::ai::random(2),
    );
    if count == 0 {
        return false;
    }
    if !save_pending(mob, count) {
        return false;
    }
    crate::appearance::Appearance::force_female(mob);
    true
}

/// DragonEntity.spawnPendingFamilyBabies: process the saved one-shot only after insertion.
pub(crate) fn spawn_pending(world: World<'_>, mother: Entity<'_>, name: &str) {
    if !matches!(name, "cindervane" | "raevyx" | "hakuguma")
        || (name == "hakuguma" && mother.flags() & ENTITY_ALIVE == 0)
    {
        return;
    }
    let Some(pending) = mother
        .data(PENDING)
        .and_then(|bytes| fastnbt::from_bytes::<Pending>(&bytes).ok())
    else {
        return;
    };
    let (Some(entities), Some(mobs), Some(view)) = (ENTITIES.get(), MOBS.get(), mother.view())
    else {
        return;
    };
    let Some(uuid) = mobs.uuid(mother) else {
        return;
    };
    if !mother.set_data(PENDING, &[]) {
        return;
    }
    let count = pending.count.clamp(0, 3);
    for i in 0..count {
        let angle = std::f64::consts::TAU * f64::from(i) / f64::from(count);
        let distance = 1.0 + crate::ai::random(1 << 24) as f64 / f64::from(1 << 25);
        let [x, y, z] = view.position;
        let Some(id) = crate::roster::spawn(
            world,
            &format!("saintsdragons:{name}"),
            [x + angle.cos() * distance, y, z + angle.sin() * distance],
        ) else {
            continue;
        };
        entities.with_entity(world, id, |baby| {
            if !eggs::init_family_baby(world, baby, name, crate::ai::random(2) == 1) {
                baby.discard();
                return;
            }
            crate::spawners::mark_family_baby(world, mother, baby);
            cindervane_wild::save_link(baby, cindervane_wild::PARENT, Some(uuid));
            baby.change(&EntityChange {
                mask: moddedmc_api::entities::SET_YAW,
                yaw: crate::ai::random(360_000) as f32 / 1000.0,
                ..Default::default()
            });
        });
    }
}

pub(crate) fn assigned_parent(baby: Entity<'_>) -> Option<[u8; 16]> {
    cindervane_wild::link(baby, cindervane_wild::PARENT).or_else(|| {
        if MOBS.get().and_then(|m| m.kind(baby)) != Some("saintsdragons:stegonaut") {
            return None;
        }
        let uuid = crate::combat_stegonaut::take_legacy_parent(baby)?;
        cindervane_wild::save_link(baby, cindervane_wild::PARENT, Some(uuid));
        Some(uuid)
    })
}

/// DragonEntity.hurt remembers the living causing entity only after the native hit succeeds.
/// Called by the shared accepted-damage dispatcher; native last-hurt history is the fallback.
pub(crate) fn damage_accepted(world: World<'_>, mob: Entity<'_>) {
    if !eggs::is_juvenile(mob) {
        return;
    }
    let (Some(ai), Some(entities), Some(mobs)) = (MOB_AI.get(), ENTITIES.get(), MOBS.get()) else {
        return;
    };
    let Some((causing, direct)) = ai.damage_source() else {
        return;
    };
    let living_uuid = |id| {
        entities
            .with_entity(world, id, |source| {
                source.view().filter(|v| {
                    v.kind
                        & (moddedmc_api::entities::ENTITY_LIVING
                            | moddedmc_api::entities::ENTITY_PLAYER)
                        != 0
                })?;
                mobs.uuid(source)
            })
            .flatten()
    };
    let attacker = living_uuid(causing)
        .or_else(|| living_uuid(direct))
        .or_else(|| {
            let owner = entities
                .with_entity(world, direct, |source| {
                    (source.is_projectile() == Some(true))
                        .then(|| crate::combat::projectile_owner_in_world(world, source))
                        .flatten()
                })
                .flatten()?;
            living_uuid(owner)
        });
    if let Some(uuid) = attacker {
        DAMAGERS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                mob.id(),
                (uuid, world.game_time().unwrap_or(tick_count() as i64)),
            );
    }
}

type LastDamager = ([u8; 16], i64);
static DAMAGERS: LazyLock<Mutex<HashMap<i32, LastDamager>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn last_damager(world: World<'_>, baby: Entity<'_>) -> Option<(i32, i64)> {
    let mobs = MOBS.get()?;
    let remembered = DAMAGERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&baby.id())
        .copied();
    remembered
        .and_then(|(uuid, stamp)| Some((mobs.by_uuid(world, &uuid)?, stamp)))
        .or_else(|| mobs.last_hurt_by_mob(baby))
}

// DragonEntity.tickFamily and DragonFollowParentBehaviour.resolveParent use the same box.
const PARENT_RANGE: [f64; 3] = [20.0, 8.0, 20.0];

pub(crate) fn parent_in_range(baby: &EntityBody, parent: &EntityBody) -> bool {
    (0..3).all(|i| {
        baby.min[i] - PARENT_RANGE[i] < parent.max[i]
            && baby.max[i] + PARENT_RANGE[i] > parent.min[i]
    })
}

// Validate the raw and expanded bounds before admitting a complete typed page.
fn mother_candidates(
    min: [f64; 3],
    max: [f64; 3],
    baby: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    if (0..3).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] > max[i]) {
        return Vec::new();
    }
    let min = std::array::from_fn(|i| min[i] - PARENT_RANGE[i]);
    let max = std::array::from_fn(|i| max[i] + PARENT_RANGE[i]);
    if min.iter().chain(&max).any(|v| !v.is_finite()) {
        return Vec::new();
    }
    query(min, max, baby, moddedmc_api::abi::ENTITY_NON_LIVING)
}

/// Only an unassigned wild juvenile can adopt a nearby female. Distance and chunk
/// unloading affect following, never the saved parent UUID.
pub(crate) fn mother(world: World<'_>, baby: Entity<'_>) -> Option<[u8; 16]> {
    use cindervane_wild::{PARENT, save_link};
    if let Some(uuid) = assigned_parent(baby) {
        return Some(uuid);
    }
    let (entities, mobs, body, view) = (ENTITIES.get()?, MOBS.get()?, baby.body()?, baby.view()?);
    if taming::is_tamed(baby) || baby.vehicle().is_some() || !mobs.passengers(baby).is_empty() {
        return None;
    }
    let kind = mobs.kind(baby)?;
    let candidates = mother_candidates(
        body.min,
        body.max,
        baby.id(),
        |min, max, except, exclude| entities.entities_matching(world, min, max, except, exclude),
    );
    let nearest = candidates
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |adult| {
                    if mobs.kind(adult) != Some(kind)
                        || eggs::is_juvenile(adult)
                        || adult.flags() & ENTITY_ALIVE == 0
                        || !crate::appearance::Appearance::is_female(adult)
                    {
                        return None;
                    }
                    Some((
                        flight::length_squared(flight::offset(
                            adult.view()?.position,
                            view.position,
                        )),
                        mobs.uuid(adult)?,
                    ))
                })
                .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, uuid)| uuid)?;
    save_link(baby, PARENT, Some(nearest));
    Some(nearest)
}

/// Mothers prioritize the newest valid attacker of an assigned juvenile.
/// Return Some(None) when protecting but no valid attacker exists.
pub(crate) fn defend(world: World<'_>, mob: Entity<'_>) -> Option<Option<i32>> {
    let threat = baby_threat(world, mob);
    let mut active = PROTECTING.lock().unwrap_or_else(PoisonError::into_inner);
    if threat.is_some() {
        active.insert(mob.id(), tick_count());
    } else {
        active.remove(&mob.id());
    }
    threat
}

static PROTECTING: LazyLock<Mutex<HashMap<i32, u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn protecting(id: i32) -> bool {
    PROTECTING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
        .is_some_and(|last| tick_count().saturating_sub(*last) <= 20)
}

// The generic juvenile-protection census uses the mother's complete 16-block
// inflated body box. Reject malformed bounds before the typed query.
fn protected_baby_candidates(
    min: [f64; 3],
    max: [f64; 3],
    mother: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    if (0..3).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] > max[i]) {
        return Vec::new();
    }
    let min = min.map(|v| v - 16.0);
    let max = max.map(|v| v + 16.0);
    if min.iter().chain(&max).any(|v| !v.is_finite()) {
        return Vec::new();
    }
    query(min, max, mother, moddedmc_api::abi::ENTITY_NON_LIVING)
}

fn baby_threat(world: World<'_>, mob: Entity<'_>) -> Option<Option<i32>> {
    if eggs::is_juvenile(mob) || !crate::appearance::Appearance::is_female(mob) {
        return None;
    }
    let (entities, mobs, body, view) = (ENTITIES.get()?, MOBS.get()?, mob.body()?, mob.view()?);
    let kind = mobs.kind(mob)?;
    let uuid = mobs.uuid(mob)?;
    let mut protecting = false;
    let mut newest = None;
    for id in
        protected_baby_candidates(body.min, body.max, mob.id(), |min, max, except, exclude| {
            entities.entities_matching(world, min, max, except, exclude)
        })
    {
        let Some(threat) = entities
            .with_entity(world, id, |baby| {
                if mobs.kind(baby) != Some(kind)
                    || !eggs::is_juvenile(baby)
                    || baby.flags() & ENTITY_ALIVE == 0
                    || mother(world, baby) != Some(uuid)
                {
                    return None;
                }
                Some(last_damager(world, baby))
            })
            .flatten()
        else {
            continue;
        };
        protecting = true;
        let Some((attacker, stamp)) = threat else {
            continue;
        };
        if newest.is_some_and(|(_, old)| old >= stamp) {
            continue;
        }
        if entities.with_entity(world, attacker, |enemy| {
            mobs.kind(enemy) != Some(kind)
                && crate::abilities::enemy(world, mob, enemy)
                && enemy.view().is_some_and(|v| {
                    flight::length_squared(flight::offset(v.position, view.position)) <= 256.0
                })
        }) == Some(true)
        {
            newest = Some((attacker, stamp));
        }
    }
    protecting.then(|| newest.map(|(id, _)| id))
}

pub fn speed(name: &str) -> Option<f64> {
    Some(match name {
        "raevyx" => 1.15,
        "ignivorus" | "varasuchus" => 1.1,
        "stegonaut" => 0.7,
        "nulljaw" => 0.9,
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct Follow {
    parent: i32,
    decision: u64,
    wander: u64,
}

static ACTIVE: LazyLock<Mutex<HashMap<i32, Follow>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn forget(id: i32) {
    PROTECTING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
    DAMAGERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
    ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

fn stop(mob: Entity<'_>, flying: bool) {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    if flying {
        flight_route::forget(mob.id());
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0; 3],
            ..EntityChange::default()
        });
    }
}

/// The released ground behavior updates its path every eight ticks and stops short of its
/// parent's body. Nulljaw follows the parent's center using the shared air waypoint planner.
pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(mobs), Some(ai), Some(entities), Some(view), Some(body)) = (
        MOBS.get(),
        MOB_AI.get(),
        ENTITIES.get(),
        mob.view(),
        mob.body(),
    ) else {
        return false;
    };
    let Some(kind) = mobs.kind(mob) else {
        return false;
    };
    let Some(name) = kind.strip_prefix("saintsdragons:") else {
        return false;
    };
    let Some(speed) = speed(name) else {
        return false;
    };
    let flying = name == "nulljaw";
    if phase == goal_phase::STOP {
        forget(mob.id());
        stop(mob, flying);
        return false;
    }
    if !eggs::is_juvenile(mob)
        || taming::is_tamed(mob)
        || !mobs.passengers(mob).is_empty()
        || mob.vehicle().is_some()
        || eggs::water_at(world, flight::cell(view.position))
        || ai.target(mob).is_some()
    {
        return false;
    }
    let now = tick_count();
    let mut state = if phase == goal_phase::CAN_START {
        let Some(parent) = mother(world, mob).and_then(|uuid| mobs.by_uuid(world, &uuid)) else {
            return false;
        };
        Follow {
            parent,
            decision: now,
            wander: 0,
        }
    } else {
        let Some(state) = ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&mob.id())
            .copied()
        else {
            return false;
        };
        state
    };
    let Some(Some((at, width, height))) = entities.with_entity(world, state.parent, |parent| {
        if mobs.kind(parent) != Some(kind)
            || parent.flags() & ENTITY_ALIVE == 0
            || eggs::is_juvenile(parent)
        {
            return None;
        }
        let parent_body = parent.body()?;
        if phase == goal_phase::CAN_START && !parent_in_range(&body, &parent_body) {
            return None;
        }
        Some((
            parent.view()?.position,
            parent_body.max[0] - parent_body.min[0],
            parent_body.max[1] - parent_body.min[1],
        ))
    }) else {
        return false;
    };
    let minimum = cindervane_wild::parent_minimum(body.max[0] - body.min[0], width);
    let distance = flight::length_squared(flight::offset(at, view.position));
    match phase {
        goal_phase::CAN_START => {
            if distance < minimum {
                return false;
            }
            ACTIVE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(mob.id(), state);
            true
        }
        goal_phase::CONTINUE => distance >= minimum && distance <= 576.0,
        goal_phase::TICK => {
            ai.look_at(mob, at);
            if distance < minimum {
                stop(mob, flying);
                state.wander = now + 40 + crate::ai::random(40);
            } else if now < state.wander {
                if distance > minimum * 2.0 {
                    state.wander = 0;
                }
            } else if now >= state.decision {
                state.decision = now + 8;
                if distance < minimum * 1.2 {
                    stop(mob, flying);
                    state.wander = now + 20 + crate::ai::random(20);
                } else if flying {
                    // NulljawFollowParentBehaviour uses the adult's midpoint.
                    let target = [at[0], at[1] + height * 0.5, at[2]];
                    let waypoint = flight_route::waypoint(world, mob, view.position, target, false);
                    let delta = flight::offset(waypoint, view.position);
                    let step = 0.42 * speed;
                    let motion =
                        delta.map(|v| v * step / flight::length_squared(delta).sqrt().max(step));
                    if flight::clear_body(world, body, motion) {
                        mobs.set_no_gravity(mob, true);
                        mob.reset_fall_distance();
                        mob.change(&EntityChange {
                            mask: SET_MOTION,
                            motion,
                            ..EntityChange::default()
                        });
                    }
                } else {
                    ai.walk_to(mob, at, speed);
                }
            }
            ACTIVE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(mob.id(), state);
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{HakugumaSpawn, Pending, family_count, hakuguma_spawn};

    #[test]
    fn roaming_hakuguma_are_male_without_a_family_roll() {
        use moddedmc_api::abi::vanilla_spawn_reason::{CHUNK_GENERATION, NATURAL};

        for reason in [NATURAL, CHUNK_GENERATION] {
            assert_eq!(
                hakuguma_spawn(reason, || panic!("unexpected family roll")),
                Some(HakugumaSpawn::RoamingMale)
            );
            for claimed in [true, false] {
                for roll in 0..100 {
                    assert_eq!(family_count("hakuguma", reason as u8, claimed, roll, 0), 0);
                }
            }
        }
    }

    #[test]
    fn hakuguma_roost_is_female_with_one_strict_five_percent_roll() {
        use moddedmc_api::abi::vanilla_spawn_reason::STRUCTURE;

        for (roll, cub) in [
            (0.0, true),
            (0.05_f32.next_down(), true),
            (0.05, false),
            (0.99, false),
        ] {
            assert_eq!(
                hakuguma_spawn(STRUCTURE, || roll),
                Some(HakugumaSpawn::RoostFemale { cub })
            );
        }
        let bytes = fastnbt::to_bytes(&Pending { count: 1 }).unwrap();
        let pending: Pending = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(pending.count, 1);
    }

    #[test]
    fn hakuguma_other_sources_do_not_override_gender_or_schedule_cubs() {
        use moddedmc_api::abi::vanilla_spawn_reason::{
            BREEDING, COMMAND, DIMENSION_TRAVEL, EVENT, LOAD, SPAWN_ITEM_USE, SPAWNER,
        };

        for reason in [
            EVENT,
            BREEDING,
            SPAWN_ITEM_USE,
            COMMAND,
            SPAWNER,
            LOAD,
            DIMENSION_TRAVEL,
        ] {
            assert_eq!(
                hakuguma_spawn(reason, || panic!("unexpected family roll")),
                None
            );
        }
    }

    // The upstream group stays eligible after a failed roll, until a member claims the family.
    #[test]
    fn pinned_family_rules_cover_every_roll_reason_and_group_claim() {
        use moddedmc_api::abi::natural_spawn_reason::{CHUNK_GENERATION, NATURAL};
        for roll in 0..100 {
            for reason in [NATURAL, CHUNK_GENERATION] {
                for (extra, litter) in [(0, 2), (1, 3)] {
                    for claimed in [false, true] {
                        let chosen = roll < 5 && !claimed;
                        assert_eq!(
                            family_count("cindervane", reason, claimed, roll, extra),
                            i32::from(chosen)
                        );
                        let raevyx = if chosen && reason == CHUNK_GENERATION {
                            litter
                        } else {
                            0
                        };
                        assert_eq!(family_count("raevyx", reason, claimed, roll, extra), raevyx);
                        assert_eq!(family_count("stegonaut", reason, claimed, roll, extra), 0);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod mother_query_tests {
    use super::{EntityBody, mother_candidates, parent_in_range};

    #[test]
    fn follow_start_requires_body_overlap_even_for_an_assigned_parent() {
        let baby = EntityBody {
            min: [10.0, 20.0, 30.0],
            max: [14.0, 24.0, 34.0],
            ..Default::default()
        };
        for (axis, low, high) in [(0, -10.0, 34.0), (1, 12.0, 32.0), (2, 10.0, 54.0)] {
            let mut adult = baby;
            adult.min[axis] = high;
            adult.max[axis] = high + 4.0;
            assert!(!parent_in_range(&baby, &adult));
            adult.min[axis] -= 0.01;
            assert!(parent_in_range(&baby, &adult));
            adult.min[axis] = low - 4.0;
            adult.max[axis] = low;
            assert!(!parent_in_range(&baby, &adult));
            adult.max[axis] += 0.01;
            assert!(parent_in_range(&baby, &adult));
        }
    }

    #[test]
    fn mother_query_preserves_anisotropic_bounds_and_all_returned_candidates() {
        let ids = mother_candidates(
            [10.0, 20.0, 30.0],
            [14.0, 24.0, 34.0],
            701,
            |min, max, except, exclude| {
                assert_eq!(min, [-10.0, 12.0, 10.0]);
                assert_eq!(max, [34.0, 32.0, 54.0]);
                assert_eq!(except, 701);
                assert_eq!(exclude, moddedmc_api::abi::ENTITY_NON_LIVING);
                (1..=300).collect()
            },
        );
        assert_eq!(ids, (1..=300).collect::<Vec<_>>());
        assert_eq!(ids.last(), Some(&300));
    }

    #[test]
    fn mother_query_rejects_malformed_bounds_before_sampling() {
        for (min, max) in [
            ([f64::NAN, 0.0, 0.0], [1.0; 3]),
            ([0.0; 3], [1.0, f64::INFINITY, 1.0]),
            ([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3]),
            ([0.0, 2.0, 0.0], [1.0; 3]),
        ] {
            assert!(
                mother_candidates(min, max, 701, |_, _, _, _| {
                    panic!("invalid bounds must not query")
                })
                .is_empty()
            );
        }
    }
}

#[cfg(test)]
mod protective_baby_query_tests {
    use super::protected_baby_candidates;

    #[test]
    fn protective_query_preserves_body_bounds_and_complete_candidate_order() {
        let ids = protected_baby_candidates(
            [12.0, 3.0, -8.0],
            [15.0, 6.0, -3.0],
            701,
            |min, max, except, exclude| {
                assert_eq!(min, [-4.0, -13.0, -24.0]);
                assert_eq!(max, [31.0, 22.0, 13.0]);
                assert_eq!(except, 701);
                assert_eq!(exclude, moddedmc_api::abi::ENTITY_NON_LIVING);
                (1..=300).collect()
            },
        );
        assert_eq!(ids, (1..=300).collect::<Vec<_>>());
        assert_eq!(ids.last(), Some(&300));
    }

    #[test]
    fn malformed_protective_body_bounds_never_query() {
        for (min, max) in [
            ([f64::NAN, 0.0, 0.0], [1.0; 3]),
            ([0.0; 3], [1.0, f64::INFINITY, 1.0]),
            ([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3]),
            ([0.0, 2.0, 0.0], [1.0; 3]),
        ] {
            assert!(
                protected_baby_candidates(min, max, 701, |_, _, _, _| {
                    panic!("invalid bounds must not query")
                })
                .is_empty()
            );
        }
    }
}
