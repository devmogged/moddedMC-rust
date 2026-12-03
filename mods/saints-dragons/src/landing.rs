//! DragonLandingSites and FlightLandingMotion, shared by autonomous and pack flight.
use crate::{
    MOB_AI, MOBS,
    flight::{add, cell, length_squared, offset},
};
use moddedmc_api::{
    Pos,
    abi::heightmap,
    content::World,
    entities::{Entity, EntityBody, EntityChange, EntityView, SET_MOTION},
    mob_ai::goal_phase,
    tick_count,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

type Point = [f64; 3];
const TOUCHDOWN_HEIGHT: f64 = 3.0;
#[derive(Default)]
struct Search {
    anchor: Point,
    separation: f64,
    sample: usize,
    best: Option<(Point, f64)>,
    water: Option<(Point, f64)>,
    selected: Option<Point>,
    touched: u64,
}
static SEARCHES: LazyLock<Mutex<HashMap<i32, Search>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub const RECOVERY: u64 = 644;
#[derive(Default)]
struct Recovery {
    descent_at: u64,
    until: u64,
}
impl Recovery {
    fn recent_descent(&self, now: u64) -> bool {
        self.until == 0 && now.saturating_sub(self.descent_at) <= 5
    }

    fn start(&mut self, now: u64, duration: u64) -> bool {
        if self.recent_descent(now) {
            self.until = now + duration;
            true
        } else {
            false
        }
    }
}
static RECOVERIES: LazyLock<Mutex<HashMap<i32, Recovery>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn recovery_supported(name: &str) -> bool {
    matches!(name, "cindervane" | "volitans" | "ignivorus")
}

fn recovery_duration(mob: Entity<'_>) -> u64 {
    match MOBS.get().and_then(|m| m.kind(mob)) {
        Some("saintsdragons:cindervane") => 34,
        Some("saintsdragons:volitans") => 23,
        Some("saintsdragons:ignivorus") => {
            ignivorus_duration(crate::combat_ignivorus::phase_two(mob))
        }
        _ => 0,
    }
}

fn ignivorus_duration(phase_two: bool) -> u64 {
    if phase_two { 20 } else { 18 }
}

pub(crate) fn note_descent(mob: Entity<'_>) {
    if recovery_duration(mob) == 0 {
        return;
    }
    let now = tick_count();
    let mut recoveries = RECOVERIES.lock().unwrap_or_else(PoisonError::into_inner);
    if now.is_multiple_of(100) {
        recoveries.retain(|_, r| now.saturating_sub(r.descent_at) <= 100);
    }
    recoveries.insert(
        mob.id(),
        Recovery {
            descent_at: now,
            until: 0,
        },
    );
}

pub fn recovery(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(v)) = (MOB_AI.get(), MOBS.get(), mob.view()) else {
        return false;
    };
    let now = tick_count();
    let mut recoveries = RECOVERIES.lock().unwrap_or_else(PoisonError::into_inner);
    if phase == goal_phase::STOP {
        recoveries.remove(&mob.id());
        return false;
    }
    let (water, lava) = mob.water_contact().map_or_else(
        || (crate::swim_route::wet(world, v.position), false),
        |(water, _, lava)| (water, lava),
    );
    let dry = !water && !lava;
    if !dry || !mobs.passengers(mob).is_empty() || mob.vehicle().is_some() {
        let descent = recoveries.remove(&mob.id());
        if water
            && mobs.kind(mob) == Some(crate::CINDERVANE)
            && mobs.passengers(mob).is_empty()
            && mob.vehicle().is_none()
            && descent.is_some_and(|state| state.recent_descent(now))
        {
            drop(recoveries);
            crate::roost::wake(mob, false, 60);
        }
        return false;
    }
    if !v.on_ground {
        return false;
    }
    let Some(state) = recoveries.get_mut(&mob.id()) else {
        return false;
    };
    match phase {
        goal_phase::CAN_START => {
            if state.start(now, recovery_duration(mob))
                && matches!(
                    mobs.kind(mob),
                    Some("saintsdragons:volitans" | "saintsdragons:ignivorus" | crate::CINDERVANE)
                )
            {
                crate::roost::wake(mob, true, 60);
            }
            state.until > now
        }
        goal_phase::CONTINUE => state.until > now,
        goal_phase::START | goal_phase::TICK => {
            ai.stop(mob);
            mobs.set_no_gravity(mob, false);
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0, v.motion[1].min(0.0), 0.0],
                ..Default::default()
            });
            false
        }
        _ => false,
    }
}

