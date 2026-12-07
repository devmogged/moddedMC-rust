//! AutonomousFlightBehaviour, species profiles and DragonFlightSpace (0.9.88).
use std::collections::VecDeque;

use super::{Flight, FlightState, cell, length_squared, offset};
use crate::{MOB_AI, MOBS, ai::random, taming};
use moddedmc_api::{
    Pos,
    abi::CollisionBox,
    content::World,
    entities::{Entity, EntityBody, EntityChange, EntityView, SET_MOTION},
    mob_ai::goal_phase,
};

#[derive(Clone, Copy)]
struct Profile {
    landing_cooldown: u64,
    decision: u64,
    takeoff: u64,
    keep: u64,
    max_height: f64,
    reached_sq: f64,
    target_age: u64,
    range: (f64, f64),
    base_speed: f64,
    cruise_speed: f64,
    dive_speed: f64,
}

/// DragonFlightBehaviorProfile.raevyx, with the separate rain height from the behaviour.
fn profile(species: &str, thunder: bool, rain: bool) -> Profile {
    let (
        landing_cooldown,
        decision,
        takeoff,
        keep,
        max_height,
        reached_sq,
        target_age,
        range,
        base_speed,
        cruise_speed,
        dive_speed,
    ) = match species {
        "cindervane" => (
            if thunder {
                0
            } else if rain {
                10
            } else {
                40
            },
            if thunder {
                2
            } else if rain {
                5
            } else {
                8
            },
            if thunder {
                200
            } else if rain {
                100
            } else {
                40
            },
            if thunder {
                200
            } else if rain {
                400
            } else {
                3600
            },
            if thunder {
                20.0
            } else if rain {
                30.0
            } else {
                80.0
            },
            100.0,
            300,
            (80.0, 120.0),
            0.6,
            1.25,
            2.2,
        ),
        "ignivorus" => (
            600,
            20,
            180,
            300,
            60.0,
            25.0,
            400,
            (16.0, 40.0),
            0.35,
            2.25,
            2.25 * 1.6,
        ),
        "volitans" => (
            600,
            18,
            140,
            400,
            34.0,
            64.0,
            240,
            (32.0, 48.0),
            0.38,
            1.65,
            1.65 * 1.6,
        ),
        _ => (
            if thunder { 0 } else { 100 },
            if thunder { 2 } else { 25 },
            if thunder { 4 } else { 80 },
            if thunder { 3000 } else { 200 },
            if thunder {
                90.0
            } else if rain {
                70.0
            } else {
                50.0
            },
            64.0,
            300,
            (50.0, 80.0),
            0.5,
            2.6,
            2.6 * 1.6,
        ),
    };
    Profile {
        landing_cooldown,
        decision,
        takeoff,
        keep,
        max_height,
        reached_sq,
        target_age,
        range,
        base_speed,
        cruise_speed,
        dive_speed,
    }
}

fn cindervane_night(ticks: i64) -> bool {
    (13000..23000).contains(&ticks.rem_euclid(24000))
}

/// CindervaneAutonomousFlightBehaviour.getLandingCooldownTicks: a change
/// to rain or thunder permits a fresh flight decision without the landing delay.
fn cindervane_landing_cooldown(
    previous: &mut Option<(bool, bool)>,
    thunder: bool,
    rain: bool,
) -> u64 {
    let rain = rain && !thunder;
    let (_, was_rain) = previous.replace((thunder, rain)).unwrap_or_default();
    if thunder || (rain && !was_rain) {
        0
    } else if rain {
        10
    } else {
        40
    }
}

#[derive(Clone, Copy)]
pub(super) struct Cruise {
    target: [f64; 3],
    since: u64,
    dive: bool,
}

fn random_unit() -> f64 {
    random(1 << 24) as f64 / (1 << 24) as f64
}

