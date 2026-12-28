//! Cindervane's ground AI from `CindervaneBrain`: `DragonIdleLookBehaviour(8)` and
//! `DragonGroundWanderBehaviour(GROUND_WANDER_SPEED, 160)`; combat and owner behavior have
//! their own goals.

use std::{
    collections::HashMap,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::{
    abi::{ENTITY_ALIVE, ENTITY_FLYING, ENTITY_IN_WATER},
    content::World,
    entities::{ENTITY_PLAYER, Entity},
    mob_ai::{GoalHandler, goal_phase},
};

use crate::{ENTITIES, MOB_AI};

pub const IDLE_LOOK: u64 = 1;
pub const GROUND_WANDER: u64 = 2;
pub const AMBIENT: u64 = 8;

/// `DragonIdleLookBehaviour` player range.
const LOOK_RANGE: f64 = 8.0;
/// `CindervaneStatProfile.Brain.GROUND_WANDER_SPEED`.
const WANDER_SPEED: f64 = 1.0;
/// `DragonGroundWanderBehaviour` interval: one chance in this many ticks.
const WANDER_INTERVAL: u64 = 160;
/// `DefaultRandomPos.getPos(dragon, 20, 8)`.
const WANDER_HORIZONTAL: i32 = 20;
const WANDER_VERTICAL: i32 = 8;

#[derive(Default)]
struct Look {
    ticks: i32,
    player: Option<i32>,
    yaw: f32,
}

// DragonVision.nearestVisible requires recognition on acquisition, but the
// idle look's subsequent ticks only require continued visibility.
fn nearest_idle_player(candidates: impl Iterator<Item = (i32, f64, bool)>) -> Option<i32> {
    candidates
        .filter(|&(_, _, recognized)| recognized)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _, _)| id)
}

static LOOKS: Mutex<Option<HashMap<i32, Look>>> = Mutex::new(None);
struct WanderTarget {
    position: [f64; 3],
    started: u64,
}
static WANDER_TARGETS: Mutex<Option<HashMap<i32, WanderTarget>>> = Mutex::new(None);
/// Last goal callback, in server ticks (shared across dimensions).
static SEEN: Mutex<Option<HashMap<i32, u64>>> = Mutex::new(None);
static SEED: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);

pub(crate) const STATE_LEASE: u64 = 400;
pub(crate) const SWEEP_INTERVAL: u64 = 200;

pub const HANDLER: GoalHandler = goal;

pub fn seen(id: i32) -> bool {
    SEEN.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .is_some_and(|seen| seen.contains_key(&id))
}

// Hold the cache lock before reading SEEN, so a goal that resumes while a sweep
// runs can record its heartbeat before touching the cache.
fn retain_seen<T>(cache: &Mutex<Option<HashMap<i32, T>>>) {
    if let Some(cache) = cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        let seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        cache.retain(|id, _| seen.as_ref().is_some_and(|seen| seen.contains_key(id)));
    }
}

pub fn sweep(now: u64) {
    if !now.is_multiple_of(SWEEP_INTERVAL) {
        return;
    }
    if let Some(seen) = SEEN.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
        seen.retain(|_, last| now.saturating_sub(*last) < STATE_LEASE);
    }
    retain_seen(&LOOKS);
    retain_seen(&WANDER_TARGETS);
    crate::taming::sylvestria::sweep();
}

/// A random number below `bound` (xorshift; the dragon's own `RandomSource` in Java).
pub fn random(bound: u64) -> u64 {
    let mut next = 0;
    let _ = SEED.try_update(Ordering::Relaxed, Ordering::Relaxed, |mut x| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        next = x;
        Some(x)
    });
    next % bound.max(1)
}

fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::STOP
        && !matches!(key, AMBIENT | crate::roster::AMBIENT)
        && crate::combat_sylvestria::stunned(world, mob)
    {
        return false;
    }
    SEEN.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .insert(mob.id(), moddedmc_api::tick_count());
    if phase == goal_phase::START && matches!(key, AMBIENT | crate::roster::AMBIENT) {
        crate::roster::finalize_spawn(world, mob);
        crate::codex::track(world, mob, true);
    }
    if phase == goal_phase::TICK && matches!(key, AMBIENT | crate::roster::AMBIENT) {
        crate::codex::track(world, mob, false);
    }
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        && !matches!(
            key,
            AMBIENT
                | crate::roster::AMBIENT
                | crate::combat::TARGETING
                | crate::roost::GOAL
                | crate::taming::RIDE_OR_SIT
                | crate::stun::GOAL
                | crate::senses::RESCUE
        )
        && crate::roost::sleep_clip(mob.id()).is_some()
    {
        return false;
    }
    match key {
        IDLE_LOOK => idle_look(phase, world, mob),
        GROUND_WANDER => ground_wander(phase, world, mob),
        crate::combat::TARGETING => crate::combat::targeting(phase, world, mob),
        crate::combat::GROUND_COMBAT => crate::combat::ground_combat(phase, world, mob),
        crate::combat_raevyx::TARGETING => crate::combat_raevyx::targeting(phase, world, mob),
        crate::combat_raevyx::COMBAT => crate::combat_raevyx::combat(phase, world, mob),
        crate::combat_atroxiia::TARGETING => crate::combat_atroxiia::targeting(phase, world, mob),
        crate::combat_atroxiia::COMBAT => crate::combat_atroxiia::goal(phase, world, mob),
        crate::combat_ignivorus::TARGETING => crate::combat_ignivorus::targeting(phase, world, mob),
        crate::combat_ignivorus::COMBAT => crate::combat_ignivorus::goal(phase, world, mob),
        crate::combat_volitans::TARGET => crate::combat_volitans::targeting(phase, world, mob),
        crate::combat_volitans::COMBAT => crate::combat_volitans::goal(phase, world, mob),
        crate::combat_stegonaut::TARGET => crate::combat_stegonaut::targeting(phase, world, mob),
        crate::combat_sylvestria::FIGHT => crate::combat_sylvestria::fight(phase, world, mob),
        crate::combat_stegonaut::FIGHT => crate::combat_stegonaut::fight(phase, world, mob),
        crate::combat_stegonaut::AURA => crate::combat_stegonaut::aura(phase, world, mob),
        crate::combat_stegonaut::PACK => crate::combat_stegonaut::pack_follow(phase, world, mob),
        crate::combat_varasuchus::TARGET => crate::combat_varasuchus::targeting(phase, world, mob),
        crate::combat_varasuchus::COMBAT => crate::combat_varasuchus::combat(phase, world, mob),
        crate::combat_nulljaw::TARGETING => crate::combat_nulljaw::targeting(phase, world, mob),
        crate::combat_nulljaw::COMBAT => crate::combat_nulljaw::combat(phase, world, mob),
        crate::nulljaw_pack::GOAL => crate::nulljaw_pack::goal(phase, world, mob),
        crate::nulljaw_pack::WANDER => crate::nulljaw_pack::wander(phase, world, mob),
        crate::nulljaw_pack::TEMPT => crate::nulljaw_pack::tempt(phase, world, mob),
        crate::landing::RECOVERY => crate::landing::recovery(phase, world, mob),
        crate::taming::RIDE_OR_SIT => crate::taming::ride_or_sit(phase, world, mob),
        crate::taming::FOLLOW => crate::taming::follow(phase, world, mob),
        crate::flight::GOAL => crate::flight::goal(phase, world, mob),
        crate::roost::GOAL => crate::roost::goal(phase, world, mob),
        crate::roost::DEPTH => crate::roost::depth_goal(phase, world, mob),
        crate::swim_route::ESCAPE
        | crate::swim_route::SWIM_IDLE
        | crate::swim_route::ENTER_WATER => crate::swim_route::goal(phase, key, world, mob),
        crate::swarm::WANDER => crate::swarm::wander(phase, world, mob),
        crate::swarm::TARGETING => crate::swarm::targeting(phase, world, mob),
        crate::swarm::COMBAT => crate::swarm::combat(phase, world, mob),
        crate::swarm::MELEE => crate::swarm::melee(phase, world, mob),
        crate::swarm::SWOOP => crate::swarm::swoop(phase, world, mob),
        crate::roster::AMBIENT => crate::roster::ambient(phase, world, mob),
        crate::stun::GOAL => crate::stun::goal(phase, world, mob),
        crate::breed::GOAL => crate::breed::goal(phase, world, mob),
        crate::family::GOAL => crate::family::goal(phase, world, mob),
        crate::wild::GOAL => {
            if crate::MOBS.get().and_then(|m| m.kind(mob)) == Some(crate::taming::sylvestria::KIND)
            {
                crate::taming::sylvestria::goal(phase, world, mob)
            } else {
                crate::wild::goal(phase, world, mob)
            }
        }
        crate::ivy::COMBAT => crate::ivy::combat_goal(phase, world, mob),
        crate::ivy::TALK => crate::ivy::talk_goal(phase, world, mob),
        crate::ivy::TRADE_STILL => crate::ivy::trade_still_goal(phase, mob),
        crate::ivy::SWIM_BREATHE | crate::ivy::SWIM_TARGET | crate::ivy::SWIM_FOLLOW => {
            crate::ivy::swim_goal(phase, key, world, mob)
        }
        crate::ivy::STAY | crate::ivy::FOLLOW | crate::ivy::BOARD_OWNER | crate::ivy::LADDER => {
            crate::ivy::companion_goal(phase, key, world, mob)
        }
        crate::hunt::GOAL => crate::hunt::goal(phase, world, mob),
        crate::senses::INVESTIGATE => crate::senses::investigate(phase, world, mob),
        crate::senses::RESCUE => crate::senses::rescue(phase, world, mob),
        crate::cindervane_wild::SOCIAL => crate::cindervane_wild::social(phase, world, mob),
        crate::cindervane_wild::DRINK => crate::cindervane_wild::drink(phase, world, mob),

        crate::mossback::FLOAT => crate::mossback::goal(phase, world, mob),
        AMBIENT => match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => true,
            goal_phase::TICK => {
                crate::family::spawn_pending(world, mob, "cindervane");
                crate::dragon_config::apply(mob, "cindervane", crate::CINDERVANE_ATTRIBUTES);
                crate::breed::tick_age(mob);
                crate::baby::tick_cindervane_feeding(mob);
                crate::flight::cinder_tick(mob);
                crate::cindervane_wild::clear_ineligible_link(mob);
                crate::hunger::tick(world, mob, "cindervane");
                crate::taming::regrow(mob);
                if crate::eggs::grow(world, mob, "cindervane") {
                    let dancing = crate::dance::tick(world, mob, "cindervane");
                    if let Some(view) = mob.view() {
                        let moving = view.motion[0].hypot(view.motion[2]) > 0.035;
                        crate::visuals::tick_species(
                            world,
                            mob,
                            "baby_cindervane",
                            view,
                            if dancing {
                                "dance"
                            } else if moving {
                                "walk"
                            } else {
                                "idle"
                            },
                        );
                    }
                    return false;
                }
                crate::hunt::tick(world, mob, "cindervane");
                crate::senses::tick(world, mob, "cindervane");
                crate::roost::owner_tick(world, mob, "cindervane");
                crate::combat::ambient(world, mob);
                crate::visuals::tick(world, mob);
                false
            }
            _ => false,
        },
        _ => false,
    }
}

