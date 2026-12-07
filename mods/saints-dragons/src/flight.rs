//! Autonomous flight for adult wild dragons.

#[path = "flight_raevyx.rs"]
mod raevyx;

pub(crate) use raevyx::FlightSpace;

pub(crate) fn corridor_clear(
    world: World<'_>,
    mut body: EntityBody,
    at: [f64; 3],
    from: [f64; 3],
    to: [f64; 3],
) -> bool {
    let shift = offset(from, at);
    body.min = add(body.min, shift);
    body.max = add(body.max, shift);
    raevyx::corridor(world, body, from, to)
}

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    Pos,
    content::World,
    entities::{Entity, EntityBody, EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW},
    mob_ai::goal_phase,
    tick_count,
};

use crate::{MOB_AI, MOBS, ai::random, taming};

pub const GOAL: u64 = 7;
const CRUISE_SPEED: f64 = 1.25;
const CLEARANCE: i32 = 8;
const CRUISE_HEIGHT: f64 = 10.0;
const CRUISE_RADIUS: f64 = 16.0;
const LANDING_COOLDOWN: u64 = 40;

struct Flight {
    home: [f64; 3],
    heading: f64,
    start: u64,
    landing: bool,
    takeoff: bool,
    released: bool,
    cruise: Option<raevyx::Cruise>,
}

#[derive(Default)]
struct FlightState {
    active: Option<Flight>,
    retry: u64,
    last_landing: u64,
    pending: Option<raevyx::Cruise>,
    cindervane_weather: Option<(bool, bool)>,
    space: raevyx::FlightSpace,
}

impl FlightState {
    fn clear_for_water(&mut self) -> bool {
        self.pending = None;
        self.active.take().is_some()
    }
}

#[test]
fn ignivorus_water_handoff_clears_autonomous_flight() {
    let mut state = FlightState {
        active: Some(Flight {
            home: [0.0; 3],
            heading: 0.0,
            start: 0,
            landing: true,
            takeoff: false,
            released: true,
            cruise: None,
        }),
        ..Default::default()
    };
    assert!(state.clear_for_water());
    assert!(state.active.is_none());
    assert!(!state.clear_for_water());
}

static FLIGHTS: Mutex<Option<HashMap<i32, FlightState>>> = Mutex::new(None);

const CINDER_FLIGHT: &str = "saintsdragons:cindervane_flight";

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct CinderFlight {
    flying: bool,
    takeoff: bool,
    hovering: bool,
    landing: bool,
    time_flying: i32,
}

impl CinderFlight {
    fn load(mob: Entity<'_>) -> Self {
        mob.data(CINDER_FLIGHT)
            .and_then(|data| fastnbt::from_bytes(&data).ok())
            .unwrap_or_default()
    }

    fn save(self, mob: Entity<'_>) {
        if let Ok(data) = fastnbt::to_bytes(&self) {
            mob.set_data(CINDER_FLIGHT, &data);
        }
    }

    // RideableDragonBase.loadRideableData cancels both transient phases.
    fn restored(mut self) -> Self {
        self.takeoff = false;
        self.landing = false;
        self
    }

    fn tick(mut self, dry_ground: bool, previous_time: i32) -> Self {
        if dry_ground && !self.takeoff {
            self.flying = false;
            self.landing = false;
        }
        self.time_flying = if self.flying {
            previous_time.wrapping_add(1)
        } else {
            0
        };
        self
    }
}

pub(crate) fn cinder_on_load(mob: Entity<'_>) {
    let saved = CinderFlight::load(mob).restored();
    if let Some(mobs) = MOBS.get() {
        if saved.flying && mobs.passengers(mob).is_empty() {
            released(mob);
        }
        mobs.set_no_gravity(mob, saved.flying || saved.hovering);
    }
    saved.save(mob);
}