fn clear(world: World<'_>, body: EntityBody, shift: [f64; 3], travel: [f64; 3]) -> bool {
    let min = std::array::from_fn(|i| body.min[i] + shift[i] + 1e-4);
    let max = std::array::from_fn(|i| body.max[i] + shift[i] - 1e-4);
    let lo = cell(std::array::from_fn(|i| min[i] + travel[i].min(0.0)));
    let hi = cell(std::array::from_fn(|i| max[i] + travel[i].max(0.0)));
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    let air =
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id));
    let mut positions = Vec::new();
    for x in lo.x..=hi.x {
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                positions.push(Pos { x, y, z });
            }
        }
    }
    let mut states = vec![moddedmc_api::content::UNLOADED_STATE; positions.len()];
    if !world.read(&positions, &mut states) {
        return false;
    }
    for (pos, state) in positions.into_iter().zip(states) {
        if state == moddedmc_api::content::UNLOADED_STATE {
            return false;
        }
        if air.contains(&Some(state)) {
            continue;
        }
        let Some(shapes) = world.collision_shape(pos) else {
            return false;
        };
        let origin = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
        if shapes.iter().any(|shape| {
            crate::flight_route::sweep_hits(
                min,
                max,
                travel,
                super::add(origin, shape.min),
                super::add(origin, shape.max),
            )
        }) || world.fluid_id(pos).as_deref() != Some("minecraft:empty")
        {
            return false;
        }
    }
    true
}

/// DragonFlightSpace.corridorClear: exact swept block shapes every four blocks.
pub(super) fn corridor(world: World<'_>, body: EntityBody, from: [f64; 3], to: [f64; 3]) -> bool {
    let delta = offset(to, from);
    if !delta.iter().all(|v| v.is_finite()) || length_squared(delta) > 256.0 * 256.0 {
        return false;
    }
    let steps = (length_squared(delta).sqrt() / 4.0).ceil().max(1.0) as u32;
    let step = delta.map(|v| v / f64::from(steps));
    (0..steps).all(|i| clear(world, body, step.map(|v| v * f64::from(i)), step))
}

struct Space {
    floor: Option<f64>,
    ceiling: Option<f64>,
    lower: f64,
    upper: f64,
    clear: bool,
}

struct Column {
    lower: f64,
    upper: f64,
    obstacles: Vec<CollisionBox>,
}

impl Column {
    // FlightClearance.measure: only surfaces overlapping the whole dragon's
    // horizontal footprint contribute, and intersecting solids invalidate it.
    fn measure(&self, body: CollisionBox) -> Space {
        let mut space = Space {
            floor: None,
            ceiling: None,
            lower: self.lower,
            upper: self.upper,
            clear: true,
        };
        for obstacle in &self.obstacles {
            if obstacle.max[0] <= body.min[0]
                || obstacle.min[0] >= body.max[0]
                || obstacle.max[2] <= body.min[2]
                || obstacle.min[2] >= body.max[2]
            {
                continue;
            }
            if obstacle.max[1] <= body.min[1] + 1.0e-4 {
                let top = obstacle.max[1];
                if top >= space.lower {
                    space.lower = top;
                    space.floor = Some(top);
                }
            } else if obstacle.min[1] >= body.max[1] - 1.0e-4 {
                let bottom = obstacle.min[1];
                if bottom <= space.upper {
                    space.upper = bottom;
                    space.ceiling = Some(bottom);
                }
            } else {
                space.clear = false;
            }
        }
        space
    }
}

#[derive(Default)]
pub(crate) struct FlightSpace {
    tick: Option<u64>,
    dimension: Option<&'static str>,
    size: [f64; 3],
    columns: VecDeque<(Pos, Column)>,
}

impl FlightSpace {
    pub(crate) fn floor_at(
        &mut self,
        world: World<'_>,
        destination: [f64; 3],
        body: EntityBody,
        origin: [f64; 3],
        now: u64,
    ) -> Option<f64> {
        self.observe(world, destination, body, origin, now)?.floor
    }