// Idle acquisition may need a recognized player beyond the first native page.
fn idle_player_candidates(
    min: [f64; 3],
    max: [f64; 3],
    source: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    if min
        .into_iter()
        .zip(max)
        .any(|(lo, hi)| !lo.is_finite() || !hi.is_finite() || lo > hi)
    {
        return Vec::new();
    }
    query(min, max, source, moddedmc_api::abi::ENTITY_NON_LIVING)
}

fn idle_look(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if crate::swarm::uses_native_player_look(mob.id()) {
        return false;
    }
    let kind = crate::MOBS.get().and_then(|mobs| mobs.kind(mob));
    let range = match kind {
        Some(crate::mossback::KIND | crate::ivy::KIND) => 6.0,
        Some("saintsdragons:nulljaw") => 12.0,
        _ => LOOK_RANGE,
    };
    let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) else {
        return false;
    };
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Some(view), Some(eye_height)) = (mob.view(), mob.eye_height()) else {
        return false;
    };
    let dragon = kind
        .and_then(|k| k.strip_prefix("saintsdragons:"))
        .is_some_and(|name| wander_profile(name).is_some() || name == "nulljaw");
    if ai.target(mob).is_some()
        || (dragon
            && (crate::taming::order_name(mob) == "stay"
                || crate::MOBS
                    .get()
                    .is_some_and(|m| !m.passengers(mob).is_empty())
                || crate::senses::has_attention(mob.id())))
    {
        return false;
    }
    let eye = [
        view.position[0],
        view.position[1] + eye_height,
        view.position[2],
    ];
    let near = |p: [f64; 3]| {
        let d = [p[0] - eye[0], p[1] - view.position[1], p[2] - eye[2]];
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= range * range
    };
    let mut looks = LOOKS.lock().unwrap_or_else(PoisonError::into_inner);
    let look = looks.get_or_insert_default().entry(mob.id()).or_default();
    look.ticks -= 1;
    if look.ticks < 0 {
        let min = view.position.map(|c| c - range);
        let max = view.position.map(|c| c + range);
        look.player = nearest_idle_player(
            idle_player_candidates(min, max, mob.id(), |min, max, except, exclude| {
                entities.entities_matching(world, min, max, except, exclude)
            })
            .into_iter()
            .filter_map(|id| {
                entities.with_entity(world, id, |e| {
                    let v = e.view()?;
                    (v.kind & ENTITY_PLAYER != 0 && near(v.position)).then(|| {
                        (
                            id,
                            crate::flight::length_squared(crate::flight::offset(
                                v.position,
                                view.position,
                            )),
                            !dragon || crate::senses::recognizes(mob, e),
                        )
                    })
                })?
            }),
        );
        look.ticks = 40 + random(40) as i32;
        look.yaw = view.yaw + random(1 << 24) as f32 / (1 << 24) as f32 * 180.0 - 90.0;
    }
    let player = look.player.and_then(|id| {
        entities.with_entity(world, id, |e| {
            let v = e.view()?;
            (near(v.position) && (!dragon || crate::senses::visible(world, mob, e))).then_some([
                v.position[0],
                v.position[1] + e.eye_height().unwrap_or(1.62),
                v.position[2],
            ])
        })?
    });
    let at = player.unwrap_or_else(|| {
        let radians = f64::from(look.yaw).to_radians();
        [
            view.position[0] - radians.sin() * 4.0,
            eye[1],
            view.position[2] + radians.cos() * 4.0,
        ]
    });
    drop(looks);
    ai.look_at(mob, at);
    false
}

