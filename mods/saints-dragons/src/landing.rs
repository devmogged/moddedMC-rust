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
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, PoisonError},
};

type Point = [f64; 3];
const TOUCHDOWN_HEIGHT: f64 = 3.0;
pub(crate) const FAILURE_RETRY_TICKS: u64 = 100;
#[derive(Default)]
struct Search {
    anchor: Point,
    origin: Point,
    separation: f64,
    sample: usize,
    columns: HashSet<(i32, i32)>,
    best: Option<(Point, f64)>,
    water: Option<(Point, f64)>,
    selected: Option<Point>,
    retry_until: u64,
    touched: u64,
    mode: SearchMode,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum SearchMode {
    #[default]
    Ordinary,
    Tactical,
    Water,
    Owner {
        radius: f64,
    },
}

impl SearchMode {
    fn radius(self) -> usize {
        match self {
            Self::Ordinary => 32,
            Self::Tactical | Self::Water => 24,
            Self::Owner { radius } => radius.ceil() as usize,
        }
    }

    fn allows(self, point: Point, anchor: Point) -> bool {
        match self {
            Self::Ordinary | Self::Water => true,
            Self::Tactical => tactical_allowed(point, anchor),
            Self::Owner { radius } => {
                let d = offset(point, anchor);
                d[0].hypot(d[2]) <= radius && d[1].abs() <= 4.0
            }
        }
    }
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

/// A recovery flight is part of the same failed landing request.
pub(crate) fn reanchor_recovery(id: i32, anchor: Point, now: u64) {
    let mut searches = SEARCHES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(search) = searches.get_mut(&id) {
        search.anchor = anchor;
        search.touched = now;
    }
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
    fn new(anchor: Point, origin: Point, separation: f64, now: u64) -> Self {
        Self {
            anchor,
            origin,
            separation,
            touched: now,
            ..Default::default()
        }
    }

    // DragonLandingSites.java:74-94: score every distinct column, with dry
    // ground always preferred and ties retaining the first candidate.
    fn consider(&mut self, point: Point, is_water: bool) {
        let delta = offset(point, self.anchor);
        let score = (delta[0].hypot(delta[2]) - self.separation).abs() * 2.0
            + length_squared(offset(point, self.origin)).sqrt() * 0.1;
        let best = if is_water {
            &mut self.water
        } else {
            &mut self.best
        };
        if best.is_none_or(|(_, old)| score < old) {
            *best = Some((point, score));
        }
    }

    fn finish(&mut self, now: u64) -> Option<Point> {
        self.selected = self.best.or(self.water).map(|(p, _)| p);
        if self.selected.is_none() {
            self.sample = 0;
            self.columns.clear();
            self.retry_until = now + FAILURE_RETRY_TICKS;
        }
        self.selected
    }

    fn cooling_down(&self, now: u64) -> bool {
        now < self.retry_until
    }

    fn exhausted(&self, now: u64) -> bool {
        self.retry_until == now + FAILURE_RETRY_TICKS && self.selected.is_none()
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
                        y: support.y + 1,
                        ..support
                    })
                    .as_deref()
                    == Some("minecraft:empty")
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
    col: Pos,
    anchor: Point,
    water: bool,
    mode: SearchMode,
) -> Option<(Point, bool)> {
    let (min_y, max_y) = moddedmc_api::worldgen_lookup::require()
        .ok()
        .and_then(|lookup| lookup.height_bounds(world))?;
    let reference = if mode == SearchMode::Tactical {
        anchor[1]
    } else {
        anchor[1].max(at[1])
    }
    .floor() as i32;
    let surface = world.surface_height(col.x, col.z, heightmap::MOTION_BLOCKING)?;
    let top = reference.min(max_y - 1).min(surface - 1);
    let bottom = min_y.max(top - 96);
    // The first solid or fluid cell decides the column; an obstructed
    // surface cannot authorize a descent to a lower layer.
    for y in (bottom..=top).rev() {
        let pos = Pos { y, ..col };
        let fluid = world.fluid_id(pos)?;
        let shape = world.collision_shape(pos)?;
        match column_surface(&fluid, shape.is_empty(), y < reference, water) {
            ColumnSurface::Continue => continue,
            ColumnSurface::Blocked => return None,
            ColumnSurface::Dry if mode == SearchMode::Water || !world.face_sturdy(pos, 1) => {
                return None;
            }
            ColumnSurface::Dry | ColumnSurface::Water => {
                let point = [
                    f64::from(col.x) + 0.5,
                    f64::from(y) + 1.0,
                    f64::from(col.z) + 0.5,
                ];
                return valid(world, mob, body, at, point, water)
                    .filter(|is_water| mode != SearchMode::Water || *is_water)
                    .map(|is_water| (point, is_water));
            }
        }
    }
    None
}

#[derive(Debug, PartialEq, Eq)]
enum ColumnSurface {
    Continue,
    Blocked,
    Dry,
    Water,
}

fn column_surface(
    fluid: &str,
    empty_shape: bool,
    below_reference: bool,
    allow_water: bool,
) -> ColumnSurface {
    match fluid {
        "minecraft:empty" if empty_shape => ColumnSurface::Continue,
        "minecraft:empty" if below_reference => ColumnSurface::Dry,
        "minecraft:water" if allow_water && empty_shape => ColumnSurface::Water,
        _ => ColumnSurface::Blocked,
    }
}

fn sample(index: usize, radius: usize) -> Option<(f64, f64)> {
    if index == 0 {
        return Some((0.0, 0.0));
    }
    let ring = (index - 1) / 16 + 1;
    if ring * 4 > radius {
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
    choose_mode(world, mob, v, anchor, separation, SearchMode::Ordinary)
}

/// Tactical landing samples the target's own elevation and uses the released
/// bounded search rather than the autonomous flight's 32-block score search.
pub(crate) fn choose_tactical(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    anchor: Point,
) -> Option<Point> {
    choose_mode(world, mob, v, anchor, 0.0, SearchMode::Tactical)
}

pub(crate) fn choose_water(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    anchor: Point,
    separation: f64,
) -> Option<Point> {
    choose_mode(world, mob, v, anchor, separation, SearchMode::Water)
}

pub(crate) fn choose_owner(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    anchor: Point,
    stop: f64,
    radius: f64,
) -> Option<Point> {
    choose_mode(world, mob, v, anchor, stop, SearchMode::Owner { radius })
}

fn tactical_allowed(point: Point, anchor: Point) -> bool {
    let d = offset(point, anchor);
    d[0].hypot(d[2]) <= 24.0 && d[1].abs() <= 3.5
}

fn tactical_sample(index: usize, mut draw: impl FnMut(u64) -> u64) -> Option<(f64, f64)> {
    if index == 0 {
        return Some((0.0, 0.0));
    }
    let radius = ((index - 1) / 18 + 1) * 4;
    if radius > 24 {
        return None;
    }
    let width = (2 * radius + 1) as u64;
    Some((
        draw(width) as f64 - radius as f64,
        draw(width) as f64 - radius as f64,
    ))
}

fn choose_mode(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    anchor: Point,
    separation: f64,
    mode: SearchMode,
) -> Option<Point> {
    let body = mob.body()?;
    let water = mode != SearchMode::Tactical
        && crate::MOBS.get().and_then(|m| m.kind(mob)) == Some("saintsdragons:volitans");
    if mode == SearchMode::Water && !water {
        return None;
    }
    let now = tick_count();
    let mut searches = SEARCHES.lock().unwrap_or_else(PoisonError::into_inner);
    if now.is_multiple_of(100) {
        searches.retain(|_, s| now.saturating_sub(s.touched) <= 100);
    }
    let s = searches
        .entry(mob.id())
        .or_insert_with(|| Search::new(anchor, v.position, separation, now));
    if s.mode != mode
        || length_squared(offset(s.anchor, anchor)) > 16.0
        || s.separation != separation
        || (!s.cooling_down(now) && now.saturating_sub(s.touched) > 2)
    {
        *s = Search::new(anchor, v.position, separation, now);
    }
    if s.cooling_down(now) {
        s.touched = now;
        return None;
    }
    if s.sample == 0 && s.selected.is_none() {
        *s = Search::new(anchor, v.position, separation, now);
    }
    s.mode = mode;
    s.touched = now;
    if let Some(point) = s.selected {
        if mode.allows(point, anchor)
            && (!now.is_multiple_of(20)
                || valid(world, mob, body, v.position, point, water)
                    .is_some_and(|is_water| mode != SearchMode::Water || is_water))
        {
            return Some(point);
        }
        *s = Search::new(anchor, v.position, separation, now);
        s.mode = mode;
    }
    for _ in 0..4 {
        let next = if mode == SearchMode::Tactical {
            tactical_sample(s.sample, crate::ai::random)
        } else {
            sample(s.sample, mode.radius())
        };
        let Some((x, z)) = next else {
            return s.finish(now);
        };
        s.sample += 1;
        let col = cell(add(s.anchor, [x, 0.0, z]));
        if !s.columns.insert((col.x, col.z)) {
            continue;
        }
        if let Some((point, is_water)) = site(
            world,
            mob,
            body,
            v.position,
            col,
            s.anchor,
            water && s.best.is_none(),
            mode,
        ) {
            if !mode.allows(point, anchor) {
                continue;
            }
            if mode == SearchMode::Tactical {
                s.selected = Some(point);
                return s.selected;
            }
            s.consider(point, is_water);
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
    let point = choose(world, mob, v, anchor, separation);
    motion_to(world, mob, v, point, speed)
}

pub(crate) fn motion_to(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    point: Option<Point>,
    speed: f64,
) -> Point {
    let Some(body) = mob.body() else {
        return [0.0; 3];
    };
    let Some(point) = point else {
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
    fn tactical_search_starts_at_target_and_stays_within_released_bounds() {
        assert_eq!(
            tactical_sample(0, |_| panic!("center needs no random draw")),
            Some((0.0, 0.0))
        );
        assert_eq!(tactical_sample(1, |_| 0), Some((-4.0, -4.0)));
        assert_eq!(tactical_sample(108, |n| n - 1), Some((24.0, 24.0)));
        assert_eq!(tactical_sample(109, |_| 0), None);
        assert!(tactical_allowed([24.0, 3.5, 0.0], [0.0; 3]));
        assert!(!tactical_allowed([24.0, 0.0, 24.0], [0.0; 3]));
        assert!(!tactical_allowed([0.0, 3.51, 0.0], [0.0; 3]));
    }

    #[test]
    fn landing_columns_stop_on_blocked_support_or_fluid() {
        use ColumnSurface::{Blocked, Continue, Dry, Water};
        assert_eq!(
            column_surface("minecraft:empty", true, false, false),
            Continue
        );
        assert_eq!(
            column_surface("minecraft:empty", false, false, true),
            Blocked
        );
        assert_eq!(column_surface("minecraft:empty", false, true, true), Dry);
        assert_eq!(column_surface("minecraft:water", true, false, true), Water);
        assert_eq!(
            column_surface("minecraft:water", false, true, true),
            Blocked
        );
        assert_eq!(
            column_surface("minecraft:water", true, true, false),
            Blocked
        );
        assert_eq!(
            column_surface("minecraft:flowing_water", true, true, true),
            Blocked
        );
        assert_eq!(column_surface("minecraft:lava", true, true, true), Blocked);
    }

    #[test]
    fn landing_scores_the_whole_ring_and_prefers_dry_ground() {
        // DragonLandingSites.java:61-94: no early return for a near-perfect ring.
        let mut search = Search::new([0.0; 3], [10.0, 10.0, 0.0], 5.0, 1);
        let first = [-5.0, 0.0, 0.0];
        let closer = [5.0, 0.0, 0.0];
        search.consider(first, false);
        assert!(search.selected.is_none());
        search.consider(closer, false);
        search.consider([5.0, 10.0, 0.0], true);
        assert_eq!(search.finish(2), Some(closer));
    }

    #[test]
    fn water_is_a_fallback_and_score_ties_keep_first_column() {
        // DragonLandingSites.java:74-94: strict comparison and dry-first result.
        let mut search = Search::new([0.0; 3], [0.0; 3], 5.0, 1);
        search.consider([5.0, 0.0, 0.0], true);
        search.consider([-5.0, 0.0, 0.0], true);
        assert_eq!(search.finish(2), Some([5.0, 0.0, 0.0]));
    }

    #[test]
    fn only_completed_unsuccessful_landing_search_needs_reposition() {
        // DragonAIMovementController.java:35, 296-305, 430-446:
        // recover only after no safe site, then wait 100 ticks.
        let mut search = Search {
            touched: 10,
            sample: 4,
            ..Default::default()
        };
        assert!(!search.exhausted(10));
        assert_eq!(search.finish(10), None);
        assert!(search.exhausted(10));
        assert!(!search.exhausted(11));
        assert!(search.cooling_down(109));
        assert!(!search.cooling_down(110));
        let replacement = Search::new([10.0, 0.0, 0.0], [0.0; 3], 0.0, 11);
        assert!(!replacement.cooling_down(11));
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