    fn observe(
        &mut self,
        world: World<'_>,
        at: [f64; 3],
        body: EntityBody,
        origin: [f64; 3],
        now: u64,
    ) -> Option<Space> {
        if !at.iter().all(|v| v.is_finite()) {
            return None;
        }
        let size = offset(body.max, body.min);
        let dimension = world.dimension_id();
        if self.tick.is_none_or(|tick| now < tick || now - tick >= 10)
            || offset(self.size, size).iter().any(|v| v.abs() > 1.0e-6)
            || self.dimension != dimension
        {
            self.tick = Some(now);
            self.dimension = dimension;
            self.size = size;
            self.columns.clear();
        }
        let key = cell(at);
        let index = match self.columns.iter().position(|(pos, _)| *pos == key) {
            Some(index) => index,
            None => {
                let column = scan_column(world, key, size)?;
                if self.columns.len() >= 32 {
                    self.columns.pop_front();
                }
                self.columns.push_back((key, column));
                self.columns.len() - 1
            }
        };
        let shift = offset(at, origin);
        let translated = CollisionBox {
            min: super::add(body.min, shift),
            max: super::add(body.max, shift),
        };
        Some(self.columns[index].1.measure(translated))
    }
}

fn scan_column(world: World<'_>, pos: Pos, size: [f64; 3]) -> Option<Column> {
    let bounds = moddedmc_api::worldgen_lookup::require()
        .ok()?
        .height_bounds(world)?;
    let radius = size[0].max(size[2]) * 0.5 + 1.0;
    let lower = f64::from((pos.y - 32).max(bounds.0));
    let upper = (f64::from(pos.y + 33) + size[1]).min(f64::from(bounds.1));
    if upper <= lower {
        return None;
    }
    let lo = cell([f64::from(pos.x) - radius, lower, f64::from(pos.z) - radius]);
    let hi = cell([
        f64::from(pos.x + 1) + radius,
        upper - 1.0e-4,
        f64::from(pos.z + 1) + radius,
    ]);
    let mut positions = Vec::new();
    for x in lo.x..=hi.x {
        for z in lo.z..=hi.z {
            for y in lo.y..=hi.y {
                positions.push(Pos { x, y, z });
            }
        }
    }
    // Batch loaded-state reads and skip the three air states before requesting
    // collision shapes. This keeps the large released scan out of per-air-cell FFI.
    let content = crate::CONTENT.get()?;
    let air =
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id));
    let mut obstacles = Vec::new();
    for batch in positions.chunks(1024) {
        let mut states = vec![moddedmc_api::content::UNLOADED_STATE; batch.len()];
        if !world.read(batch, &mut states) {
            return None;
        }
        for (&pos, state) in batch.iter().zip(states) {
            if state == moddedmc_api::content::UNLOADED_STATE {
                return None;
            }
            if air.contains(&Some(state)) {
                continue;
            }
            let offset = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
            obstacles.extend(
                world
                    .collision_shape(pos)?
                    .into_iter()
                    .map(|shape| CollisionBox {
                        min: super::add(shape.min, offset),
                        max: super::add(shape.max, offset),
                    }),
            );
        }
    }
    Some(Column {
        lower,
        upper,
        obstacles,
    })
}

fn fit_height(wanted: f64, space: &Space, height: f64) -> Option<f64> {
    let min = space.lower + 1.5;
    let max = space.upper - height - 1.5;
    (space.clear && min <= max).then(|| wanted.clamp(min, max))
}

/// AutonomousFlightBehaviour.buildAutonomousDiveTarget.
fn dive_height(current_y: f64, floor: f64, distance: f64) -> Option<f64> {
    let min = floor + 10.0;
    let max = current_y - 2.0;
    (distance >= 8.0 && min <= max)
        .then(|| (current_y - distance * 34.0_f64.to_radians().tan()).clamp(min, max))
}

fn cruise_target(
    space: &mut FlightSpace,
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    p: Profile,
    now: u64,
    wider: bool,
) -> Option<Cruise> {
    let ignivorus = MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some("saintsdragons:ignivorus");
    // Ignivorus retries the complete sixteen-candidate search up to ten times.
    for _ in 0..if ignivorus { 10 } else { 1 } {
        let cruise = cruise_candidate(space, world, mob, view, p, now, wider);
        if let Some(cruise) = cruise
            && (!ignivorus || crate::roost::allows_wander_target(world, mob, cruise.target))
        {
            return Some(cruise);
        }
    }
    None
}

