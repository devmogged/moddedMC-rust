//! DragonFollowOwnerBehaviour: walk first, launch when walking cannot catch up,
//! then return to ground beside the owner instead of hovering indefinitely.
use crate::{
    ENTITIES, MOB_AI, MOBS,
    combat::air::{self, AirPurpose, Point},
    flight::{add, offset},
};
use moddedmc_api::{
    content::World,
    entities::{ENTITY_ALIVE, Entity, EntityView},
    mob_ai::goal_phase,
    tick_count,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

#[derive(Clone, Copy, Default)]
struct Follow {
    anchor: Option<i32>,
    observed: Option<(u64, Point)>,
    air_since: Option<u64>,
    ground_since: Option<u64>,
    owner_air: bool,
    owner_speed: f64,
    ground_progress: Option<(u64, Point, Point, f64)>,
    stalled: u64,
    outpaced: u64,
    takeoff: Option<u64>,
    takeoff_target: Option<Point>,
    flying: bool,
    landing: bool,
    landing_progress: Option<(u64, Point)>,
}

static FOLLOW: LazyLock<Mutex<HashMap<i32, Follow>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn with<T>(f: impl FnOnce(&mut HashMap<i32, Follow>) -> T) -> T {
    f(&mut FOLLOW.lock().unwrap_or_else(PoisonError::into_inner))
}

pub(crate) fn landing(id: i32) -> Option<bool> {
    with(|all| all.get(&id).filter(|s| s.flying).map(|s| s.landing))
}

pub(crate) fn taking_off(id: i32) -> bool {
    with(|all| {
        all.get(&id).is_some_and(|s| {
            s.flying
                && s.takeoff
                    .is_some_and(|t| tick_count().saturating_sub(t) < 20)
        })
    })
}

pub(crate) fn forget(id: i32) {
    with(|all| all.remove(&id));
}

impl Follow {
    fn observe(&mut self, id: i32, position: Point, airborne: bool, now: u64) {
        if self.anchor != Some(id) {
            self.anchor = Some(id);
            self.observed = None;
            self.owner_air = false;
            self.air_since = None;
            self.ground_since = None;
            self.owner_speed = 0.0;
        }
        if let Some((seen, last)) = self.observed {
            let elapsed = now.saturating_sub(seen);
            if elapsed < 4 {
                return;
            }
            let d = offset(position, last);
            self.owner_speed += (d[0].hypot(d[2]) / elapsed as f64 - self.owner_speed) * 0.5;
        }
        self.observed = Some((now, position));
        if airborne {
            self.ground_since = None;
            let start = *self.air_since.get_or_insert(now);
            if now.saturating_sub(start) >= 8 {
                self.owner_air = true;
            }
        } else {
            self.air_since = None;
            let start = *self.ground_since.get_or_insert(now);
            if now.saturating_sub(start) >= 20 {
                self.owner_air = false;
            }
        }
    }

    fn ground_sample(&mut self, position: Point, owner: Point, now: u64) {
        let gap = air::length(offset(owner, position));
        let Some((seen, last, last_owner, last_gap)) = self.ground_progress else {
            self.ground_progress = Some((now, position, owner, gap));
            return;
        };
        let elapsed = now.saturating_sub(seen).min(40);
        if elapsed < 20 {
            return;
        }
        let closed = last_gap - gap;
        if air::length(offset(position, last)) >= 0.75 || closed >= 0.75 {
            self.stalled = 0;
        } else {
            self.stalled += elapsed;
        }
        if air::length(offset(owner, last_owner)) >= 1.0 && closed < 0.25 {
            self.outpaced = (self.outpaced + elapsed).min(80);
        } else {
            self.outpaced = self.outpaced.saturating_sub(elapsed);
        }
        self.ground_progress = Some((now, position, owner, gap));
    }
}

pub(super) fn supported(kind: &str) -> bool {
    matches!(
        kind,
        "saintsdragons:cindervane"
            | "saintsdragons:raevyx"
            | "saintsdragons:ignivorus"
            | "saintsdragons:volitans"
    )
}

fn trigger_distance(kind: &str) -> f64 {
    match kind {
        "saintsdragons:ignivorus" => 20.0,
        "saintsdragons:volitans" => 24.0,
        _ => 30.0,
    }
}

fn anchor_airborne(world: World<'_>, anchor: EntityView, wet: bool, id: i32) -> bool {
    !anchor.on_ground
        && !wet
        && (crate::flight::active(id)
            || crate::rider_flight::airborne(id, tick_count())
            || air::above_floor(world, anchor.position, 4.0))
}

pub(super) fn follow(
    phase: u32,
    world: World<'_>,
    mob: Entity<'_>,
    owner_id: i32,
    kind: &str,
) -> bool {
    if phase == goal_phase::STOP {
        if landing(mob.id()).is_some() {
            air::stop(mob);
            crate::landing::forget(mob.id());
        }
        forget(mob.id());
        return false;
    }
    let (Some(ai), Some(entities), Some(mobs), Some(view), Some(body)) = (
        MOB_AI.get(),
        ENTITIES.get(),
        MOBS.get(),
        mob.view(),
        mob.body(),
    ) else {
        return false;
    };
    if crate::breed::in_love(mob)
        || mob.vehicle().is_some()
        || !mobs.passengers(mob).is_empty()
        || ai.target(mob).is_some()
        || mob.flags() & ENTITY_ALIVE == 0
        || crate::roost::sleep_clip(mob.id()).is_some()
        || mob
            .water_contact()
            .is_some_and(|(water, eyes, lava)| water || eyes || lava)
    {
        return false;
    }
    if entities.with_entity(world, owner_id, |e| e.flags() & ENTITY_ALIVE != 0) != Some(true) {
        return false;
    }
    let Some(anchor) = crate::combat_volitans::water::anchor(world, owner_id) else {
        return false;
    };
    if anchor.id == mob.id() {
        return false;
    }
    let Some(owner) = entities
        .with_entity(world, anchor.id, |e| e.view())
        .flatten()
    else {
        return false;
    };
    let juvenile = crate::eggs::is_juvenile(mob);
    let width = body.max[0] - body.min[0];
    let height = body.max[1] - body.min[1];
    let mounted = anchor.id != owner_id;
    let (start, stop) = if mounted {
        let clear = (2.0 + std::f64::consts::SQRT_2 * (width + anchor.width) * 0.5).max(4.0);
        let stop = 8.0_f64.max(clear + 1.25);
        (
            (if juvenile { 10.0_f64 } else { 20.0 })
                .min(12.0)
                .max(stop + 2.5),
            stop,
        )
    } else {
        (if juvenile { 10.0 } else { 20.0 }, 8.0)
    };
    let distance = air::length(offset(owner.position, view.position));
    let raw_air = anchor_airborne(world, owner, anchor.wet, anchor.id);
    let mut state = with(|all| all.get(&mob.id()).copied().unwrap_or_default());
    let airborne = state.flying;
    match phase {
        goal_phase::CAN_START => {
            return airborne
                || (!juvenile && raw_air && (owner.position[1] - view.position[1]).abs() > 4.0)
                || distance > start;
        }
        goal_phase::CONTINUE => return airborne || (!juvenile && raw_air) || distance > stop,
        goal_phase::START => state = Follow::default(),
        goal_phase::TICK => {}
        _ => return false,
    }
    let now = tick_count();
    state.observe(anchor.id, owner.position, raw_air, now);
    if state.flying && view.on_ground && state.takeoff.is_none_or(|t| now.saturating_sub(t) >= 20) {
        state.flying = false;
        state.landing = false;
        state.takeoff = None;
        state.takeoff_target = None;
        state.ground_progress = None;
        state.stalled = 0;
        state.outpaced = 0;
        crate::landing::forget(mob.id());
        air::stop(mob);
    }
    if !state.flying {
        state.ground_sample(view.position, owner.position, now);
        let can_launch = !juvenile && air::takeoff_clear(world, mob, view);
        let launch = can_launch
            && (state.owner_air
                || distance > stop + 2.0
                    && (state.stalled >= 80
                        || distance > trigger_distance(kind).max(stop + 8.0)
                            && state.outpaced >= 80));
        if launch {
            state.flying = true;
            state.takeoff = Some(now);
            state.takeoff_target = Some(add(view.position, [0.0, 8.0, 0.0]));
            state.landing = false;
            ai.stop(mob);
        } else {
            with(|all| all.insert(mob.id(), state));
            return super::ground_follow::follow(phase, world, mob, owner_id);
        }
    }
    let speed = air::flight_speed(mob, kind.trim_start_matches("saintsdragons:"), 0.2) * 4.0;
    let taking_off = state.takeoff.is_some_and(|t| now.saturating_sub(t) < 20);
    let radius = 10.0_f64.max(stop + 4.0).max(width + 4.0);
    let search_distance =
        (trigger_distance(kind) * 1.5).max(12.0_f64.max(width * 3.0) + 24.0 + radius);
    let d = offset(owner.position, view.position);
    let grounded_long = state
        .ground_since
        .is_some_and(|t| now.saturating_sub(t) >= 20);
    let ground_speed = mob
        .attribute_value("minecraft:movement_speed")
        .unwrap_or(0.2)
        * 1.6;
    let can_land = !taking_off
        && !state.owner_air
        && grounded_long
        && d[0].hypot(d[2]) <= search_distance
        && state.owner_speed <= ground_speed * 0.9;
    if can_land {
        let point = crate::landing::choose_owner(world, mob, view, owner.position, stop, radius);
        if point.is_some() {
            let progress = state.landing_progress.get_or_insert((now, view.position));
            if crate::flight::length_squared(offset(view.position, progress.1)) >= 0.25 {
                *progress = (now, view.position);
            }
            if now.saturating_sub(progress.0) <= 100 {
                state.landing = true;
                let motion = crate::landing::motion_to(world, mob, view, point, speed);
                ai.stop(mob);
                mobs.set_no_gravity(mob, true);
                mob.change(&moddedmc_api::entities::EntityChange {
                    mask: moddedmc_api::entities::SET_MOTION,
                    motion,
                    ..Default::default()
                });
                mob.reset_fall_distance();
                with(|all| all.insert(mob.id(), state));
                return false;
            }
            crate::landing::forget(mob.id());
        }
    } else if state.landing {
        crate::landing::forget(mob.id());
        crate::flight_route::forget(mob.id());
    }
    state.landing = false;
    state.landing_progress = None;
    let heading = air::forward(owner.yaw);
    let destination = if taking_off {
        state.takeoff_target.unwrap_or(view.position)
    } else if state.owner_air {
        let y = if mounted {
            anchor.center[1]
        } else {
            owner.position[1] + (anchor.center[1] - owner.position[1]) * 2.0
        };
        [
            owner.position[0] - heading[0] * 3.0,
            y + 2.5 + (now as f64 * 0.2).sin() * 0.3,
            owner.position[2] - heading[2] * 3.0,
        ]
    } else {
        add(
            owner.position,
            [
                -heading[0] * 1.5,
                6.0_f64.max(height * 1.5),
                -heading[2] * 1.5,
            ],
        )
    };
    if let Some(dest) = air::fit(world, mob, view, destination) {
        let catch_up = air::length(offset(dest, view.position)) > 18.0;
        air::steer_flight(
            world,
            mob,
            view,
            dest,
            None,
            speed * if catch_up { 1.35 } else { 1.0 },
            12.0,
            true,
            false,
            1.0,
            AirPurpose::Track,
        );
    } else {
        air::hold(mob);
    }
    with(|all| all.insert(mob.id(), state));
    false
}

#[test]
fn owner_air_observation_has_distinct_takeoff_and_landing_hysteresis() {
    let mut state = Follow::default();
    for now in [0, 4, 8] {
        state.observe(1, [0.0; 3], true, now);
    }
    assert!(state.owner_air);
    for now in [12, 16, 20, 24, 28] {
        state.observe(1, [0.0; 3], false, now);
    }
    assert!(state.owner_air);
    state.observe(1, [0.0; 3], false, 32);
    assert!(!state.owner_air);
}
