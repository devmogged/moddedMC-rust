//! Mounted flight throttle and momentum from Saint's Dragons 1.0.0c.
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
    // Flight deadlines use the host tick, but a paused world does not age a ride.
    syl_world_tick: Option<(usize, u64)>,
    syl_clip: Option<&'static str>,
    takeoff_lift: f64,
    rider: i32,
    tick: u64,
    throttle: Throttle,
    airborne: bool,
    pending_mount: bool,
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
    fn new(rider: i32, tick: u64, airborne: bool) -> Self {
        Self {
            rider,
            tick,
            airborne,
            ..Self::default()
        }
    }

    fn mounted(rider: i32, tick: u64, airborne: bool) -> Self {
        Self {
            pending_mount: airborne,
            ..Self::new(rider, tick, airborne)
        }
    }

    fn from_contact(kind: &str, rider: i32, tick: u64, grounded: bool, wet: bool) -> Self {
        // Ignivorus inherits explicit flight at mount. A pending ground collision
        // or a dry fall alone must leave travel (including gravity) to the host.
        let airborne = kind != "saintsdragons:ignivorus" && !grounded && !wet;
        Self::new(rider, tick, airborne)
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

/// RideableFlyingDragon.afterPrepareForMounting preserves existing flight.
/// Capture it before the autonomous or rescue goal relinquishes control.
pub(crate) fn mount_ignivorus(id: i32, rider: i32, airborne: bool) {
    let tick = moddedmc_api::tick_count();
    SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .insert(id, Session::mounted(rider, tick, airborne));
}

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
        .or_insert_with(|| Session::from_contact(kind, rider, now, grounded, wet));
    if session.rider != rider || now.saturating_sub(session.tick) > 1 {
        *session = Session::from_contact(kind, rider, now, grounded, wet);
    } else {
        session.pending_mount = false;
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
    mount: moddedmc_api::entities::Entity<'_>,
    rider: i32,
    now: u64,
    current: [f64; 3],
    input: Input,
    recovery_fall_distance: Option<f32>,
) -> Option<[f64; 3]> {
    let mut lock = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let sessions = lock.get_or_insert_with(HashMap::new);
    // Entries are transient, and input from a different or interrupted ride cannot inherit momentum.
    if now.is_multiple_of(100) {
        // Sylvestria checks its world clock in its own travel callback.
        sessions.retain(|_, s| s.syl_world_tick.is_some() || now.saturating_sub(s.tick) <= 1);
    }
    let session = sessions
        .entry(mount.id())
        .or_insert_with(|| Session::from_contact(kind, rider, now, input.grounded, input.wet));
    if session.rider != rider || now.saturating_sub(session.tick) > 1 {
        *session = Session::from_contact(kind, rider, now, input.grounded, input.wet);
    }
    let phase_two = kind == "saintsdragons:ignivorus"
        && session.airborne
        && input.grounded
        && crate::combat_ignivorus::phase_two(mount);
    advance(
        session,
        kind,
        now,
        current,
        input,
        recovery_fall_distance,
        phase_two,
    )
}

fn advance(
    session: &mut Session,
    kind: &str,
    now: u64,
    current: [f64; 3],
    mut input: Input,
    recovery_fall_distance: Option<f32>,
    phase_two: bool,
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
    session.pending_mount = false;
    session.tick = now;
    session.diving = false;
    if input.grounded || input.wet {
        session.raevyx_pitch = RiderPitch::default();
    }
    if input.grounded {
        session.roll = Roll::default();
        session.roll_landing = false;
    }
    let (duration, cooldown, initial, boost, minimum, requires_up) = match kind {
        "saintsdragons:raevyx" => (29, 5, 0.55, p.ascend, f64::NEG_INFINITY, false),
        "saintsdragons:ignivorus" => (31, 0, 0.25, p.ascend * 0.65, 0.20, true),
        _ => (23, 0, 0.55, p.ascend * 0.85, 0.45, false),
    };
    let mut current = current;
    if input.grounded && session.airborne && now >= session.takeoff_until && !input.wet {
        session.airborne = false;
        session.last_landing = Some(now);
        session.throttle = Throttle::default();
        if now < session.landing_blend_until || (session.airborne_ticks >= 2 && current[1] <= 0.15)
        {
            // RideableFlyingDragon.startLandedRecovery adds the two transition
            // ticks to the species clip selected at touchdown.
            let recovery = match kind {
                "saintsdragons:raevyx" => 38,
                "saintsdragons:ignivorus" if phase_two => 20,
                "saintsdragons:ignivorus" => 21,
                _ => 34,
            };
            session.landing_lock_until = now + recovery + 2;
        }
        session.airborne_ticks = 0;
        session.landing_blend_until = 0;
    }
    if now < session.landing_lock_until {
        session.ascend_down = false;
        return Some([0.0, current[1], 0.0]);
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
        session.landing_blend_until = 0;
        if input.grounded {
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
            session.takeoff_lift = 0.45;
            current[1] = current[1].max(session.takeoff_lift);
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
            session.takeoff_lift = 0.11;
            current[1] = current[1].max(session.takeoff_lift);
            input.down = false;
        } else if takeoff_pressed
            && input.grounded
            && session
                .last_landing
                .is_none_or(|last| now.saturating_sub(last) >= cooldown)
        {
            session.airborne = true;
            session.takeoff_until = now + duration;
            session.fall_recovery_until = 0;
            session.takeoff_lift = initial;
            current[1] = current[1].max(initial);
            input.down = false;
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
    // wantsRiderLanding drives pitch immediately. Only the animation blend
    // lingers after release, independently of Ignivorus's four-block roll gate.
    let wants_landing = !input.grounded
        && (-0.25..=8.0).contains(&input.terrain_altitude)
        && (input.down || (!input.key_pitch && input.pitch > 30.0));
    if wants_landing {
        session.landing_blend_until = now + 5;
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
    if raevyx && flying {
        session.raevyx_pitch.tick(&input, wants_landing);
    }
    let velocity =
        velocity_with_pitch_mode(p, &mut session.throttle, current, input, takeoff, key_pitch);
    session.water_flight = WaterFlight {
        previous: velocity,
        previous_throttle: session.throttle.speed,
        ..WaterFlight::default()
    };
    Some(velocity)
}

// DragonTakeoff.tick and Raevyx.tickFlightPhysics run after travel. They
// change next tick's velocity, never the displacement just computed. A
// rider landing blend does not set Raevyx's actual isLanding flag.
fn after_travel(session: &Session, kind: &str, now: u64, mut velocity: [f64; 3]) -> [f64; 3] {
    if now < session.takeoff_until {
        velocity[1] = velocity[1].max(session.takeoff_lift);
    }
    if kind == "saintsdragons:raevyx" && velocity[1] < 0.0 {
        velocity[1] *= 0.6;
    }
    velocity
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
    world: moddedmc_api::content::World<'_>,
    mob: moddedmc_api::entities::Entity<'_>,
    _: [f64; 3],
) -> bool {
    let Some(mobs) = crate::MOBS.get() else {
        return false;
    };
    let Some(kind) = mobs.kind(mob) else {
        return false;
    };
    if kind == sylvestria::KIND {
        return sylvestria::travel(world, mob);
    }
    let now = moddedmc_api::tick_count();
    let id = mob.id();
    let Some(view) = mob.view() else { return false };
    let motion = {
        let mut lock = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(session) = lock
            .as_mut()
            .and_then(|sessions| sessions.get_mut(&id))
            .filter(|s| s.airborne && now.saturating_sub(s.tick) <= 1)
        else {
            return false;
        };
        // New goals start on alternating AI ticks. A rescue can hand off after
        // selection, leaving one travel tick before the rider goal can start.
        if session.pending_mount && now > session.tick {
            session.tick = now;
            session.pending_mount = false;
        }
        after_travel(session, kind, now, view.motion)
    };
    if mobs.passengers(mob).is_empty() {
        return false;
    }
    mob.move_by(view.motion);
    mob.change(&moddedmc_api::abi::EntityChange {
        mask: moddedmc_api::abi::SET_MOTION,
        motion,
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

pub(crate) mod sylvestria;

#[cfg(test)]
mod tests;