fn cruise_candidate(
    space: &mut FlightSpace,
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    p: Profile,
    now: u64,
    wider: bool,
) -> Option<Cruise> {
    let body = mob.body()?;
    let height = body.max[1] - body.min[1];
    let at = view.position;
    let local = space.observe(world, at, body, at, now)?;
    let enclosed = local.ceiling.is_some();
    let wanted = local.floor.map_or(at[1], |floor| {
        floor
            + p.max_height.min(if enclosed {
                5.0
            } else {
                15.0 + random_unit() * 20.0
            })
    });
    let wanted = fit_height(wanted.clamp(at[1] - 6.0, at[1] + 6.0), &local, height)?;
    for attempt in 0..16 {
        let nearby = enclosed || attempt >= 8;
        let range = if nearby {
            6.0 + random_unit() * 18.0
        } else {
            (p.range.0 + random_unit() * p.range.1).min(192.0)
        };
        let turn = if nearby || wider { 360.0 } else { 180.0 };
        let angle = (f64::from(view.yaw) + (random_unit() - 0.5) * turn).to_radians();
        let mut target = [
            at[0] - angle.sin() * range,
            wanted + (random_unit() - 0.5) * 3.0,
            at[2] + angle.cos() * range,
        ];
        let Some(there) = space.observe(world, target, body, at, now) else {
            continue;
        };
        let Some(y) = fit_height(target[1], &there, height) else {
            continue;
        };
        if (y - at[1]).abs() > 8.0 {
            continue;
        }
        target[1] = y;
        if !corridor(world, body, at, target)
            || !crate::flight_route::box_clear(world, mob, body, at, offset(target, at))
        {
            continue;
        }
        let mut dive = false;
        if !view.on_ground
            && world.weather_state().is_some_and(|w| !w.raining)
            && !enclosed
            && local.floor.is_some_and(|floor| at[1] - floor >= 28.0)
            && there.ceiling.is_none()
            && random(3) == 0
            && let Some(y) = there
                .floor
                .and_then(|floor| dive_height(at[1], floor, range))
        {
            let diving = [target[0], y, target[2]];
            if corridor(world, body, at, diving)
                && crate::flight_route::box_clear(world, mob, body, at, offset(diving, at))
            {
                target = diving;
                dive = true;
            }
        }
        return Some(Cruise {
            target,
            since: now,
            dive,
        });
    }
    None
}

/// RideableFlyingDragon.isOverStandardFlightDanger.
fn danger(world: World<'_>, at: [f64; 3]) -> bool {
    let pos = cell(at);
    let mut near_fluid = false;
    for i in 1..=25 {
        let p = Pos {
            y: pos.y - i,
            ..pos
        };
        let Some(shape) = world.collision_shape(p) else {
            return near_fluid;
        };
        if !shape.is_empty() || world.face_sturdy(p, 1) {
            return near_fluid;
        }
        if i <= 10 && world.fluid_id(p).is_some_and(|id| id != "minecraft:empty") {
            near_fluid = true;
        }
    }
    near_fluid
        || moddedmc_api::worldgen_lookup::require()
            .ok()
            .and_then(|lookup| lookup.height_bounds(world))
            .is_some_and(|(min, _)| pos.y < min + 20)
}

/// A dragon already just above dry support need not climb to a landing approach.
/// Allow native collision on the last downward step, even under a low ceiling.
fn local_touchdown(world: World<'_>, mob: Entity<'_>, view: EntityView) -> Option<[f64; 3]> {
    let body = mob.body()?;
    let pos = cell(view.position);
    for i in 0..=3 {
        let support = Pos {
            y: pos.y - i,
            ..pos
        };
        if world.fluid_id(support).as_deref() != Some("minecraft:empty") {
            return None;
        }
        if world.collision_shape(support)?.is_empty() {
            continue;
        }
        let dy = f64::from(support.y) + 1.0 - view.position[1];
        if !(-3.0..=0.0).contains(&dy)
            || !world.face_sturdy(support, 1)
            || !clear(world, body, [0.0; 3], [0.0, dy, 0.0])
        {
            return None;
        }
        return Some([0.0, (view.motion[1] * 0.4 - 0.096).clamp(-0.65, -0.08), 0.0]);
    }
    None
}

