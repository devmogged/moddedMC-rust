//! Mounted flight throttle and momentum from Saint's Dragons 0.9.88.
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

#[derive(Clone, Copy)]
struct Settings {
    base: f64,
    sprint: f64,
    acceleration: f64,
    dive_multiplier: f64,
    dive_acceleration: f64,
    strafe: f64,
    drag: f64,
    ascend: f64,
    descend: f64,
    limit: f64,
}

fn settings(kind: &str) -> Option<Settings> {
    let (
        base,
        sprint,
        acceleration,
        dive_multiplier,
        dive_acceleration,
        strafe,
        drag,
        ascend,
        descend,
        limit,
    ) = match kind {
        "saintsdragons:raevyx" => (2.0, 3.0, 0.45, 3.0, 0.35, 0.5, 0.5, 1.2, 1.0, 1.5),
        "saintsdragons:ignivorus" => (
            0.35 * 3.95,
            0.35 * 4.75,
            0.35,
            2.0,
            0.30,
            0.5,
            0.5,
            0.45,
            1.0,
            1.5,
        ),
        crate::CINDERVANE => (
            0.60 * 3.0,
            0.60 * 4.0,
            0.35,
            2.75,
            0.30,
            0.4,
            0.45,
            0.45,
            0.85,
            1.2,
        ),
        _ => return None,
    };
    Some(Settings {
        base,
        sprint,
        acceleration,
        dive_multiplier,
        dive_acceleration,
        strafe,
        drag,
        ascend,
        descend,
        limit,
    })
}

#[derive(Default)]
pub(crate) struct Throttle {
    speed: f64,
    hold: u8,
}

impl Throttle {
    fn tick(
        &mut self,
        p: Settings,
        input: bool,
        forward: bool,
        intensity: f64,
        sprint: bool,
    ) -> f64 {
        self.hold = self.hold.saturating_sub(1);
        let base = if sprint { p.sprint } else { p.base };
        let max = base.max(p.sprint) * p.dive_multiplier;
        let mut speed = self.speed.clamp(0.0, max);
        if !input {
            self.speed = (speed - p.drag).max(0.0);
            return self.speed;
        }
        if speed <= 0.0 {
            speed = base;
        } else if speed < base {
            speed += (base - speed) * p.acceleration;
        }
        if forward && intensity > 0.0 {
            self.hold = 60;
            let cap = base + (max - base) * intensity;
            if speed < cap {
                speed = cap.min(speed + base * p.dive_acceleration * 0.16 * intensity);
            }
        } else if speed > base {
            if !(forward && self.hold > 0) {
                speed = base.max(speed - base * 0.035);
            }
        } else if !sprint {
            speed = (speed - base * 0.025).max(0.0);
        }
        self.speed = speed.clamp(0.0, max);
        self.speed
    }
}

#[derive(Default)]
struct Session {
    rider: i32,
    tick: u64,
    throttle: Throttle,
    airborne: bool,
    ascend_down: bool,
    diving: bool,
    water_flight: WaterFlight,
    takeoff_until: u64,
    fall_recovery_until: u64,
    last_landing: Option<u64>,
    landing_lock_until: u64,
    airborne_ticks: u32,
    landing_blend_until: u64,
    roll_landing: bool,
    idle: bool,
    roll: Roll,
    raevyx_pitch: RiderPitch,
}

impl Session {
    fn begin(rider: i32, tick: u64, grounded: bool, wet: bool) -> Self {
        Self {
            rider,
            tick,
            // Infer the initial aerial state once; later falls are not flight.
            airborne: !grounded && !wet,
            ..Self::default()
        }
    }
}

#[derive(Default)]
struct RiderPitch {
    input: f64,
    angle: f64,
    vertical_smoothing: bool,
}

impl RiderPitch {
    fn tick(&mut self, input: &Input, landing: bool) {
        let vertical = input.up != input.down;
        let releasing = self.vertical_smoothing && !vertical && !input.key_pitch;
        let active = input.raw_forward.abs() > 0.01 || input.raw_strafe.abs() > 0.01;
        let raw = if input.key_pitch || active || vertical {
            -rider_pitch(input, input.key_pitch).to_radians()
        } else {
            0.0
        };
        let (memory, blend) = if vertical || releasing {
            (0.72, 0.24)
        } else {
            (0.20, 0.62)
        };
        if input.key_pitch || active || vertical || releasing {
            self.input = self.input * memory + raw * (1.0 - memory);
        } else {
            self.input = 0.0;
        }
        let target = if landing {
            -35.0_f64.to_radians()
        } else {
            self.input
        };
        self.angle += (target - self.angle) * blend;
        if self.angle.abs() < 0.001 {
            self.angle = 0.0;
        }
        self.vertical_smoothing = vertical
            || self.vertical_smoothing
                && !input.up
                && !input.down
                && (self.angle - target).abs() > 0.01;
    }
}

pub(crate) fn raevyx_pitch(id: i32, now: u64) -> Option<f64> {
    SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .get(&id)
        .filter(|s| s.airborne && now.saturating_sub(s.tick) <= 1)
        .map(|s| s.raevyx_pitch.angle)
}

#[derive(Default)]
pub(crate) struct Roll {
    pub(crate) accumulated: f64,
    pub(crate) smoothed: f64,
}

/// Flight momentum retained on entering water.
#[derive(Default)]
struct WaterFlight {
    ticks: u32,
    budget: f64,
    previous: [f64; 3],
    previous_throttle: f64,
}

impl WaterFlight {
    fn ready(&self, current: [f64; 3]) -> bool {
        self.ticks >= 100
            || (self.ticks >= 55 && self.budget.max(dot(current, current).sqrt()) <= 0.12)
    }

    fn damp(&mut self, current: [f64; 3], throttle: f64, lift: bool) -> [f64; 3] {
        let velocity = if self.ticks == 0 {
            let v = if dot(self.previous, self.previous) > dot(current, current) {
                self.previous
            } else {
                current
            };
            self.budget = dot(v, v).sqrt().max(throttle).max(self.previous_throttle);
            v
        } else if dot(self.previous, self.previous) > 1.0e-5 {
            self.previous
        } else {
            current
        };
        self.ticks += 1;
        let progress = (f64::from(self.ticks) / 100.0).min(1.0);
        let horizontal = 0.99 + (0.96 - 0.99) * progress;
        let vertical = 0.97 + (0.92 - 0.97) * progress;
        let mut damped = [
            velocity[0] * horizontal,
            velocity[1] * vertical,
            velocity[2] * horizontal,
        ];
        self.budget *= 0.98 + (0.965 - 0.98) * progress;
        let cap = self.budget.max(0.06);
        let speed = dot(damped, damped).sqrt();
        if speed > cap && speed > 1.0e-5 {
            damped = damped.map(|v| v * cap / speed);
        }
        if lift {
            damped[1] = damped[1].max(0.32);
        }
        self.previous = damped;
        damped
    }
}