// Released Brain profiles: speed, random start interval, DefaultRandomPos attempts.
fn wander_profile(name: &str) -> Option<(f64, u64, usize)> {
    Some(match name {
        "cindervane" => (WANDER_SPEED, WANDER_INTERVAL, 1),
        "atroxiia" => (1.0, 100, 1),
        "raevyx" => (1.0, 60, 1),
        "ignivorus" => (1.2, 120, 10),
        "stegonaut" => (0.8, 120, 1),
        "volitans" => (0.9, 70, 10),
        "varasuchus" => (0.85, 100, 10),
        _ => return None,
    })
}

// DragonAIMovementController.canUseGroundNavigation: falling alone does not
// make ground navigation ineligible, but every active flight phase does.
fn ground_eligible(alive: bool, mounted: bool, aerial: bool, water: bool, lava: bool) -> bool {
    alive && !mounted && !aerial && !water && !lava
}

pub(crate) fn can_use_ground_navigation(world: World<'_>, mob: Entity<'_>) -> bool {
    let flags = mob.flags();
    let (water, _, lava) = mob.water_contact().unwrap_or_else(|| {
        let fluid = mob
            .view()
            .and_then(|v| world.fluid_id(crate::flight::cell(v.position)));
        (
            flags & ENTITY_IN_WATER != 0 || fluid.as_deref() == Some("minecraft:water"),
            false,
            fluid.as_deref() == Some("minecraft:lava"),
        )
    });
    ground_eligible(
        flags & ENTITY_ALIVE != 0,
        mob.vehicle().is_some()
            || crate::MOBS
                .get()
                .is_some_and(|m| !m.passengers(mob).is_empty()),
        flags & ENTITY_FLYING != 0
            || crate::flight::active(mob.id())
            || crate::rider_flight::airborne(mob.id(), moddedmc_api::tick_count()),
        water,
        lava,
    )
}

/// DragonGroundRequest.Arrival: entity distance or horizontal floor tolerance.
pub(crate) fn ground_arrived(at: [f64; 3], target: [f64; 3], radius: f64, floor: bool) -> bool {
    let [dx, dy, dz] = crate::flight::offset(at, target);
    let radius = radius.max(0.05);
    if floor {
        dx * dx + dz * dz <= radius * radius && dy > -1.0 && dy <= 1.5
    } else {
        dx * dx + dy * dy + dz * dz <= radius * radius
    }
}

fn near_ground_radius(width: f64) -> f64 {
    (width * 0.75).max(1.5)
}