fn land(world: World<'_>, mob: Entity<'_>, view: EntityView, anchor: [f64; 3]) -> bool {
    if let Some(mobs) = MOBS.get() {
        mobs.set_no_gravity(mob, true);
    }
    let local = local_touchdown(world, mob, view);
    let motion = if let Some(motion) = local {
        if !view.on_ground {
            crate::landing::note_descent(mob);
        }
        motion
    } else {
        crate::landing::motion(world, mob, view, anchor, 0.0, 0.7)
    };
    mob.reset_fall_distance();
    crate::combat::air::update_pitch(mob, view, motion, false);
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    });
    local.is_none() && crate::landing::search_exhausted(mob.id())
}

// DragonAIMovementController.java:413-427: water contact completes an aquatic landing.
fn water_landing(species: &str, contact: Option<(bool, bool, bool)>) -> bool {
    species == "volitans" && contact.is_some_and(|(water, _, lava)| water && !lava)
}

// AutonomousFlightBehaviour.java:192-209: only established flight can roll to land.
fn may_roll_landing(
    grounded: bool,
    taking_off: bool,
    landing: bool,
    roll: impl FnOnce() -> bool,
) -> bool {
    !grounded && !taking_off && !landing && roll()
}

// DragonFlightSpace.java:171-188: prefer level flight along momentum, then turn.
fn recovery_target(
    origin: [f64; 3],
    motion: [f64; 3],
    yaw: f32,
    mut clear: impl FnMut([f64; 3]) -> bool,
) -> Option<[f64; 3]> {
    let heading = if motion[0] * motion[0] + motion[2] * motion[2] > 0.01 {
        (-motion[0]).atan2(motion[2])
    } else {
        f64::from(yaw).to_radians()
    };
    for turn in [0.0_f64, 30.0, -30.0, 60.0, -60.0, 90.0, -90.0, 180.0] {
        let angle = heading + turn.to_radians();
        for range in [48.0, 24.0, 12.0] {
            let target = [
                origin[0] - angle.sin() * range,
                origin[1],
                origin[2] + angle.cos() * range,
            ];
            if clear(target) {
                return Some(target);
            }
        }
    }
    None
}
pub(super) fn goal(
    phase: u32,
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    state: &mut FlightState,
    now: u64,
    species: &str,
) -> bool {
    let (Some(ai), Some(mobs)) = (MOB_AI.get(), MOBS.get()) else {
        return false;
    };
    let Some(weather) = world.weather_state() else {
        return false;
    };
    let cinder = species == "cindervane";
    let mut p = profile(
        species,
        weather.thundering && weather.raining,
        weather.raining,
    );
    let free =
        mobs.passengers(mob).is_empty() && mob.vehicle().is_none() && ai.target(mob).is_none();
    let protecting = crate::family::protecting(mob.id())
        && (!matches!(species, "cindervane" | "raevyx") || !danger(world, view.position));
    let storm = species == "raevyx" && crate::combat_raevyx::storm_casting(mob);
    let night = world
        .day_time()
        .is_some_and(|time| cindervane_night(time.ticks));
    if cinder && night {
        p.keep = 100;
    }
    let phase_two = species == "ignivorus" && crate::combat_ignivorus::phase_two(mob);
    let restricted = (species == "cindervane"
        && view.on_ground
        && crate::cindervane_wild::assigned_follower(mob))
        || (species == "ignivorus" && crate::roost::suspends_wandering(world, mob))
        || phase_two;
    let contact = mob.water_contact();
    let wet = contact.is_some_and(|(water, _, lava)| water || lava)
        || world.fluid_id(cell(view.position)).as_deref() != Some("minecraft:empty");
    match phase {
        goal_phase::CAN_START => {
            if cinder {
                p.landing_cooldown = cindervane_landing_cooldown(
                    &mut state.cindervane_weather,
                    weather.thundering && weather.raining,
                    weather.raining,
                );
            }
            if (protecting || (phase_two && !wet)) && free && !view.on_ground && !storm {
                state.pending = None;
                return true;
            }
            if !free
                || restricted
                || wet
                || protecting
                || taming::is_tamed(mob)
                || crate::eggs::is_juvenile(mob)
                || storm
                || (view.on_ground && now.saturating_sub(state.last_landing) < p.landing_cooldown)
                || now < state.retry
            {
                return false;
            }
            let force = danger(world, view.position);
            // The Java base behaviour permits emergency flight over danger
            // even when ordinary wild-night takeoff is suppressed.
            if cinder && night && view.on_ground && !force {
                return false;
            }
            // Java's isFlying is an explicit flight state, not !onGround.
            // A newly spawned or falling carrier must settle under native gravity.
            if !view.on_ground && !force {
                return false;
            }
            state.retry = now + p.decision + random((p.decision / 2).max(1));
            let should_fly = force
                || random(p.takeoff) == 0
                    && mob
                        .body()
                        .is_some_and(|body| clear(world, body, [0.0; 3], [0.0, 3.0, 0.0]));
            if !should_fly {
                return false;
            }
            state.pending = cruise_target(&mut state.space, world, mob, view, p, now, false);
            state.pending.is_some() || !view.on_ground
        }
        goal_phase::START => {
            let cruise = state.pending.take();
            let takeoff = species == "volitans" && view.on_ground && cruise.is_some();
            state.active = Some(Flight {
                home: view.position,
                heading: f64::from(view.yaw).to_radians(),
                start: now,
                landing: cruise.is_none(),
                takeoff,
                released: false,
                cruise,
            });
            ai.stop(mob);
            false
        }
        goal_phase::CONTINUE => {
            let Some(flight) = state.active.as_mut() else {
                return false;
            };
            if !free || storm || water_landing(species, contact) {
                return false;
            }
            let landing = protecting
                || restricted
                || wet
                || taming::is_tamed(mob)
                || may_roll_landing(view.on_ground, flight.takeoff, flight.landing, || {
                    random(p.keep) == 0 && !danger(world, view.position)
                });
            if landing && !flight.landing {
                flight.home = view.position;
                flight.landing = true;
                flight.cruise = None;
                crate::flight_route::forget(mob.id());
            }
            !flight.landing || !view.on_ground
        }
        goal_phase::STOP => {
            crate::flight_route::forget(mob.id());
            crate::landing::forget(mob.id());
            if mobs.passengers(mob).is_empty() {
                mobs.set_no_gravity(mob, false);
            }
            state.active = None;
            state.pending = None;
            if view.on_ground || water_landing(species, contact) {
                state.last_landing = now;
            }
            false
        }
        goal_phase::TICK => {
            let Some(flight) = state.active.as_mut() else {
                return false;
            };
            if flight.landing {
                if view.on_ground || water_landing(species, contact) {
                    return false;
                }
                // A failed landing search may reposition before searching again.
                // Keep the landing request latched while the recovery flight runs.
                if let Some(recovery) = flight.cruise {
                    if !wet
                        && length_squared(offset(recovery.target, view.position)) > 9.0
                        && now.saturating_sub(recovery.since) <= p.target_age
                        && !crate::flight_route::exhausted(mob.id(), recovery.target)
                    {
                        crate::combat::air::steer_flight(
                            world,
                            mob,
                            view,
                            recovery.target,
                            None,
                            0.7,
                            12.0,
                            true,
                            false,
                            3.0,
                            crate::combat::air::AirPurpose::Cruise,
                        );
                        return false;
                    }
                    flight.cruise = None;
                    flight.home = view.position;
                    crate::flight_route::forget(mob.id());
                    crate::landing::reanchor_recovery(mob.id(), flight.home, now);
                }
                if land(world, mob, view, flight.home) && !wet {
                    flight.cruise = mob
                        .body()
                        .and_then(|body| {
                            recovery_target(view.position, view.motion, view.yaw, |target| {
                                corridor(world, body, view.position, target)
                                    && crate::flight_route::box_clear(
                                        world,
                                        mob,
                                        body,
                                        view.position,
                                        offset(target, view.position),
                                    )
                            })
                        })
                        .map(|target| Cruise {
                            target,
                            since: now,
                            dive: false,
                        });
                    if flight.cruise.is_some() {
                        crate::flight_route::forget(mob.id());
                    }
                }
                return false;
            }
            let Some(cruise) = flight.cruise else {
                return false;
            };
            if flight.takeoff {
                let age = now.saturating_sub(flight.start);
                if let Some(motion) = volitans_takeoff_motion(age, view.on_ground) {
                    if age >= 15
                        && !mob
                            .body()
                            .is_some_and(|body| clear(world, body, [0.0; 3], [0.0, 1.5, 0.0]))
                    {
                        flight.landing = true;
                        flight.cruise = None;
                        return false;
                    }
                    mob.change(&EntityChange {
                        mask: SET_MOTION,
                        motion,
                        ..Default::default()
                    });
                    if age >= 15 {
                        mobs.set_no_gravity(mob, true);
                        mob.reset_fall_distance();
                    }
                    return false;
                }
                if age >= 31 {
                    flight.takeoff = false;
                    if view.on_ground {
                        flight.landing = true;
                        flight.cruise = None;
                        return false;
                    }
                }
            }
            let distance = length_squared(offset(cruise.target, view.position));
            let exhausted = crate::flight_route::exhausted(mob.id(), cruise.target);
            let invalid = now.is_multiple_of(20)
                && mob.body().is_none_or(|body| {
                    !corridor(world, body, view.position, cruise.target)
                        || !crate::flight_route::box_clear(
                            world,
                            mob,
                            body,
                            view.position,
                            offset(cruise.target, view.position),
                        )
                });
            let retarget = distance < p.reached_sq && !view.on_ground
                || now.saturating_sub(cruise.since) > p.target_age
                || exhausted
                || invalid;
            if retarget {
                flight.cruise =
                    cruise_target(&mut state.space, world, mob, view, p, now, exhausted);
            }
            if let Some(cruise) = flight.cruise {
                let speed = crate::combat::air::flight_speed(mob, species, p.base_speed)
                    * if cruise.dive {
                        p.dive_speed
                    } else {
                        p.cruise_speed
                    };
                crate::combat::air::steer_flight(
                    world,
                    mob,
                    view,
                    cruise.target,
                    None,
                    speed,
                    12.0,
                    !cruise.dive,
                    cruise.dive,
                    0.0,
                    if cruise.dive {
                        crate::combat::air::AirPurpose::Dive
                    } else {
                        crate::combat::air::AirPurpose::Cruise
                    },
                );
            } else {
                flight.home = view.position;
                flight.landing = true;
                crate::flight_route::forget(mob.id());
            }
            false
        }
        _ => false,
    }
}