impl Roll {
    // DragonBarrelRollHelper.tick: the actual landing flag takes precedence
    // over the separate altitude-based rider landing blend.
    pub(crate) fn advance(
        &mut self,
        upright: bool,
        landing: bool,
        delta: f64,
        ease: bool,
        blend_altitude: Option<f64>,
    ) {
        if upright {
            *self = Self::default();
            return;
        }
        self.accumulated += delta;
        if landing {
            self.accumulated = 0.0;
        } else if delta == 0.0 && ease {
            let wrap = |v: f64| {
                (v + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI
            };
            self.accumulated = wrap(self.accumulated);
            self.smoothed = wrap(self.smoothed);
            if self.accumulated.abs() > 0.001 {
                let blend = blend_altitude
                    .filter(|v| v.is_finite())
                    .map_or(0.0, |v| 1.0 - (v / 8.0).clamp(0.0, 1.0));
                self.accumulated *= 0.88 + (0.30 - 0.88) * blend;
                if self.accumulated.abs() < 0.005 {
                    self.accumulated = 0.0;
                }
            }
        }
        self.smoothed += (self.accumulated - self.smoothed) * 0.04;
    }

    fn tick(
        &mut self,
        kind: &str,
        input: &Input,
        flying: bool,
        landing: bool,
        blend: bool,
        enabled: bool,
    ) {
        let raevyx = kind == "saintsdragons:raevyx";
        let ignivorus = kind == "saintsdragons:ignivorus";
        let allowed = enabled && (flying || (!raevyx && !ignivorus)) && (raevyx || !input.wet);
        let active = allowed && input.raw_forward > 0.1 && input.raw_strafe.abs() > 0.1;
        let speed = if ignivorus { 0.235 } else { 0.275 };
        self.advance(
            input.grounded || (!raevyx && input.wet) || (raevyx && !allowed),
            landing,
            if active {
                input.raw_strafe * speed
            } else {
                0.0
            },
            flying && input.raw_strafe.abs() <= 0.05,
            blend.then_some(input.terrain_altitude),
        );
    }
}

static SESSIONS: Mutex<Option<HashMap<i32, Session>>> = Mutex::new(None);

pub(crate) fn forget(id: i32) {
    if let Some(sessions) = SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        sessions.remove(&id);
    }
}

pub(crate) fn hold_locked(kind: &str, id: i32, rider: i32, now: u64, grounded: bool, wet: bool) {
    let mut lock = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let session = lock
        .get_or_insert_with(HashMap::new)
        .entry(id)
        .or_insert_with(|| Session::begin(rider, now, grounded, wet));
    if session.rider != rider || now.saturating_sub(session.tick) > 1 {
        *session = Session::begin(rider, now, grounded, wet);
    } else {
        session.throttle.hold = session
            .throttle
            .hold
            .saturating_sub((now - session.tick) as u8);
        session.tick = now;
        session.diving = false;
        // Only Raevyx substitutes canBarrelRoll for the helper's ridden flag.
        // Ignivorus and Cindervane keep easing the visible roll toward its target.
        session.roll.advance(
            grounded || wet || kind == "saintsdragons:raevyx",
            session.roll_landing,
            0.0,
            false,
            None,
        );
        if grounded || wet {
            session.roll_landing = false;
        }
    }
}

pub(crate) fn dive_hold(id: i32, now: u64) -> u8 {
    let lock = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    lock.as_ref()
        .and_then(|sessions| sessions.get(&id))
        .filter(|session| session.airborne && now.saturating_sub(session.tick) <= 1)
        .map_or(0, |session| session.throttle.hold.saturating_sub(1))
}

// The source disables the normal flight blend during takeoff and the short
// landing blend, and requests the idle pose immediately when input stops.
pub(crate) fn visual_clip(id: i32, now: u64) -> Option<&'static str> {
    let lock = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let session = lock.as_ref()?.get(&id)?;
    if now.saturating_sub(session.tick) > 1 {
        return None;
    }
    if now < session.landing_lock_until {
        Some("landed")
    } else if !session.airborne {
        None
    } else if now < session.takeoff_until {
        Some("takeoff")
    } else if now < session.landing_blend_until {
        Some("landing")
    } else if session.idle {
        Some("fly_idle")
    } else {
        None
    }
}