pub(crate) fn cinder_tick(mob: Entity<'_>) {
    let (Some(view), Some(mobs)) = (mob.view(), MOBS.get()) else {
        return;
    };
    let now = tick_count();
    let previous = CinderFlight::load(mob);
    let autonomous = landing(mob.id());
    let rider_clip = crate::rider_flight::visual_clip(mob.id(), now);
    let flying = autonomous.is_some()
        || crate::rider_flight::airborne(mob.id(), now)
        || crate::combat::cindervane_combat_air(mob);
    let takeoff = autonomous_takeoff(mob.id()) || rider_clip == Some("takeoff");
    let hovering = rider_clip == Some("fly_idle");
    let wet = mob.water_contact().is_some_and(|(water, _, _)| water);
    let current = CinderFlight {
        flying,
        takeoff,
        hovering,
        landing: autonomous == Some(true) || rider_clip == Some("landing"),
        time_flying: 0,
    }
    .tick(view.on_ground && !wet, previous.time_flying);
    if current.flying {
        mob.reset_fall_distance();
    }
    if previous != current {
        current.save(mob);
    }
    if previous.flying && !current.flying && view.on_ground && !wet {
        mobs.set_no_gravity(mob, false);
    }
}

#[test]
fn cindervane_flight_save_round_trip_cancels_transient_phases() {
    for (takeoff, landing) in [(true, false), (false, true), (false, false)] {
        let saved = CinderFlight {
            flying: true,
            takeoff,
            hovering: true,
            landing,
            time_flying: 271,
        };
        let bytes = fastnbt::to_bytes(&saved).unwrap();
        let loaded: CinderFlight = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(loaded, saved);
        let restored = loaded.restored();
        assert!(restored.flying && restored.hovering);
        assert!(!restored.takeoff && !restored.landing);
        assert_eq!(restored.tick(false, restored.time_flying).time_flying, 272);
        assert_eq!(restored.tick(true, restored.time_flying).time_flying, 0);
        assert!(!restored.tick(true, restored.time_flying).flying);
    }
}

pub fn forget(id: i32) {
    crate::taming::air_follow::forget(id);
    crate::landing::forget(id);
    crate::flight_route::forget(id);
    if let Some(states) = FLIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        states.remove(&id);
    }
    crate::pack_flight::forget(id);
}

pub fn active(id: i32) -> bool {
    landing(id).is_some()
}

/// Whether autonomous flight is heading back to land, if a flight is active.
pub fn landing(id: i32) -> Option<bool> {
    autonomous_landing(id)
        .or_else(|| crate::taming::air_follow::landing(id))
        .or_else(|| crate::pack_flight::landing(id))
}

pub fn autonomous_landing(id: i32) -> Option<bool> {
    FLIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|states| states.get(&id))
        .and_then(|state| state.active.as_ref())
        .map(|flight| flight.landing && flight.cruise.is_none())
}

pub(crate) fn autonomous_takeoff(id: i32) -> bool {
    if crate::taming::air_follow::taking_off(id) {
        return true;
    }
    FLIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|states| states.get(&id))
        .and_then(|state| state.active.as_ref())
        .is_some_and(|flight| {
            flight.takeoff && !flight.landing && tick_count().saturating_sub(flight.start) < 31
        })
}

pub fn released(mob: Entity<'_>) {
    if let Some(view) = mob.view() {
        FLIGHTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_default()
            .entry(mob.id())
            .or_default()
            .active = Some(Flight {
            home: view.position,
            heading: f64::from(view.yaw).to_radians(),
            start: tick_count(),
            landing: false,
            takeoff: false,
            released: true,
            cruise: None,
        });
    }
}

pub fn released_active(id: i32) -> bool {
    FLIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|states| states.get(&id))
        .and_then(|state| state.active.as_ref())
        .is_some_and(|flight| flight.released)
}

pub fn cell(point: [f64; 3]) -> Pos {
    let [x, y, z] = point.map(|coordinate| coordinate.floor() as i32);
    Pos { x, y, z }
}