pub fn forget(id: i32) {
    SEARCHES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

/// True only after this tick's search exhausted all columns without a site.
pub(crate) fn search_exhausted(id: i32) -> bool {
    SEARCHES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
        .is_some_and(|s| s.exhausted(tick_count()))
}

impl Search {
    fn exhausted(&self, now: u64) -> bool {
        self.touched == now && self.sample == 0 && self.selected.is_none()
    }
}

fn valid(
    world: World<'_>,
    mob: Entity<'_>,
    body: EntityBody,
    at: Point,
    site: Point,
    water_allowed: bool,
) -> Option<bool> {
    let translation = offset(site, at);
    if !(0..=3).all(|y| {
        crate::flight_route::box_clear(world, mob, body, at, add(translation, [0.0, y as f64, 0.0]))
    }) {
        return None;
    }
    let min = cell(add(body.min, add(translation, [0.05, -0.05, 0.05])));
    let max = cell(add(body.max, add(translation, [-0.05, -0.05, -0.05])));
    let mut dry = true;
    let mut water = water_allowed;
    for x in min.x..=max.x {
        for z in min.z..=max.z {
            let support = Pos { x, y: min.y, z };
            let shapes = world.collision_shape(support)?;
            let fluid = world.fluid_id(support)?;
            dry &= fluid == "minecraft:empty" && world.face_sturdy(support, 1);
            water &= fluid == "minecraft:water"
                && shapes.is_empty()
                && world
                    .fluid_id(Pos {
                        y: support.y - 1,
                        ..support
                    })
                    .as_deref()
                    == Some("minecraft:water")
                && world
                    .collision_shape(Pos {
                        y: support.y - 1,
                        ..support
                    })
                    .is_some_and(|s| s.is_empty());
        }
    }
    if dry {
        Some(false)
    } else if water {
        Some(true)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn site(
    world: World<'_>,
    mob: Entity<'_>,
    body: EntityBody,
    at: Point,
    anchor: Point,
    dx: f64,
    dz: f64,
    water: bool,
) -> Option<(Point, bool)> {
    let col = cell(add(anchor, [dx, 0.0, dz]));
    let top = world.surface_height(col.x, col.z, heightmap::MOTION_BLOCKING)?;
    let y = top.min(anchor[1].max(at[1]).ceil() as i32);
    for height in (y - 96..=y).rev() {
        let pos = Pos {
            x: col.x,
            y: height - 1,
            z: col.z,
        };
        let shape = world.collision_shape(pos)?;
        if shape.is_empty()
            && !crate::swim_route::wet(
                world,
                [col.x as f64 + 0.5, height as f64 - 0.5, col.z as f64 + 0.5],
            )
        {
            continue;
        }
        let point = [col.x as f64 + 0.5, height as f64, col.z as f64 + 0.5];
        return valid(world, mob, body, at, point, water).map(|is_water| (point, is_water));
    }
    None
}

fn sample(index: usize) -> Option<(f64, f64)> {
    if index == 0 {
        return Some((0.0, 0.0));
    }
    let ring = (index - 1) / 16 + 1;
    if ring > 8 {
        return None;
    }
    let angle = ((index - 1) % 16) as f64 * std::f64::consts::TAU / 16.0;
    Some((
        angle.cos() * ring as f64 * 4.0,
        angle.sin() * ring as f64 * 4.0,
    ))
}

/// Search a few loaded columns per tick. Ordinary landing prefers dry support.
pub(crate) fn choose(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    anchor: Point,
    separation: f64,
) -> Option<Point> {
    let body = mob.body()?;
    let water = crate::MOBS.get().and_then(|m| m.kind(mob)) == Some("saintsdragons:volitans");
    let now = tick_count();
    let mut searches = SEARCHES.lock().unwrap_or_else(PoisonError::into_inner);
    if now.is_multiple_of(100) {
        searches.retain(|_, s| now.saturating_sub(s.touched) <= 100);
    }
    let s = searches.entry(mob.id()).or_default();
    if length_squared(offset(s.anchor, anchor)) > 16.0
        || s.separation != separation
        || now.saturating_sub(s.touched) > 2
    {
        *s = Search {
            anchor,
            separation,
            ..Default::default()
        };
    }
    s.touched = now;
    if let Some(point) = s.selected {
        if !now.is_multiple_of(20) || valid(world, mob, body, v.position, point, water).is_some() {
            return Some(point);
        }
        *s = Search {
            anchor,
            separation,
            touched: now,
            ..Default::default()
        };
    }
    for _ in 0..4 {
        let Some((x, z)) = sample(s.sample) else {
            s.selected = s.best.or(s.water).map(|(p, _)| p);
            if s.selected.is_none() {
                s.sample = 0;
            }
            return s.selected;
        };
        s.sample += 1;
        if let Some((point, is_water)) = site(world, mob, body, v.position, anchor, x, z, water) {
            let delta = offset(point, anchor);
            let score = (delta[0].hypot(delta[2]) - separation).abs() * 2.0
                + length_squared(offset(point, v.position)).sqrt() * 0.1;
            let best = if is_water { &mut s.water } else { &mut s.best };
            if best.is_none_or(|(_, old)| score < old) {
                *best = Some((point, score));
            }
            // A dry point in the desired ring is already a useful touchdown.
            if !is_water && (delta[0].hypot(delta[2]) - separation).abs() < 1.0 {
                s.selected = Some(point);
                return s.selected;
            }
        }
    }
    None
}

fn touchdown_velocity(current: Point, delta: Point, speed: f64) -> Point {
    let horizontal = delta[0].hypot(delta[2]);
    let max = speed.min(horizontal * 0.6);
    let factor = 0.5_f64.min(max / horizontal.max(1e-8));
    let descent = speed.max(0.16).min((-delta[1] * 0.5).clamp(0.16, 0.65));
    let mut motion = [
        current[0] * 0.5 + delta[0] * factor * 0.5,
        (current[1] * 0.4 - descent * 0.6).clamp(-0.65, -0.08),
        current[2] * 0.5 + delta[2] * factor * 0.5,
    ];
    let len = motion[0].hypot(motion[2]);
    if len > max {
        motion[0] *= max / len;
        motion[2] *= max / len;
    }
    motion
}

pub fn motion(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    anchor: Point,
    separation: f64,
    speed: f64,
) -> Point {
    let Some(body) = mob.body() else {
        return [0.0; 3];
    };
    let Some(point) = choose(world, mob, v, anchor, separation) else {
        // Wait for a valid site rather than blindly sinking into an obstacle.
        return [0.0, 0.03, 0.0];
    };
    let delta = offset(point, v.position);
    if (-TOUCHDOWN_HEIGHT..=0.1).contains(&delta[1]) && delta[0].hypot(delta[2]) <= 1.0 {
        if !v.on_ground {
            note_descent(mob);
        }
        mob.reset_fall_distance();
        let velocity = touchdown_velocity(v.motion, delta, speed);
        // Check the descent to the support plane, allowing the final contact with
        // the floor itself so the native physics can establish on_ground.
        let checked = [velocity[0], velocity[1].max(delta[1].min(0.0)), velocity[2]];
        return if crate::flight_route::motion_clear(world, mob, body, v.position, checked) {
            velocity
        } else {
            [0.0; 3]
        };
    }
    let approach = add(point, [0.0, TOUCHDOWN_HEIGHT, 0.0]);
    let waypoint = crate::flight_route::waypoint(world, mob, v.position, approach, false);
    let waypoint = crate::flight_route::guide_descent(
        world,
        mob,
        body,
        v,
        waypoint,
        point,
        v.on_ground,
        false,
        speed,
    );
    let d = offset(waypoint, v.position);
    let norm = length_squared(d).sqrt().max(speed);
    let step = [
        d[0] / norm * speed,
        d[1].clamp(-0.42, 0.45),
        d[2] / norm * speed,
    ];
    if crate::flight_route::motion_clear(world, mob, body, v.position, step) {
        step
    } else {
        crate::flight_route::blocked(mob.id());
        [0.0, 0.03, 0.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_completed_unsuccessful_landing_search_needs_reposition() {
        // DragonAIMovementController.java:430-446: recover only after no safe site.
        let mut search = Search {
            touched: 10,
            sample: 4,
            ..Default::default()
        };
        assert!(!search.exhausted(10));
        search.sample = 0;
        assert!(search.exhausted(10));
        assert!(!search.exhausted(11));
        search.selected = Some([0.0; 3]);
        assert!(!search.exhausted(10));
    }
    #[test]
    fn cindervane_touchdown_is_recent_and_recovery_cannot_repeat() {
        let mut state = Recovery {
            descent_at: 100,
            until: 0,
        };
        assert!(state.recent_descent(105));
        assert!(!state.recent_descent(106));
        assert!(state.start(105, 34));
        assert_eq!(state.until, 139);
        assert!(!state.recent_descent(105));
    }
    #[test]
    fn ignivorus_touchdown_recovery_has_phase_specific_duration_and_cannot_restart() {
        for (phase_two, duration) in [(false, 18), (true, 20)] {
            let mut recovery = Recovery {
                descent_at: 100,
                until: 0,
            };
            assert!(recovery.start(101, ignivorus_duration(phase_two)));
            assert_eq!(recovery.until, 101 + duration);
            assert!(!recovery.start(102, ignivorus_duration(phase_two)));
        }
        let mut stale = Recovery {
            descent_at: 100,
            until: 0,
        };
        assert!(!stale.start(106, ignivorus_duration(false)));
    }
    #[test]
    fn final_descent_removes_upward_momentum_and_limits_horizontal_speed() {
        let m = touchdown_velocity([2.0, 1.0, 0.0], [0.2, -2.0, 0.0], 1.25);
        assert!((-0.65..=-0.08).contains(&m[1]));
        assert!(m[0].hypot(m[2]) <= 0.12 + 1e-9);
    }
}