pub(crate) fn roll(id: i32, now: u64) -> f64 {
    let lock = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    lock.as_ref()
        .and_then(|sessions| sessions.get(&id))
        .filter(|session| now.saturating_sub(session.tick) <= 1)
        .map_or(0.0, |session| session.roll.smoothed)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(v: [f64; 3]) -> [f64; 3] {
    let len = dot(v, v).sqrt();
    if len < 1.0e-8 {
        [0.0; 3]
    } else {
        v.map(|x| x / len)
    }
}
fn steer(current: [f64; 3], to: [f64; 3], yaw: f64, speed: f64, turn: f64) -> [f64; 3] {
    let from = norm(current);
    let d = dot(from, to).clamp(-1.0, 1.0);
    if dot(current, current) < 1.0e-8 || d > 0.9999 {
        return to.map(|x| x * speed);
    }
    let mut axis = cross(from, to);
    if dot(axis, axis) < 1.0e-8 {
        axis = cross(from, [-yaw.sin(), 0.0, yaw.cos()]);
        if dot(axis, axis) < 1.0e-8 {
            axis = [1.0, 0.0, 0.0];
        }
    }
    let axis = norm(axis);
    let angle = d.acos() * turn;
    let (s, c) = angle.sin_cos();
    let perpendicular = cross(axis, from);
    let projection = dot(axis, from) * (1.0 - c);
    norm(std::array::from_fn(|i| {
        from[i] * c + perpendicular[i] * s + axis[i] * projection
    }))
    .map(|x| x * speed)
}

#[derive(Default)]
pub(crate) struct Input {
    pub strafe: f64,
    pub forward: f64,
    pub yaw: f64,
    pub pitch: f64,
    pub sprint: bool,
    pub up: bool,
    pub down: bool,
    pub grounded: bool,
    pub launch_clear: bool,
    pub near_terrain: bool,
    pub terrain_altitude: f64,
    pub raw_forward: f64,
    pub raw_strafe: f64,
    pub wet: bool,
    pub submerged: bool,
    pub key_pitch: bool,
    pub flight_speed: Option<f64>,
}

pub(crate) fn motion(
    kind: &str,
    mob: i32,
    rider: i32,
    now: u64,
    current: [f64; 3],
    mut input: Input,
    recovery_fall_distance: Option<f32>,
) -> Option<[f64; 3]> {
    let mut p = settings(kind)?;
    if let Some(speed) = input.flight_speed {
        match kind {
            "saintsdragons:ignivorus" => {
                p.base = speed * 3.95;
                p.sprint = speed * 4.75;
            }
            "saintsdragons:raevyx" => {
                p.base = speed * 4.0;
                p.sprint = speed * 6.0;
            }
            crate::CINDERVANE => {
                p.base = speed * 3.0;
                p.sprint = speed * 4.0;
            }
            _ => {}
        }
    }
    let mut lock = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let sessions = lock.get_or_insert_with(HashMap::new);
    // Entries are transient, and input from a different or interrupted ride cannot inherit momentum.
    if now.is_multiple_of(100) {
        sessions.retain(|_, s| now.saturating_sub(s.tick) <= 1);
    }
    let session = sessions
        .entry(mob)
        .or_insert_with(|| Session::begin(rider, now, input.grounded, input.wet));
    if session.rider != rider || now.saturating_sub(session.tick) > 1 {
        *session = Session::begin(rider, now, input.grounded, input.wet);
    }
    session.tick = now;
    session.diving = false;
    if input.grounded || input.wet || now < session.takeoff_until {
        session.raevyx_pitch = RiderPitch::default();
    }
    if input.grounded {
        session.roll = Roll::default();
        session.roll_landing = false;
    }
    let (duration, cooldown, initial, boost, minimum, requires_up) = match kind {
        "saintsdragons:raevyx" => (29, 5, 0.55, p.ascend, f64::NEG_INFINITY, false),
        "saintsdragons:ignivorus" => (27, 0, 0.25, p.ascend * 0.65, 0.20, true),
        _ => (23, 0, 0.55, p.ascend * 0.85, 0.45, false),
    };
    let mut current = current;
    if input.grounded && session.airborne && now >= session.takeoff_until && !input.wet {
        session.airborne = false;
        session.last_landing = Some(now);
        session.throttle = Throttle::default();
        if now < session.landing_blend_until || (session.airborne_ticks >= 2 && current[1] <= 0.15)
        {
            // Species onRiderLanded callbacks lock controls during touchdown.
            session.landing_lock_until = now
                + match kind {
                    "saintsdragons:raevyx" => 30,
                    "saintsdragons:ignivorus" => 13,
                    _ => 34,
                };
        }
        session.airborne_ticks = 0;
        session.landing_blend_until = 0;
    }
    if now < session.landing_lock_until {
        session.ascend_down = false;
        return Some(if kind == "saintsdragons:raevyx" {
            [0.0; 3]
        } else {
            [0.0, current[1].min(0.0), 0.0]
        });
    }
    let takeoff_pressed = input.up && !session.ascend_down;
    session.ascend_down = input.up;
    let raevyx = kind == "saintsdragons:raevyx";
    // All three controllers share RideableFlyingDragon's water-flight handoff.
    if input.wet {
        session.roll_landing = false;
        if !raevyx {
            session.roll = Roll::default();
        }
        if kind != crate::CINDERVANE {
            session.landing_blend_until = 0;
            session.airborne_ticks = 0;
        }
        if session.airborne && now >= session.takeoff_until {
            if !session.water_flight.ready(current) {
                let lift = input.up
                    || (input.forward > 0.01
                        && !input.key_pitch
                        && biased_pitch(input.pitch, input.forward, input.up, input.down) < -10.0);
                let damped = session
                    .water_flight
                    .damp(current, session.throttle.speed, lift);
                session.throttle.speed = dot(damped, damped)
                    .sqrt()
                    .min(session.water_flight.budget.max(0.06));
                session.throttle.hold = 0;
                if raevyx {
                    session.roll.tick(
                        kind,
                        &input,
                        session.airborne,
                        false,
                        false,
                        crate::config::gameplay("barrelRollEnabled"),
                    );
                }
                return Some(damped);
            }
            session.airborne = false;
            session.airborne_ticks = 0;
            session.takeoff_until = 0;
            session.fall_recovery_until = 0;
            session.landing_blend_until = 0;
            session.throttle = Throttle::default();
            session.roll = Roll::default();
            session.water_flight = WaterFlight::default();
        }
        if !session.airborne && input.up && !input.submerged && input.launch_clear {
            session.airborne = true;
            session.takeoff_until = now + duration;
            session.fall_recovery_until = 0;
            current[1] = current[1].max(0.45);
        }
        // Swimming uses the ground-scaled rider input, including reverse movement.
        let mut swim_input = input;
        if !session.airborne {
            swim_input.strafe =
                swim_input.raw_strafe * if kind == crate::CINDERVANE { 0.4 } else { 0.5 };
            swim_input.forward = swim_input.raw_forward
                * if kind == crate::CINDERVANE { 0.7 } else { 0.9 }
                * if swim_input.raw_forward < 0.0 {
                    0.5
                } else {
                    1.0
                };
        }
        return Some(rider_swim(current, &swim_input, session.airborne));
    }
    if !session.airborne {
        // DragonFallRecovery.canRecoverTakeoffFromFall and
        // RideableFlyingDragon.applyRiderVerticalInput: held ascend can
        // recover a dry fall without the standard ground takeoff clearance.
        if matches!(
            kind,
            crate::CINDERVANE | "saintsdragons:raevyx" | "saintsdragons:ignivorus"
        ) && input.up
            && !input.grounded
            && !input.wet
            && recovery_fall_distance.is_some_and(|distance| distance >= 1.0 || current[1] <= -0.08)
        {
            session.airborne = true;
            session.takeoff_until = now + 20;
            session.fall_recovery_until = session.takeoff_until;
            current[1] = current[1].max(0.11);
            input.down = false;
        } else if takeoff_pressed
            && input.launch_clear
            && input.grounded
            && session
                .last_landing
                .is_none_or(|last| now.saturating_sub(last) >= cooldown)
        {
            session.airborne = true;
            session.takeoff_until = now + duration;
            session.fall_recovery_until = 0;
            current[1] = current[1].max(initial);
        } else {
            session.roll.tick(
                kind,
                &input,
                false,
                false,
                false,
                crate::config::gameplay("barrelRollEnabled"),
            );
            return None;
        }
    }
    if !input.grounded {
        session.airborne_ticks = session.airborne_ticks.saturating_add(1);
    } else {
        session.airborne_ticks = 0;
    }
    if !input.grounded
        && now >= session.takeoff_until
        && input.near_terrain
        && (input.down || (!input.key_pitch && input.pitch > 30.0))
    {
        session.landing_blend_until = now + if kind == crate::CINDERVANE { 3 } else { 5 };
    }
    // IgnivorusRiderController sets the actual landing flag when descending
    // within four blocks, and clears it on touchdown (not on key release).
    if kind == "saintsdragons:ignivorus"
        && !input.grounded
        && now >= session.takeoff_until
        && input.near_terrain
        && input.down
    {
        session.roll_landing = true;
    }
    session.idle =
        input.forward.abs() <= 0.01 && input.strafe.abs() <= 0.01 && !input.up && !input.down;
    session.roll.tick(
        kind,
        &input,
        session.airborne,
        session.roll_landing,
        now < session.landing_blend_until,
        crate::config::gameplay("barrelRollEnabled"),
    );
    let recovering = now < session.fall_recovery_until;
    let takeoff = (now < session.takeoff_until && !recovering && (!requires_up || input.up))
        .then_some((boost, minimum));
    let key_pitch = input.key_pitch;
    let flying = !input.grounded;
    session.diving = rider_diving(&input);
    let raevyx_landing = now < session.landing_blend_until;
    if raevyx && flying && !input.wet && now >= session.takeoff_until {
        session.raevyx_pitch.tick(&input, raevyx_landing);
    }
    let mut velocity =
        velocity_with_pitch_mode(p, &mut session.throttle, current, input, takeoff, key_pitch);
    if recovering {
        // DragonTakeoff sustains its own lift floor, without the rider's
        // standard ground-takeoff boost.
        velocity[1] = velocity[1].max(0.11);
    }
    if raevyx {
        velocity = raevyx_flight_physics(velocity, flying, raevyx_landing);
    }
    session.water_flight = WaterFlight {
        previous: velocity,
        previous_throttle: session.throttle.speed,
        ..WaterFlight::default()
    };
    Some(velocity)
}

fn raevyx_flight_physics(mut velocity: [f64; 3], flying: bool, landing: bool) -> [f64; 3] {
    if flying && !landing && velocity[1] < 0.0 {
        velocity[1] *= 0.6;
    }
    velocity
}

#[test]
fn raevyx_key_pitch_follows_vertical_keys_and_ignores_mouse_pitch() {
    let input = Input {
        key_pitch: true,
        pitch: 80.0,
        up: true,
        ..Input::default()
    };
    let mut pitch = RiderPitch::default();
    pitch.tick(&input, false);
    assert!((pitch.angle - 25_f64.to_radians() * 0.28 * 0.24).abs() < 1e-10);
    pitch.tick(&Input { up: false, ..input }, false);
    assert!(pitch.angle > 0.0 && pitch.angle < 25_f64.to_radians());
    let mut idle = RiderPitch::default();
    idle.tick(&Input { up: false, ..input }, false);
    assert_eq!(idle.angle, 0.0);
}

#[test]
fn raevyx_rider_descent_is_damped_only_outside_landing() {
    let falling = [2.0, -3.0, 4.0];
    let damped = raevyx_flight_physics(falling, true, false);
    assert!((damped[1] + 1.8).abs() < 1e-9);
    assert!((damped[0] - 2.0).abs() < 1e-9);
    assert!((damped[2] - 4.0).abs() < 1e-9);
    assert_eq!(raevyx_flight_physics(falling, true, true), falling);
    assert_eq!(raevyx_flight_physics(falling, false, false), falling);
    let rising = [2.0, 3.0, 4.0];
    assert_eq!(raevyx_flight_physics(rising, true, false), rising);
}

fn rider_swim(current: [f64; 3], input: &Input, breaching: bool) -> [f64; 3] {
    let speed = 0.4 * if input.sprint { 1.3 } else { 1.0 };
    let (sin, cos) = input.yaw.to_radians().sin_cos();
    let desired = [
        (input.strafe * cos - input.forward * sin) * speed * 0.6,
        0.0,
        (input.forward * cos + input.strafe * sin) * speed * 0.6,
    ];
    let mut next = std::array::from_fn(|i| {
        (current[i] + (desired[i] - current[i]) * 0.15) * if i == 1 { 0.92 } else { 0.88 }
    });
    next[1] = if input.up && breaching {
        current[1].max(next[1] + 0.08)
    } else if input.up {
        (next[1] + 0.08).min(speed * 0.6)
    } else if input.down {
        (next[1] - 0.12).max(-speed * 0.8)
    } else {
        next[1] - 0.03
    };
    next
}

pub(crate) fn landing_locked(id: i32, now: u64) -> bool {
    SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|sessions| sessions.get(&id))
        .is_some_and(|s| now.saturating_sub(s.tick) <= 1 && now < s.landing_lock_until)
}

