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
const WANDER_HORIZONTAL: i64 = 20;
const WANDER_VERTICAL: i64 = 8;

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
        crate::wild::GOAL => crate::wild::goal(phase, world, mob),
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
            entities
                .entities_in(world, min, max, mob.id())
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
    let (speed, interval, attempts) = profile.unwrap_or(if name == crate::ivy::SPECIES {
        (0.6, 120, 1)
    } else {
        (WANDER_SPEED, WANDER_INTERVAL, 1)
    });
    if name == crate::ivy::SPECIES
        && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        && (ai.target(mob).is_some()
            || crate::taming::order_name(mob) != "wander"
            || crate::ivy::underwater(world, mob))
    {
        return false;
    }
    if profile.is_some()
        && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        && (ai.target(mob).is_some()
            || crate::taming::order_name(mob) != "wander"
            || !can_use_ground_navigation(world, mob)
            || crate::breed::in_love(mob)
            || crate::roost::suspends_wandering(world, mob))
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
            let Some(view) = mob.view() else { return false };
            let offset = |range: i64| (random(2 * range as u64 + 1) as i64 - range) as f64;
            let Some(body) = mob.body() else { return false };
            // DefaultRandomPos tries ten offsets per call. Reject unloaded, unsupported or
            // colliding destinations before giving them to the native navigator.
            for _ in 0..attempts {
                let mut best: Option<([f64; 3], u8)> = None;
                for _ in 0..10 {
                    let mut target = [
                        (view.position[0] + offset(WANDER_HORIZONTAL)).floor() + 0.5,
                        (view.position[1] + offset(WANDER_VERTICAL)).floor(),
                        (view.position[2] + offset(WANDER_HORIZONTAL)).floor() + 0.5,
                    ];
                    for _ in 0..=WANDER_VERTICAL {
                        let pos = crate::flight::cell(target);
                        if world.block_solid(pos) != Some(true) {
                            break;
                        }
                        target[1] += 1.0;
                    }
                    let pos = crate::flight::cell(target);
                    let below = moddedmc_api::Pos {
                        y: pos.y - 1,
                        ..pos
                    };
                    if world.face_sturdy(below, 1)
                        && world.fluid_id(pos).as_deref() == Some("minecraft:empty")
                        && crate::roost::allows_wander_target(world, mob, target)
                        && crate::flight_route::box_clear(
                            world,
                            mob,
                            body,
                            view.position,
                            crate::flight::offset(target, view.position),
                        )
                    {
                        // TamableAnimal inherits Animal's grass/brightness preference.
                        let mut state = [0];
                        let grass = world.read(&[below], &mut state)
                            && crate::CONTENT
                                .get()
                                .and_then(|c| c.describe_state(state[0]))
                                .is_some_and(|name| {
                                    name == "minecraft:grass_block"
                                        || name.starts_with("minecraft:grass_block[")
                                });
                        let score = if grass {
                            255
                        } else {
                            world.raw_brightness(pos, 0).unwrap_or(0)
                        };
                        if best.is_none_or(|(_, old)| score > old) {
                            best = Some((target, score));
                        }
                    }
                }
                if let Some((target, _)) = best
                    && crate::roost::allows_wander_target(world, mob, target)
                {
                    targets.insert(
                        mob.id(),
                        WanderTarget {
                            position: target,
                            started: 0,
                        },
                    );
                    return true;
                }
            }
            false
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
                if !can_use_ground_navigation(world, mob)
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
mod tests {
    use super::*;

    #[test]
    fn idle_look_acquires_nearest_recognized_player() {
        let candidates = [(1, 1.0, false), (2, 16.0, true), (3, 9.0, true)];
        assert_eq!(nearest_idle_player(candidates.into_iter()), Some(3));
        assert_eq!(nearest_idle_player([(1, 1.0, false)].into_iter()), None);
    }

    #[test]
    fn ground_navigation_rejects_mounts_flight_death_and_fluids() {
        assert!(ground_eligible(true, false, false, false, false));
        assert!(!ground_eligible(false, false, false, false, false));
        assert!(!ground_eligible(true, true, false, false, false));
        assert!(!ground_eligible(true, false, true, false, false));
        assert!(!ground_eligible(true, false, false, true, false));
        assert!(!ground_eligible(true, false, false, false, true));
    }

    #[test]
    fn ground_arrival_matches_near_and_position_boundaries() {
        let target = [0.0; 3];
        assert_eq!(near_ground_radius(1.0), 1.5);
        assert_eq!(near_ground_radius(8.0), 6.0);
        assert!(ground_arrived([6.0, 0.0, 0.0], target, 6.0, false));
        assert!(!ground_arrived([6.0, 0.1, 0.0], target, 6.0, false));
        assert!(ground_arrived([0.75, 1.5, 0.0], target, 0.75, true));
        assert!(!ground_arrived([0.0, -1.0, 0.0], target, 0.75, true));
        assert!(!ground_arrived([0.0, 1.501, 0.0], target, 0.75, true));
        assert!(ground_arrived([0.05, 0.0, 0.0], target, 0.0, false));
    }

    #[test]
    fn sweep_releases_departed_mob_state_but_keeps_recent_goals() {
        const DEPARTED: i32 = 1;
        const ACTIVE: i32 = 2;
        *SEEN.lock().unwrap() = Some(HashMap::from([(DEPARTED, 200), (ACTIVE, 599)]));
        *LOOKS.lock().unwrap() = Some(HashMap::from([
            (DEPARTED, Look::default()),
            (ACTIVE, Look::default()),
        ]));
        *WANDER_TARGETS.lock().unwrap() = Some(HashMap::from([
            (
                DEPARTED,
                WanderTarget {
                    position: [1.0; 3],
                    started: 200,
                },
            ),
            (
                ACTIVE,
                WanderTarget {
                    position: [2.0; 3],
                    started: 599,
                },
            ),
        ]));

        sweep(599);
        assert!(seen(DEPARTED));
        sweep(600);
        assert!(!seen(DEPARTED));
        assert!(seen(ACTIVE));
        assert_eq!(LOOKS.lock().unwrap().as_ref().unwrap().len(), 1);
        assert!(
            LOOKS
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .contains_key(&ACTIVE)
        );
        assert_eq!(WANDER_TARGETS.lock().unwrap().as_ref().unwrap().len(), 1);
        assert!(
            WANDER_TARGETS
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .contains_key(&ACTIVE)
        );
        sweep(1000);
        assert!(!seen(ACTIVE));
        assert!(LOOKS.lock().unwrap().as_ref().unwrap().is_empty());
        assert!(WANDER_TARGETS.lock().unwrap().as_ref().unwrap().is_empty());
    }
}