// Volitans begins lifting after 15 ticks, with a 31-tick takeoff animation.
fn volitans_takeoff_motion(age: u64, grounded: bool) -> Option<[f64; 3]> {
    if age < 15 {
        Some([0.0; 3])
    } else if age < 31 && grounded {
        Some([0.0, 0.12, 0.0])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_landing_roll_requires_safe_established_flight() {
        assert!(may_roll_landing(false, false, false, || true));
        assert!(!may_roll_landing(true, false, false, || panic!(
            "grounded roll"
        )));
        assert!(!may_roll_landing(false, true, false, || panic!(
            "takeoff roll"
        )));
        assert!(!may_roll_landing(false, false, true, || panic!(
            "landing roll"
        )));
        assert!(!may_roll_landing(false, false, false, || false));
    }

    #[test]
    fn landing_recovery_checks_level_forward_ranges_before_turning() {
        // DragonFlightSpace.java:171-188.
        let origin = [0.0, 70.0, 0.0];
        let mut attempts = Vec::new();
        let target = recovery_target(origin, [0.0, 0.0, 1.0], 90.0, |point| {
            attempts.push(point);
            attempts.len() == 4
        })
        .unwrap();
        assert_eq!(
            &attempts[..3],
            &[[0.0, 70.0, 48.0], [0.0, 70.0, 24.0], [0.0, 70.0, 12.0]]
        );
        assert!((target[0] + 24.0).abs() < 1e-8);
        assert_eq!(target[1], 70.0);
        assert_eq!(recovery_target(origin, [0.0; 3], 0.0, |_| false), None);
    }

    #[test]
    fn only_volitans_water_contact_completes_aquatic_landing() {
        assert!(water_landing("volitans", Some((true, false, false))));
        assert!(!water_landing("volitans", Some((true, false, true))));
        assert!(!water_landing("volitans", None));
        assert!(!water_landing("raevyx", Some((true, false, false))));
    }

    #[test]
    fn volitans_autonomous_takeoff_delay_and_handoff() {
        assert_eq!(volitans_takeoff_motion(14, true), Some([0.0; 3]));
        assert_eq!(volitans_takeoff_motion(15, true), Some([0.0, 0.12, 0.0]));
        assert_eq!(volitans_takeoff_motion(16, false), None);
        assert_eq!(volitans_takeoff_motion(30, true), Some([0.0, 0.12, 0.0]));
        assert_eq!(volitans_takeoff_motion(31, true), None);
    }

    #[test]
    fn cindervane_night_and_weather_follow_release() {
        assert!(!cindervane_night(12999));
        assert!(cindervane_night(13000));
        assert!(cindervane_night(22999));
        assert!(!cindervane_night(23000));
        assert!(cindervane_night(37000));
        let mut previous = None;
        assert_eq!(cindervane_landing_cooldown(&mut previous, false, false), 40);
        assert_eq!(cindervane_landing_cooldown(&mut previous, false, true), 0);
        assert_eq!(cindervane_landing_cooldown(&mut previous, false, true), 10);
        assert_eq!(cindervane_landing_cooldown(&mut previous, true, true), 0);
        assert_eq!(cindervane_landing_cooldown(&mut previous, true, true), 0);
        assert_eq!(cindervane_landing_cooldown(&mut previous, false, false), 40);
        assert_eq!(cindervane_landing_cooldown(&mut previous, false, true), 0);
    }

    #[test]
    fn weather_profile_matches_release() {
        let clear = profile("raevyx", false, false);
        let rain = profile("raevyx", false, true);
        let thunder = profile("raevyx", true, true);
        assert_eq!(
            (
                clear.landing_cooldown,
                clear.decision,
                clear.takeoff,
                clear.keep,
                clear.max_height
            ),
            (100, 25, 80, 200, 50.0)
        );
        assert_eq!(
            (rain.decision, rain.takeoff, rain.keep, rain.max_height),
            (25, 80, 200, 70.0)
        );
        assert_eq!(
            (
                thunder.landing_cooldown,
                thunder.decision,
                thunder.takeoff,
                thunder.keep,
                thunder.max_height
            ),
            (0, 2, 4, 3000, 90.0)
        );
    }

    #[test]
    fn dive_pulls_out_above_ground() {
        assert_eq!(dive_height(50.0, 20.0, 80.0), Some(30.0));
        assert_eq!(
            dive_height(50.0, 20.0, 10.0),
            Some(50.0 - 10.0 * 34.0_f64.to_radians().tan())
        );
        assert_eq!(dive_height(50.0, 45.0, 20.0), None);
        assert_eq!(dive_height(50.0, 20.0, 7.0), None);
    }

    #[test]
    fn cruise_height_respects_floor_and_ceiling_margins() {
        let space = Space {
            floor: Some(20.0),
            ceiling: Some(30.0),
            lower: 20.0,
            upper: 30.0,
            clear: true,
        };
        assert_eq!(fit_height(40.0, &space, 3.0), Some(25.5));
        assert_eq!(fit_height(0.0, &space, 3.0), Some(21.5));
        assert_eq!(fit_height(25.0, &space, 8.0), None);
    }

    #[test]
    fn clearance_measures_off_center_obstacles_and_rejects_intersections() {
        let mut column = Column {
            lower: 0.0,
            upper: 40.0,
            obstacles: vec![
                CollisionBox {
                    min: [2.0, 8.0, 2.0],
                    max: [3.0, 10.0, 3.0],
                },
                CollisionBox {
                    min: [2.0, 18.0, 2.0],
                    max: [3.0, 19.0, 3.0],
                },
                CollisionBox {
                    min: [4.0, 12.0, 0.0],
                    max: [5.0, 13.0, 1.0],
                },
            ],
        };
        let body = CollisionBox {
            min: [0.0, 12.0, 0.0],
            max: [4.0, 16.0, 4.0],
        };
        let measured = column.measure(body);
        assert_eq!(
            (measured.floor, measured.ceiling, measured.clear),
            (Some(10.0), Some(18.0), true)
        );
        column.obstacles.push(CollisionBox {
            min: [0.0, 13.0, 0.0],
            max: [1.0, 14.0, 1.0],
        });
        assert!(fit_height(12.0, &column.measure(body), 4.0).is_none());
    }
}