pub(crate) fn landed_this_tick(id: i32, now: u64) -> bool {
    SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|sessions| sessions.get(&id))
        .is_some_and(|s| s.last_landing == Some(now) && now < s.landing_lock_until)
}

/// DragonRiderFlightController owns both displacement and velocity during mounted flight.
pub(crate) fn travel(
    _: moddedmc_api::content::World<'_>,
    mob: moddedmc_api::entities::Entity<'_>,
    _: [f64; 3],
) -> bool {
    let Some(mobs) = crate::MOBS.get() else {
        return false;
    };
    if !airborne(mob.id(), moddedmc_api::tick_count()) || mobs.passengers(mob).is_empty() {
        return false;
    }
    let Some(view) = mob.view() else { return false };
    mob.move_by(view.motion);
    mob.change(&moddedmc_api::abi::EntityChange {
        mask: moddedmc_api::abi::SET_MOTION,
        motion: view.motion,
        ..Default::default()
    });
    true
}

pub(crate) fn airborne(id: i32, now: u64) -> bool {
    SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|sessions| sessions.get(&id))
        .is_some_and(|s| now.saturating_sub(s.tick) <= 1 && s.airborne)
}

pub(crate) fn diving(id: i32, now: u64) -> bool {
    SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|sessions| sessions.get(&id))
        .is_some_and(|s| now.saturating_sub(s.tick) <= 1 && s.airborne && s.diving)
}

fn rider_diving(input: &Input) -> bool {
    !input.key_pitch
        && input.forward > 0.01
        && biased_pitch(input.pitch, input.forward, input.up, input.down) > 30.0
}

/// Volitans uses the same throttle and dive controller without a flight boost.
pub(crate) fn volitans_velocity(
    throttle: &mut Throttle,
    current: [f64; 3],
    input: Input,
    flight_speed: f64,
    key_pitch: bool,
) -> [f64; 3] {
    let p = Settings {
        base: flight_speed * 4.0,
        sprint: flight_speed * 5.0,
        acceleration: 0.35,
        dive_multiplier: 2.75,
        dive_acceleration: 0.30,
        strafe: 0.4,
        drag: 0.5,
        ascend: 0.45,
        descend: 0.85,
        limit: 1.5,
    };
    velocity_with_pitch_mode(p, throttle, current, input, None, key_pitch)
}

fn rider_pitch(i: &Input, key_pitch: bool) -> f64 {
    if key_pitch {
        if i.up {
            -25.0
        } else if i.down {
            25.0
        } else {
            0.0
        }
    } else {
        biased_pitch(i.pitch, i.forward, i.up, i.down)
    }
}

fn velocity_with_pitch_mode(
    p: Settings,
    throttle: &mut Throttle,
    current: [f64; 3],
    i: Input,
    takeoff: Option<(f64, f64)>,
    key_pitch: bool,
) -> [f64; 3] {
    let pitch_degrees = rider_pitch(&i, key_pitch);
    let pitch = pitch_degrees.to_radians();
    let yaw = i.yaw.to_radians();
    let active = i.forward.abs() > 0.01 || i.strafe.abs() > 0.01;
    let intensity = ((pitch_degrees - 30.0) / 40.0).clamp(0.0, 1.0);
    let diving = i.forward > 0.01 && intensity > 0.0;
    let speed = throttle.tick(p, active, i.forward > 0.01, intensity, i.sprint);
    let target = [
        -yaw.sin() * pitch.cos() * i.forward + yaw.cos() * i.strafe * p.strafe,
        if key_pitch {
            0.0
        } else {
            -pitch.sin() * i.forward * 1.35
        },
        yaw.cos() * pitch.cos() * i.forward + yaw.sin() * i.strafe * p.strafe,
    ];
    let mut pulling_up = false;
    let mut v = if active && dot(target, target) > 0.0001 {
        let to = norm(target);
        let acceleration = if diving {
            p.dive_acceleration
        } else {
            p.acceleration
        };
        pulling_up = !diving && i.forward > 0.01 && to[1] > 0.01 && throttle.hold > 0;
        if pulling_up {
            let preserved = dot(current, current)
                .sqrt()
                .max(speed)
                .min(p.base.max(p.sprint) * p.dive_multiplier);
            steer(current, to, yaw, preserved, acceleration)
        } else {
            std::array::from_fn(|j| current[j] + (to[j] * speed - current[j]) * acceleration)
        }
    } else {
        let v = current.map(|x| x * (1.0 - p.drag));
        if dot(v, v) < 0.0001 { [0.0; 3] } else { v }
    };
    if !diving && let Some((boost, minimum)) = takeoff {
        v[1] = (v[1] + boost).max(minimum);
    } else if !diving && (key_pitch || !(i.forward > 0.01 && i.up != i.down)) {
        if i.up {
            v[1] += p.ascend;
        } else if i.down {
            v[1] -= p.descend;
        }
    }
    let down = if diving { p.limit.max(speed) } else { p.limit };
    let up = if pulling_up {
        p.limit.max(speed)
    } else {
        p.limit
    };
    v[1] = v[1].clamp(-down, up);
    v
}