fn ground_wander(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let kind = crate::MOBS.get().and_then(|m| m.kind(mob));
    let name = kind
        .and_then(|k| k.strip_prefix("saintsdragons:"))
        .unwrap_or("");
    let profile = wander_profile(name);
    let ivy = name == crate::ivy::SPECIES;
    let (speed, interval, attempts) = profile.unwrap_or((0.6, 120, 1));
    let roost_bound = matches!(name, "ignivorus" | "varasuchus");
    if !ivy && profile.is_none() {
        return false;
    }
    if ivy
        && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        && (ai.target(mob).is_some()
            || crate::taming::order_name(mob) != "wander"
            || !crate::ivy::can_land_wander(world, mob))
    {
        return false;
    }
    if profile.is_some()
        && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        && (ai.target(mob).is_some()
            || crate::taming::order_name(mob) != "wander"
            || !can_use_ground_navigation(world, mob)
            || crate::breed::in_love(mob)
            || crate::roost::sleep_clip(mob.id()).is_some()
            || (roost_bound && crate::roost::suspends_wandering(world, mob)))
    {
        return false;
    }
    let mut targets = WANDER_TARGETS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let targets = targets.get_or_insert_default();
    match phase {
        goal_phase::CAN_START => {
            if random(interval) != 0 {
                return false;
            }
            // The release applies its roost filter after each complete native sample.
            let (horizontal, vertical) = if ivy {
                (10, 7)
            } else {
                (WANDER_HORIZONTAL, WANDER_VERTICAL)
            };
            let Some(position) = (0..attempts).find_map(|_| {
                ai.random_ground_position(mob, horizontal, vertical, !ivy)
                    .filter(|&target| {
                        !roost_bound || crate::roost::allows_wander_target(world, mob, target)
                    })
            }) else {
                return false;
            };
            targets.insert(
                mob.id(),
                WanderTarget {
                    position,
                    started: 0,
                },
            );
            true
        }
        goal_phase::CONTINUE => targets.get(&mob.id()).is_some_and(|target| {
            if mob.view().zip(mob.body()).is_some_and(|(view, body)| {
                ground_arrived(
                    view.position,
                    target.position,
                    near_ground_radius(body.max[0] - body.min[0]),
                    false,
                )
            }) {
                return false;
            }
            // The host accepts a navigation request before the path is computed.
            moddedmc_api::tick_count().saturating_sub(target.started) < 5
                || (ai.navigating(mob)
                    && mob.navigation_state().is_none_or(|state| {
                        !state.stuck && state.path_found && state.can_reach && !state.done
                    }))
        }),
        goal_phase::START => {
            if let Some(target) = targets.get_mut(&mob.id()) {
                target.started = moddedmc_api::tick_count();
                if (!ivy && !can_use_ground_navigation(world, mob))
                    || mob.view().zip(mob.body()).is_some_and(|(view, body)| {
                        ground_arrived(
                            view.position,
                            target.position,
                            near_ground_radius(body.max[0] - body.min[0]),
                            false,
                        )
                    })
                    || !ai.walk_to(mob, target.position, speed)
                {
                    targets.remove(&mob.id());
                }
            }
            false
        }
        goal_phase::STOP => {
            targets.remove(&mob.id());
            if !crate::flight::active(mob.id()) {
                ai.stop(mob);
            }
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod idle_player_candidate_tests {
    use super::{idle_player_candidates, nearest_idle_player};

    #[test]
    fn complete_idle_census_keeps_late_recognized_player_and_order() {
        let ids: Vec<_> = (1000..1300).rev().collect();
        let candidates = idle_player_candidates(
            [2.0, 72.0, -8.0],
            [18.0, 88.0, 8.0],
            42,
            |min, max, except, exclude| {
                assert_eq!(min, [2.0, 72.0, -8.0]);
                assert_eq!(max, [18.0, 88.0, 8.0]);
                assert_eq!(except, 42);
                assert_eq!(exclude, moddedmc_api::abi::ENTITY_NON_LIVING);
                assert_eq!(exclude & moddedmc_api::abi::ENTITY_IS_PLAYER, 0);
                ids.clone()
            },
        );
        assert_eq!(candidates, ids);
        assert_eq!(candidates.len(), 300);
        assert_eq!(candidates.last(), Some(&1000));
        assert_eq!(
            nearest_idle_player(candidates.into_iter().map(|id| {
                let recognized = id == 1000 || id == 1299;
                let distance = match id {
                    1000 => 2.0,
                    1299 => 3.0,
                    _ => 0.5,
                };
                (id, distance, recognized)
            })),
            Some(1000)
        );
    }

    #[test]
    fn invalid_idle_bounds_do_not_query() {
        for (min, max) in [
            ([0.0, f64::NAN, 0.0], [1.0; 3]),
            ([0.0; 3], [1.0, f64::INFINITY, 1.0]),
            ([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3]),
            ([2.0, 0.0, 0.0], [1.0; 3]),
        ] {
            let candidates = idle_player_candidates(min, max, 42, |_, _, _, _| panic!("invalid"));
            assert!(candidates.is_empty());
        }
    }
}