pub(crate) fn clear_body(world: World<'_>, body: EntityBody, offset: [f64; 3]) -> bool {
    let min = cell(add(body.min, offset));
    let max = cell(add(body.max.map(|v| v - 1.0e-5), offset));
    (min.x..=max.x).all(|x| {
        (min.y..=max.y).all(|y| {
            (min.z..=max.z).all(|z| {
                world
                    .collision_shape(Pos { x, y, z })
                    .is_some_and(|shape| shape.is_empty())
            })
        })
    })
}

pub fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

pub fn offset(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

pub fn length_squared(v: [f64; 3]) -> f64 {
    v.into_iter().map(|component| component * component).sum()
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(view)) = (MOB_AI.get(), MOBS.get(), mob.view()) else {
        return false;
    };
    let wet_handoff = match mobs.kind(mob) {
        Some("saintsdragons:ignivorus") => crate::combat_ignivorus::wet(world, mob),
        Some("saintsdragons:raevyx") if mobs.passengers(mob).is_empty() => mob
            .water_contact()
            .is_some_and(|(water, _, lava)| water || lava),
        _ => false,
    };
    if wet_handoff {
        let was_flying = FLIGHTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .and_then(|states| states.get_mut(&mob.id()))
            .is_some_and(FlightState::clear_for_water);
        if was_flying {
            crate::flight_route::forget(mob.id());
            crate::landing::forget(mob.id());
            if mobs.passengers(mob).is_empty() {
                ai.stop(mob);
                mobs.set_no_gravity(mob, false);
            }
        }
        return false;
    }
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        && crate::stun::raevyx_stunned(mob)
    {
        return false;
    }
    // AutonomousFlightBehaviour.canUse/ContinueAutonomousFlight. Check before
    // acquiring the flight state lock: sleep goals also consult flight state.
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        && !released_active(mob.id())
        && matches!(
            mobs.kind(mob),
            Some(
                "saintsdragons:cindervane"
                    | "saintsdragons:ignivorus"
                    | "saintsdragons:volitans"
                    | "saintsdragons:raevyx"
            )
        )
        && (crate::breed::in_love(mob)
            || taming::order_name(mob) == "stay"
            || crate::roost::sleep_clip(mob.id()).is_some())
    {
        return false;
    }
    if phase == goal_phase::CAN_START
        && !released_active(mob.id())
        && matches!(
            mobs.kind(mob),
            Some(
                "saintsdragons:ignivorus"
                    | "saintsdragons:volitans"
                    | "saintsdragons:raevyx"
                    | "saintsdragons:cindervane"
            )
        )
        && crate::eggs::is_juvenile(mob)
    {
        return false;
    }
    let now = tick_count();
    let mut flights = FLIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
    let state = flights.get_or_insert_default().entry(mob.id()).or_default();
    let released = state.active.as_ref().is_some_and(|flight| flight.released);
    if !released
        && let Some(species) = mobs
            .kind(mob)
            .and_then(|kind| kind.strip_prefix("saintsdragons:"))
        && matches!(species, "raevyx" | "cindervane" | "ignivorus" | "volitans")
    {
        return raevyx::goal(phase, world, mob, view, state, now, species);
    }
    match phase {
        goal_phase::CAN_START if released => true,
        goal_phase::CAN_START => {
            if !view.on_ground
                || now < state.retry
                || ai.target(mob).is_some()
                || crate::family::protecting(mob.id())
                || crate::cindervane_wild::assigned_follower(mob)
                || taming::is_tamed(mob)
                || world
                    .day_time()
                    .is_none_or(|time| (13000..23000).contains(&time.ticks.rem_euclid(24000)))
            {
                return false;
            }
            state.retry = now + 8;
            if random(40) != 0 {
                return false;
            }
            mob.body().is_some_and(|body| {
                (0..=CLEARANCE).all(|y| clear_body(world, body, [0.0, f64::from(y), 0.0]))
            }) && world.fluid_id(cell(view.position)).as_deref() == Some("minecraft:empty")
        }
        goal_phase::START if released => {
            ai.stop(mob);
            false
        }
        goal_phase::START => {
            state.active = Some(Flight {
                home: view.position,
                heading: f64::from(view.yaw).to_radians(),
                start: now,
                landing: false,
                takeoff: false,
                released: false,
                cruise: None,
            });
            ai.stop(mob);
            false
        }
        goal_phase::CONTINUE => {
            state.active.is_some()
                && (released || !taming::is_tamed(mob))
                && ai.target(mob).is_none()
                && mobs.passengers(mob).is_empty()
        }
        goal_phase::STOP => {
            crate::flight_route::forget(mob.id());
            crate::landing::forget(mob.id());
            if released
                && mobs.kind(mob) == Some("saintsdragons:raevyx")
                && mobs.passengers(mob).is_empty()
            {
                mobs.set_no_gravity(mob, false);
            }
            state.active = None;
            state.retry = now + LANDING_COOLDOWN;
            false
        }
        goal_phase::TICK => {
            if let Some(flight) = state.active.as_mut()
                && !fly(world, mob, view.position, view.on_ground, flight, now)
            {
                state.active = None;
            }
            false
        }
        _ => false,
    }
}