// DragonRiderControllerHelper.applyVerticalFlightPitchBias, mouse pitch mode.
pub(crate) fn biased_pitch(mouse: f64, forward: f64, up: bool, down: bool) -> f64 {
    if up == down {
        return mouse.clamp(-90.0, 90.0);
    }
    let bias: f64 = if forward > 0.01 { 45.0 } else { 90.0 } * if up { -1.0 } else { 1.0 };
    if mouse.signum() != bias.signum() && mouse.abs() >= bias.abs() {
        0.0
    } else {
        (mouse + bias).clamp(-90.0, 90.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(
        kind: &str,
        mob: i32,
        rider: i32,
        now: u64,
        current: [f64; 3],
        input: Input,
    ) -> Option<[f64; 3]> {
        super::motion(kind, mob, rider, now, current, input, Some(0.0))
    }
    #[test]
    fn cindervane_uses_configured_flight_speed() {
        let id = -8243;
        let v = motion(
            crate::CINDERVANE,
            id,
            1,
            1,
            [0.0; 3],
            Input {
                strafe: 0.0,
                forward: 1.0,
                yaw: 0.0,
                pitch: 0.0,
                sprint: true,
                up: false,
                down: false,
                grounded: false,
                launch_clear: false,
                near_terrain: false,
                terrain_altitude: f64::INFINITY,
                raw_forward: 1.0,
                raw_strafe: 0.0,
                wet: false,
                submerged: false,
                key_pitch: false,
                flight_speed: Some(0.8),
            },
        )
        .unwrap();
        assert!((v[2] - 0.8 * 4.0 * 0.35).abs() < 1e-9);
        forget(id);
    }
    #[test]
    fn cindervane_breaches_only_at_clear_surface_for_23_ticks() {
        let id = -8242;
        let tick = |now, submerged, launch_clear, wet, up| {
            motion(
                crate::CINDERVANE,
                id,
                1,
                now,
                [0.0; 3],
                Input {
                    strafe: 0.0,
                    forward: 0.0,
                    yaw: 0.0,
                    pitch: 0.0,
                    sprint: false,
                    up,
                    down: false,
                    grounded: false,
                    launch_clear,
                    near_terrain: false,
                    terrain_altitude: f64::INFINITY,
                    raw_forward: 0.0,
                    raw_strafe: 0.0,
                    wet,
                    submerged,
                    key_pitch: false,
                    flight_speed: None,
                },
            )
        };
        assert!((tick(1, true, true, true, true).unwrap()[1] - 0.08).abs() < 1e-10);
        assert!((tick(2, false, false, true, true).unwrap()[1] - 0.08).abs() < 1e-10);
        assert!(tick(3, false, true, true, true).unwrap()[1] >= 0.45);
        for now in 4..26 {
            tick(now, false, false, false, false);
            assert_eq!(visual_clip(id, now), Some("takeoff"));
        }
        tick(26, false, false, false, false);
        assert_eq!(visual_clip(id, 26), Some("fly_idle"));
        forget(id);
    }

    #[test]
    fn cindervane_water_flight_keeps_momentum_and_hands_off_after_release_window() {
        let mut water = WaterFlight {
            previous: [2.0, -1.0, 0.0],
            previous_throttle: 3.0,
            ..WaterFlight::default()
        };
        let first = water.damp([0.0; 3], 0.0, false);
        assert!((first[0] - 1.9794).abs() < 1e-10);
        assert!((first[1] + 0.9695).abs() < 1e-10);
        for _ in 1..55 {
            assert!(!water.ready([0.0; 3]));
            water.damp([0.0; 3], 0.0, false);
        }
        for _ in 55..100 {
            water.damp([0.0; 3], 0.0, true);
        }
        assert!(water.ready([1.0, 0.0, 0.0]));
        assert!((water.previous[1] - 0.32).abs() < 1e-10);
    }
    #[test]
    fn raevyx_uses_live_flight_speed() {
        let input = Input {
            strafe: 0.0,
            forward: 1.0,
            yaw: 0.0,
            pitch: 0.0,
            sprint: true,
            up: false,
            down: false,
            grounded: false,
            near_terrain: false,
            terrain_altitude: f64::INFINITY,
            raw_forward: 1.0,
            raw_strafe: 0.0,
            key_pitch: false,
            flight_speed: Some(0.75),
            wet: false,
            submerged: false,
            launch_clear: false,
        };
        let v = motion("saintsdragons:raevyx", -981, -982, 1, [0.0; 3], input).unwrap();
        assert!((v[2] - 4.5 * 0.45).abs() < 1e-6);
    }
    #[test]
    fn ignivorus_swims_until_surface_and_breaches_with_clearance() {
        let kind = "saintsdragons:ignivorus";
        let id = -8241;
        let input = |submerged, launch_clear, wet| Input {
            strafe: 0.0,
            forward: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            sprint: false,
            up: true,
            down: false,
            grounded: false,
            launch_clear,
            near_terrain: false,
            terrain_altitude: f64::INFINITY,
            raw_forward: 0.0,
            raw_strafe: 0.0,
            wet,
            submerged,
            key_pitch: false,
            flight_speed: None,
        };
        let swim = motion(kind, id, 1, 1, [0.0; 3], input(true, true, true)).unwrap();
        assert_eq!(swim[1], 0.08);
        assert_eq!(visual_clip(id, 1), None);
        let blocked = motion(kind, id, 1, 2, swim, input(false, false, true)).unwrap();
        assert!(blocked[1] <= 0.24);
        assert_eq!(visual_clip(id, 2), None);
        let lift = motion(kind, id, 1, 3, blocked, input(false, true, true)).unwrap();
        assert!(lift[1] >= 0.45);
        assert_eq!(visual_clip(id, 3), Some("takeoff"));
        let flight = motion(kind, id, 1, 4, lift, input(false, true, false)).unwrap();
        assert!(flight[1] > 0.0);
        assert_eq!(visual_clip(id, 4), Some("takeoff"));
        forget(id);
    }
    #[test]
    fn ignivorus_water_touchdown_never_locks_rider_controls() {
        let kind = "saintsdragons:ignivorus";
        let id = -8250;
        let input = |grounded, wet, down| Input {
            strafe: 0.0,
            forward: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            sprint: false,
            up: false,
            down,
            grounded,
            launch_clear: false,
            near_terrain: true,
            terrain_altitude: 1.0,
            raw_forward: 0.0,
            raw_strafe: 0.0,
            wet,
            submerged: wet,
            key_pitch: false,
            flight_speed: None,
        };
        for tick in 1..=2 {
            motion(
                kind,
                id,
                1,
                tick,
                [0.0, -0.2, 0.0],
                input(false, false, true),
            );
        }
        assert_eq!(visual_clip(id, 2), Some("landing"));
        let damped = motion(kind, id, 1, 3, [0.0; 3], input(true, true, true)).unwrap();
        assert!(damped[1] < 0.0);
        assert!(airborne(id, 3));
        assert!(!landing_locked(id, 3));
        assert_ne!(visual_clip(id, 3), Some("landing"));
        SESSIONS
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .water_flight
            .ticks = 100;
        let swim = motion(kind, id, 1, 4, [0.0; 3], input(true, true, true)).unwrap();
        assert!((swim[1] + 0.12).abs() < 1e-9);
        assert!(!landing_locked(id, 4));
        assert!(!airborne(id, 4));
        assert_eq!(visual_clip(id, 4), None);
        forget(id);
    }

    #[test]
    fn ignivorus_swimming_uses_ground_scaled_rider_input() {
        let id = -8251;
        let input = Input {
            strafe: 0.4,
            forward: -0.5,
            yaw: 0.0,
            pitch: 0.0,
            sprint: false,
            up: false,
            down: false,
            grounded: false,
            launch_clear: false,
            near_terrain: false,
            terrain_altitude: f64::INFINITY,
            raw_forward: -1.0,
            raw_strafe: 1.0,
            wet: true,
            submerged: true,
            key_pitch: false,
            flight_speed: None,
        };
        let swim = motion("saintsdragons:ignivorus", id, 1, 1, [0.0; 3], input).unwrap();
        assert!((swim[0] - 0.5 * 0.4 * 0.6 * 0.15 * 0.88).abs() < 1e-9);
        assert!((swim[2] + 0.45 * 0.4 * 0.6 * 0.15 * 0.88).abs() < 1e-9);
        forget(id);
    }

    #[test]
    fn roll_accumulates_smooths_and_aligns_near_landing() {
        let mut r = Roll::default();
        let mut input = Input {
            strafe: 0.0,
            forward: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            sprint: false,
            up: false,
            down: false,
            grounded: false,
            launch_clear: false,
            near_terrain: true,
            terrain_altitude: 0.0,
            raw_forward: 1.0,
            raw_strafe: 1.0,
            wet: false,
            submerged: false,
            key_pitch: false,
            flight_speed: None,
        };
        r.tick("saintsdragons:ignivorus", &input, true, false, false, true);
        assert!((r.accumulated - 0.235).abs() < 1e-9);
        assert!((r.smoothed - 0.0094).abs() < 1e-9);
        input.raw_strafe = 0.0;
        r.tick("saintsdragons:ignivorus", &input, true, false, true, true);
        assert!((r.accumulated - 0.0705).abs() < 1e-9);
        let previous = r.smoothed;
        r.tick("saintsdragons:ignivorus", &input, true, true, true, true);
        assert_eq!(r.accumulated, 0.0);
        assert!((r.smoothed - previous * 0.96).abs() < 1e-9);
        input.grounded = true;
        r.tick("saintsdragons:ignivorus", &input, true, false, false, true);
        assert_eq!(r.smoothed, 0.0);
    }

    #[test]
    fn roll_preserves_source_subthreshold_and_lock_behavior() {
        let mut r = Roll {
            accumulated: 0.0008,
            smoothed: 0.5,
        };
        r.advance(false, false, 0.0, true, None);
        assert!((r.accumulated - 0.0008).abs() < 1e-9);
        r.accumulated = 0.005;
        r.advance(false, false, 0.0, true, None);
        assert_eq!(r.accumulated, 0.0);
        r.accumulated = 1.0;
        let previous = r.smoothed;
        r.advance(false, false, 0.0, false, None);
        assert_eq!(r.accumulated, 1.0);
        assert!((r.smoothed - (previous + (1.0 - previous) * 0.04)).abs() < 1e-9);
    }
    #[test]
    fn raevyx_breaches_only_at_surface_with_clearance() {
        let tick = |now, submerged, up, clear| {
            motion(
                "saintsdragons:raevyx",
                -1901,
                -1902,
                now,
                [0.0; 3],
                Input {
                    strafe: 0.0,
                    forward: 0.0,
                    yaw: 0.0,
                    pitch: 0.0,
                    sprint: false,
                    up,
                    down: false,
                    grounded: false,
                    launch_clear: clear,
                    near_terrain: false,
                    terrain_altitude: f64::INFINITY,
                    raw_forward: 0.0,
                    raw_strafe: 0.0,
                    wet: true,
                    submerged,
                    key_pitch: false,
                    flight_speed: None,
                },
            )
        };
        assert!((tick(1, true, true, true).unwrap()[1] - 0.08).abs() < 1e-9);
        assert!(!airborne(-1901, 1));
        assert!((tick(2, false, true, false).unwrap()[1] - 0.08).abs() < 1e-9);
        assert!(!airborne(-1901, 2));
        assert!((tick(3, false, true, true).unwrap()[1] - 0.45).abs() < 1e-9);
        assert_eq!(visual_clip(-1901, 3), Some("takeoff"));
        assert!((tick(4, false, false, false).unwrap()[1] + 0.03).abs() < 1e-9);
        assert!(airborne(-1901, 4));
        forget(-1901);
    }

    #[test]
    fn raevyx_water_entry_keeps_flight_momentum_until_swimming() {
        let id = -1903;
        let input = |wet| Input {
            strafe: 0.0,
            forward: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            sprint: false,
            up: false,
            down: false,
            grounded: wet,
            launch_clear: false,
            near_terrain: false,
            terrain_altitude: f64::INFINITY,
            raw_forward: 0.0,
            raw_strafe: 0.0,
            wet,
            submerged: wet,
            key_pitch: false,
            flight_speed: None,
        };
        let raevyx = "saintsdragons:raevyx";
        motion(raevyx, id, 1, 1, [2.0, 0.0, 0.0], input(false)).unwrap();
        let damped = motion(raevyx, id, 1, 2, [2.0, 0.0, 0.0], input(true)).unwrap();
        assert!((damped[0] - 1.9597).abs() < 1e-9);
        assert!(airborne(id, 2));
        assert!(!landing_locked(id, 2));
        SESSIONS
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .water_flight
            .ticks = 100;
        let swimming = motion(raevyx, id, 1, 3, damped, input(true)).unwrap();
        assert!(!airborne(id, 3));
        assert!((swimming[1] + 0.03).abs() < 1e-9);
        forget(id);
    }

    #[test]
    fn raevyx_control_lock_clears_roll_without_dropping_flight_state() {
        let id = -1904;
        SESSIONS.lock().unwrap().get_or_insert_default().insert(
            id,
            Session {
                rider: 1,
                tick: 10,
                airborne: true,
                diving: true,
                throttle: Throttle {
                    hold: 60,
                    ..Throttle::default()
                },
                roll: Roll {
                    accumulated: 1.0,
                    smoothed: 0.5,
                },
                ..Session::default()
            },
        );
        hold_locked("saintsdragons:raevyx", id, 1, 11, false, false);
        hold_locked("saintsdragons:raevyx", id, 1, 12, false, false);
        assert_eq!(dive_hold(id, 12), 57);
        assert_eq!(dive_hold(id, 14), 0);
        assert_eq!(roll(id, 12), 0.0);
        assert!(!diving(id, 12));
        assert!(airborne(id, 12));
        forget(id);
    }

    #[test]
    fn takeoff_boost_survives_release_and_touchdown_locks_raevyx_for_thirty_ticks() {
        let kind = "saintsdragons:raevyx";
        let tick = |now, grounded, up, clear| {
            motion(
                kind,
                -101,
                -102,
                now,
                [0.0; 3],
                Input {
                    strafe: 0.0,
                    forward: 0.0,
                    yaw: 0.0,
                    pitch: 0.0,
                    sprint: false,
                    up,
                    down: false,
                    grounded,
                    launch_clear: clear,
                    near_terrain: false,
                    terrain_altitude: f64::INFINITY,
                    raw_forward: 0.0,
                    raw_strafe: 0.0,
                    wet: false,
                    submerged: false,
                    key_pitch: false,
                    flight_speed: None,
                },
            )
        };
        assert!(tick(1, true, true, false).is_none());
        assert!(tick(2, true, false, true).is_none());
        assert!((tick(3, true, true, true).unwrap()[1] - 1.475).abs() < 1e-9);
        for now in 4..32 {
            assert_eq!(tick(now, false, false, false).unwrap()[1], 1.2);
        }
        assert_eq!(tick(32, false, false, false).unwrap()[1], 0.0);
        for now in 33..63 {
            assert_eq!(tick(now, true, true, true), Some([0.0; 3]));
            assert_eq!(landed_this_tick(-101, now), now == 33);
        }
        assert!(tick(63, true, true, true).unwrap()[1] > 0.0);
        forget(-101);
    }
    #[test]
    fn raevyx_water_touchdown_skips_landing_lock() {
        let tick = |now, grounded, wet, up| {
            motion(
                "saintsdragons:raevyx",
                -1902,
                -200,
                now,
                [0.0, -0.1, 0.0],
                Input {
                    strafe: 0.0,
                    forward: 0.0,
                    yaw: 0.0,
                    pitch: 0.0,
                    sprint: false,
                    up,
                    down: false,
                    grounded,
                    launch_clear: up,
                    near_terrain: true,
                    terrain_altitude: 1.0,
                    raw_forward: 0.0,
                    raw_strafe: 0.0,
                    wet,
                    submerged: wet && !up,
                    key_pitch: false,
                    flight_speed: None,
                },
            )
        };
        assert!(tick(1, false, false, false).is_some());
        assert!(tick(2, false, false, false).is_some());
        assert!(tick(3, true, true, false).is_some());
        assert!(airborne(-1902, 3));
        assert!(!landing_locked(-1902, 3));
        assert!(!landed_this_tick(-1902, 3));
        assert!(tick(4, true, true, true).unwrap()[1] > 0.0);
        forget(-1902);
    }

    #[test]
    fn grounded_takeoff_does_not_retry_until_ascend_is_pressed_again() {
        let input = Input {
            strafe: 0.0,
            forward: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            sprint: false,
            up: true,
            down: false,
            grounded: true,
            launch_clear: false,
            near_terrain: false,
            terrain_altitude: f64::INFINITY,
            raw_forward: 0.0,
            raw_strafe: 0.0,
            wet: false,
            submerged: false,
            key_pitch: false,
            flight_speed: None,
        };
        let id = -799;
        for now in 1..=4 {
            let input = Input {
                launch_clear: now > 1,
                up: now != 3,
                ..input
            };
            let next = motion(crate::CINDERVANE, id, 1, now, [0.0; 3], input);
            assert_eq!(next.is_some(), now == 4);
        }
        forget(id);
    }

    #[test]
    fn raevyx_manual_takeoff_requires_ground_or_water_breach() {
        let id = -8260;
        let tick = |now, grounded| {
            motion(
                "saintsdragons:raevyx",
                id,
                1,
                now,
                [0.0; 3],
                Input {
                    strafe: 0.0,
                    forward: 0.0,
                    yaw: 0.0,
                    pitch: 0.0,
                    sprint: false,
                    up: true,
                    down: false,
                    grounded,
                    launch_clear: true,
                    near_terrain: false,
                    terrain_altitude: f64::INFINITY,
                    raw_forward: 0.0,
                    raw_strafe: 0.0,
                    wet: false,
                    submerged: false,
                    key_pitch: false,
                    flight_speed: None,
                },
            )
        };
        assert!(tick(1, false).is_some());
        assert_ne!(visual_clip(id, 1), Some("takeoff"));
        forget(id);
        assert!(tick(2, true).is_some());
        assert_eq!(visual_clip(id, 2), Some("takeoff"));
        forget(id);
    }

    #[test]
    fn idle_and_terrain_landing_blend_follow_species_windows() {
        for (id, kind, duration) in [
            (-103, crate::CINDERVANE, 3),
            (-104, "saintsdragons:raevyx", 5),
            (-105, "saintsdragons:ignivorus", 5),
        ] {
            let tick = |now, down, near_terrain| {
                motion(
                    kind,
                    id,
                    -200,
                    now,
                    [0.0; 3],
                    Input {
                        strafe: 0.0,
                        forward: 0.0,
                        yaw: 0.0,
                        pitch: 0.0,
                        sprint: false,
                        up: false,
                        down,
                        grounded: false,
                        launch_clear: false,
                        near_terrain,
                        terrain_altitude: if near_terrain { 4.0 } else { f64::INFINITY },
                        raw_forward: 0.0,
                        raw_strafe: 0.0,
                        wet: false,
                        submerged: false,
                        key_pitch: false,
                        flight_speed: None,
                    },
                );
                visual_clip(id, now)
            };
            assert_eq!(tick(1, false, false), Some("fly_idle"));
            assert_eq!(tick(2, true, false), None);
            assert_eq!(tick(3, true, true), Some("landing"));
            for now in 4..3 + duration {
                assert_eq!(tick(now, false, false), Some("landing"));
            }
            assert_eq!(tick(3 + duration, false, false), Some("fly_idle"));
            forget(id);
        }
    }
    #[test]
    fn ground_ride_falling_off_ledge_does_not_start_flight() {
        let id = -196;
        let input = |grounded, up| Input {
            strafe: 0.0,
            forward: 1.0,
            yaw: 0.0,
            pitch: 0.0,
            sprint: false,
            up,
            down: false,
            grounded,
            launch_clear: up,
            near_terrain: false,
            terrain_altitude: f64::INFINITY,
            raw_forward: 1.0,
            raw_strafe: 0.0,
            wet: false,
            submerged: false,
            key_pitch: false,
            flight_speed: None,
        };
        for kind in [
            crate::CINDERVANE,
            "saintsdragons:raevyx",
            "saintsdragons:ignivorus",
        ] {
            assert!(motion(kind, id, 1, 1, [0.0; 3], input(true, false)).is_none());
            assert!(motion(kind, id, 1, 2, [0.0, -0.2, 0.0], input(false, false)).is_none());
            assert!(!airborne(id, 2));
            assert!(motion(kind, id, 1, 3, [0.0, -0.04, 0.0], input(false, true)).is_none());
            assert!(!airborne(id, 3));
            assert!(motion(kind, id, 1, 4, [0.0; 3], input(true, false)).is_none());
            assert!(motion(kind, id, 1, 5, [0.0; 3], input(true, true)).is_some());
            assert!(airborne(id, 5));
            assert!(motion(kind, id, 1, 6, [0.0; 3], input(false, false)).is_some());
            assert!(airborne(id, 6));
            forget(id);
            assert!(motion(kind, id, 1, 7, [0.0; 3], input(false, false)).is_some());
            assert!(airborne(id, 7));
            assert_ne!(visual_clip(id, 7), Some("takeoff"));
            assert!(motion(kind, id, 2, 8, [0.0; 3], input(true, false)).is_none());
            assert!(!airborne(id, 8));
            forget(id);
        }
    }

    #[test]
    fn held_ascend_recovers_dry_fall_without_ground_clearance() {
        let input = |grounded, up, wet| Input {
            strafe: 0.0,
            forward: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            sprint: false,
            up,
            down: false,
            grounded,
            launch_clear: false,
            near_terrain: false,
            terrain_altitude: f64::INFINITY,
            raw_forward: 0.0,
            raw_strafe: 0.0,
            wet,
            submerged: wet,
            key_pitch: false,
            flight_speed: None,
        };
        for (kind, id) in [
            (crate::CINDERVANE, -19601),
            ("saintsdragons:raevyx", -19602),
            ("saintsdragons:ignivorus", -19691),
        ] {
            for (fall_distance, descent) in [(0.0, -0.08), (1.0, -0.01)] {
                assert!(motion(kind, id, 1, 1, [0.0; 3], input(true, true, false)).is_none());
                assert!(
                    super::motion(
                        kind,
                        id,
                        1,
                        2,
                        [0.0, -0.07, 0.0],
                        input(false, true, false),
                        Some(0.0)
                    )
                    .is_none()
                );
                let recovered = super::motion(
                    kind,
                    id,
                    1,
                    3,
                    [0.0, descent, 0.0],
                    input(false, true, false),
                    Some(fall_distance),
                )
                .unwrap();
                assert!(recovered[1] >= 0.11 - 1e-9);
                assert!(airborne(id, 3));
                assert_eq!(visual_clip(id, 3), Some("takeoff"));
                for tick in 4..23 {
                    let v = motion(
                        kind,
                        id,
                        1,
                        tick,
                        [0.0, -0.2, 0.0],
                        input(false, false, false),
                    )
                    .unwrap();
                    assert!((v[1] - 0.11).abs() < 1e-9);
                    assert_eq!(visual_clip(id, tick), Some("takeoff"));
                }
                let v = motion(
                    kind,
                    id,
                    1,
                    23,
                    [0.0, -0.2, 0.0],
                    input(false, false, false),
                )
                .unwrap();
                assert!(v[1] < 0.11 - 1e-9);
                assert_ne!(visual_clip(id, 23), Some("takeoff"));
                forget(id);
            }
            assert!(motion(kind, id, 1, 1, [0.0; 3], input(true, false, false)).is_none());
            assert!(
                super::motion(
                    kind,
                    id,
                    1,
                    2,
                    [0.0, -0.2, 0.0],
                    input(false, true, false),
                    None
                )
                .is_none()
            );
            assert!(
                super::motion(
                    kind,
                    id,
                    1,
                    3,
                    [0.0, -0.2, 0.0],
                    input(false, true, true),
                    Some(1.0)
                )
                .is_some()
            );
            assert!(!airborne(id, 3));
            forget(id);
        }
    }

    #[test]
    fn ignivorus_locked_ride_preserves_ground_and_flight_state() {
        let kind = "saintsdragons:ignivorus";
        let id = -1967;
        let input = |grounded, up| Input {
            strafe: 0.0,
            forward: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            sprint: false,
            up,
            down: false,
            grounded,
            launch_clear: up,
            near_terrain: false,
            terrain_altitude: f64::INFINITY,
            raw_forward: 0.0,
            raw_strafe: 0.0,
            wet: false,
            submerged: false,
            key_pitch: false,
            flight_speed: None,
        };
        assert!(motion(kind, id, 1, 1, [0.0; 3], input(true, false)).is_none());
        for now in 2..=4 {
            hold_locked(kind, id, 1, now, false, false);
        }
        assert!(motion(kind, id, 1, 5, [0.0, -0.2, 0.0], input(false, false)).is_none());
        assert!(!airborne(id, 5));
        assert!(motion(kind, id, 1, 6, [0.0; 3], input(true, true)).is_some());
        for now in 7..=9 {
            hold_locked(kind, id, 1, now, false, false);
        }
        assert!(motion(kind, id, 1, 10, [0.0; 3], input(false, false)).is_some());
        assert!(airborne(id, 10));
        assert_eq!(visual_clip(id, 10), Some("takeoff"));
        forget(id);
    }

    #[test]
    fn locked_session_infers_initial_medium_before_controls_resume() {
        let id = -1968;
        hold_locked("saintsdragons:raevyx", id, 1, 1, true, false);
        hold_locked("saintsdragons:raevyx", id, 1, 2, false, false);
        assert!(!airborne(id, 2));
        hold_locked("saintsdragons:raevyx", id, 2, 3, false, false);
        assert!(airborne(id, 3));
        hold_locked("saintsdragons:raevyx", id, 3, 4, false, true);
        assert!(!airborne(id, 4));
        forget(id);
    }

    #[test]
    fn ignivorus_key_pitch_uses_live_speed_and_vertical_thrust() {
        let input = Input {
            strafe: 0.0,
            forward: 1.0,
            yaw: 0.0,
            pitch: 70.0,
            sprint: false,
            up: true,
            down: false,
            grounded: false,
            launch_clear: false,
            near_terrain: false,
            terrain_altitude: f64::INFINITY,
            raw_forward: 1.0,
            raw_strafe: 0.0,
            wet: false,
            submerged: false,
            key_pitch: true,
            flight_speed: Some(0.5),
        };
        let v = motion("saintsdragons:ignivorus", -106, -200, 1, [0.0; 3], input).unwrap();
        assert!((v[1] - 0.45).abs() < 1e-9);
        assert!((v[2] - 0.5 * 3.95 * 0.975 * 0.35).abs() < 1e-9);
        forget(-106);
    }

    #[test]
    fn vertical_keys_bias_mouse_pitch() {
        assert_eq!(biased_pitch(0.0, 1.0, true, false), -45.0);
        assert_eq!(biased_pitch(0.0, 0.0, false, true), 90.0);
        assert_eq!(biased_pitch(70.0, 1.0, true, false), 0.0);
        assert_eq!(biased_pitch(-70.0, 1.0, false, true), 0.0);
    }
    #[test]
    fn dive_throttle_holds_and_then_bleeds() {
        let p = settings("saintsdragons:raevyx").unwrap();
        let mut t = Throttle::default();
        assert!((t.tick(p, true, true, 1.0, true) - 3.168).abs() < 1e-9);
        for _ in 0..100 {
            t.tick(p, true, true, 1.0, true);
        }
        assert_eq!(t.speed, 9.0);
        for _ in 0..59 {
            assert_eq!(t.tick(p, true, true, 0.0, true), 9.0);
        }
        assert!((t.tick(p, true, true, 0.0, true) - 8.895).abs() < 1e-9);
        assert!((t.tick(p, false, false, 0.0, true) - 8.395).abs() < 1e-9);
    }
    #[test]
    fn pull_up_rotates_without_losing_speed() {
        let v = steer([0.0, -3.0, 4.0], [0.0, 0.6, 0.8], 0.0, 5.0, 0.45);
        assert!((dot(v, v).sqrt() - 5.0).abs() < 1e-9);
        assert!(v[1] > -3.0 && v[1] < 3.0);
    }
}