fn fly(
    world: World<'_>,
    mob: Entity<'_>,
    at: [f64; 3],
    grounded: bool,
    flight: &mut Flight,
    now: u64,
) -> bool {
    if flight.released {
        if grounded {
            if let Some(mobs) = MOBS.get()
                && mobs.kind(mob) == Some("saintsdragons:raevyx")
            {
                mobs.set_no_gravity(mob, false);
            }
            return false;
        }
        flight.landing = true;
        mob.reset_fall_distance();
        let Some(view) = mob.view() else { return false };
        return mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: crate::landing::motion(world, mob, view, flight.home, 0.0, CRUISE_SPEED),
            ..EntityChange::default()
        });
    }
    let Some(body) = mob.body() else { return false };
    let age = now.saturating_sub(flight.start);
    if age >= 600 || (flight.landing && grounded) {
        return false;
    }
    // shortcut: orbit a loaded clearing; the original plans longer weather-dependent cruises.
    flight.landing |= age >= 260
        || crate::family::protecting(mob.id())
        || world
            .day_time()
            .is_some_and(|time| (13000..23000).contains(&time.ticks.rem_euclid(24000)));
    if flight.landing {
        let Some(view) = mob.view() else { return false };
        let motion = crate::landing::motion(world, mob, view, flight.home, 0.0, CRUISE_SPEED);
        return mob.change(&EntityChange {
            mask: SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    let [x, y, z] = flight.home;
    let altitude = y + CRUISE_HEIGHT;
    let goal = if age < 24 {
        [x, altitude, z]
    } else {
        let point = [
            x - flight.heading.sin() * CRUISE_RADIUS,
            altitude,
            z + flight.heading.cos() * CRUISE_RADIUS,
        ];
        if length_squared(offset(point, at)) <= 9.0 {
            flight.heading += std::f64::consts::FRAC_PI_2;
        }
        point
    };
    let waypoint = crate::flight_route::waypoint(world, mob, at, goal, false);
    let [dx, dy, dz] = offset(waypoint, at);
    let horizontal = dx.hypot(dz).max(CRUISE_SPEED);
    let motion = [
        dx / horizontal * CRUISE_SPEED,
        dy.clamp(-0.42, 0.45),
        dz / horizontal * CRUISE_SPEED,
    ];
    let motion = if motion[1] >= 0.0 && !clear_body(world, body, motion) {
        // Wait for a confirmed detour instead of abandoning the flight.
        crate::flight_route::blocked(mob.id());
        [0.0, 0.08, 0.0]
    } else if motion[1] < 0.0 && !clear_body(world, body, [motion[0], 0.0, motion[2]]) {
        crate::flight_route::blocked(mob.id());
        [0.0, motion[1], 0.0]
    } else {
        motion
    };
    let yaw = if dx.hypot(dz) > 0.1 {
        dz.atan2(dx).to_degrees() as f32 - 90.0
    } else {
        flight.heading.to_degrees() as f32
    };
    mob.change(&EntityChange {
        mask: SET_MOTION | SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        ..EntityChange::default()
    });
    true
}
