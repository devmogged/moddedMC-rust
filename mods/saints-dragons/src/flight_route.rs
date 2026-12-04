//! AsyncDragonPathfinder / AsyncFlightPathSearch (0.9.88), advanced on content ticks.
use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap, HashSet, VecDeque},
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use moddedmc_api::{Pos, abi::CollisionBox, content::World, entities::Entity, tick_count};

use crate::flight::{add, cell, length_squared, offset};

type Point = [f64; 3];
type Key = [i32; 3];
const MAX_VISITED: usize = 5000;
const MAX_ROUTE: f64 = 128.0;
const MAX_SHORTCUT: f64 = 24.0;
const SWEEP_LENGTH: f64 = 4.0;
const WEIGHT: f64 = 1.25;
const GOAL_SWEEP_INTERVAL: usize = 16;
const EPS: f64 = 1.0e-7;
// One content tick advances at most this many search steps across all dimensions.
const TICK_STEPS: usize = 16;
const TICK_TIME: Duration = Duration::from_micros(350);
const TICK_CELL_READS: usize = 128;
#[derive(Clone, Copy)]
struct TickLimits {
    steps: usize,
    time: Duration,
    cell_reads: usize,
}
const TICK_LIMITS: TickLimits = TickLimits {
    steps: TICK_STEPS,
    time: TICK_TIME,
    cell_reads: TICK_CELL_READS,
};
const MAX_REQUESTS: usize = 34; // Java's two workers + 32 waiting requests.
const LEASE: u64 = 40;

fn key(p: Point) -> Key {
    p.map(|v| v.floor() as i32)
}
fn center(p: Key) -> Point {
    p.map(|v| f64::from(v) + 0.5)
}
fn distance(a: Point, b: Point) -> f64 {
    length_squared(offset(a, b)).sqrt()
}

// AsyncFlightController.java:105-118 and AsyncFlightPathResolver.java:254-267.
fn air_lookahead_distance(motion: Point) -> f64 {
    (6.0 + length_squared(motion).sqrt() * 8.0).clamp(6.0, 24.0)
}

fn safe_direct_air_lookahead(
    at: Point,
    target: Point,
    lookahead: f64,
    mut clear: impl FnMut(Point) -> bool,
) -> Option<Point> {
    let delta = offset(target, at);
    let length = length_squared(delta).sqrt();
    if length < 1.0e-4 {
        return Some(target);
    }
    let point = if length > lookahead {
        add(at, scale(delta, lookahead / length))
    } else {
        target
    };
    clear(point).then_some(point)
}

/// FlightRoutePolicy.needsNewRoute: an altitude or heading change can invalidate
/// the current flight corridor even when the target has moved fewer than four blocks.
fn needs_new_flight_route(at: Point, planned: Point, target: Point) -> bool {
    if length_squared(offset(planned, target)) >= 16.0 || (planned[1] - target[1]).abs() >= 2.0 {
        return true;
    }
    let previous = offset(planned, at);
    let next = offset(target, at);
    let previous_length = previous[0].hypot(previous[2]);
    let next_length = next[0].hypot(next[2]);
    previous_length >= 1.0
        && next_length >= 1.0
        && (previous[0] * next[0] + previous[2] * next[2]) / (previous_length * next_length) < 0.75
}

/// Swarm flight follows the furthest consecutive visible node within four
/// blocks, advancing past intermediate nodes reached within 1.25 blocks.
fn swarm_lookahead(
    points: &mut VecDeque<Point>,
    history: &mut VecDeque<Point>,
    at: Point,
    mut clear: impl FnMut(Point) -> bool,
) -> Option<Point> {
    while points.len() > 1 && points.front().is_some_and(|&p| distance(at, p) < 1.25) {
        if let Some(point) = points.pop_front() {
            remember_path_node(history, point);
        }
    }
    let first = *points.front()?;
    if !clear(first) {
        return None;
    }
    let mut selected = 0;
    for (index, &point) in points.iter().enumerate().skip(1) {
        if distance(at, point) > 4.0 || !clear(point) {
            break;
        }
        selected = index;
    }
    for point in points.drain(..selected) {
        remember_path_node(history, point);
    }
    points.front().copied()
}

// AsyncSwimController.recoverPathProgress and getCurrentLookAhead. The
// consumed predecessor remains in Route.anchor so a displaced swimmer can
// recover its progress along the next six segments without backtracking.
fn swim_lookahead(
    route: &mut Route,
    at: Point,
    reached: f64,
    lookahead: f64,
    arrival: f64,
    mut clear: impl FnMut(Point) -> bool,
) -> Option<Point> {
    if route.points.len() > 1 {
        let mut start = route.anchor;
        let mut best = (f64::INFINITY, 0);
        for (index, &end) in route.points.iter().take(8).enumerate() {
            let segment = offset(end, start);
            let length = length_squared(segment);
            let t = if length < 1e-8 {
                0.0
            } else {
                (crate::combat::air::dot(offset(at, start), segment) / length).clamp(0.0, 1.0)
            };
            let gap = length_squared(offset(at, add(start, scale(segment, t))));
            if gap < best.0 {
                best = (gap, index);
            }
            start = end;
        }
        if best.1 > 0 && clear(route.points[best.1]) {
            for _ in 0..best.1 {
                if let Some(point) = route.points.pop_front() {
                    route.anchor = point;
                    remember_path_node(&mut route.history, point);
                }
            }
        }
    }
    while route.points.len() > 1
        && route
            .points
            .front()
            .is_some_and(|&p| distance(at, p) <= reached)
    {
        if let Some(point) = route.points.pop_front() {
            route.anchor = point;
            remember_path_node(&mut route.history, point);
        }
    }
    let mut selected = 0;
    for (index, &point) in route.points.iter().enumerate().skip(1) {
        if distance(at, point) > lookahead || !clear(point) {
            break;
        }
        selected = index;
    }
    for _ in 0..selected {
        if let Some(point) = route.points.pop_front() {
            route.anchor = point;
            remember_path_node(&mut route.history, point);
        }
    }
    if route
        .points
        .front()
        .is_some_and(|&point| distance(at, point) < arrival)
        && let Some(point) = route.points.pop_front()
    {
        route.anchor = point;
        remember_path_node(&mut route.history, point);
    }
    route.points.front().copied()
}

fn scale(p: Point, n: f64) -> Point {
    p.map(|v| v * n)
}
fn neighbors(p: Key) -> impl Iterator<Item = Key> {
    (-1..=1).flat_map(move |x| {
        (-1..=1).flat_map(move |y| {
            (-1..=1).filter_map(move |z| {
                (x != 0 || y != 0 || z != 0).then_some([p[0] + x, p[1] + y, p[2] + z])
            })
        })
    })
}

#[derive(Clone, Copy)]
struct Bounds {
    min: Point,
    max: Point,
}
impl Bounds {
    fn at(self, p: Point) -> Self {
        Self {
            min: add(self.min, p),
            max: add(self.max, p),
        }
    }
}

/// VoxelAabbSweeper.collidesDuringSweep: continuous intersection, not sampled motion.
fn collides(b: Bounds, movement: Point, obstacle: Bounds) -> bool {
    if (0..3).all(|i| b.min[i] < obstacle.max[i] && b.max[i] > obstacle.min[i]) {
        return true;
    }
    let mut entry = f64::NEG_INFINITY;
    let mut exit = f64::INFINITY;
    for (i, v) in movement.into_iter().enumerate() {
        if v.abs() <= EPS {
            if b.max[i] <= obstacle.min[i] + EPS || b.min[i] >= obstacle.max[i] - EPS {
                return false;
            }
        } else {
            let a = (obstacle.min[i] - b.max[i]) / v;
            let z = (obstacle.max[i] - b.min[i]) / v;
            entry = entry.max(a.min(z));
            exit = exit.min(a.max(z));
        }
    }
    entry <= exit + EPS && exit > EPS && entry < 1.0 - EPS
}

/// Shared continuous collision test for autonomous cruise corridors.
pub(crate) fn sweep_hits(
    min: Point,
    max: Point,
    movement: Point,
    obstacle_min: Point,
    obstacle_max: Point,
) -> bool {
    collides(
        Bounds { min, max },
        movement,
        Bounds {
            min: obstacle_min,
            max: obstacle_max,
        },
    )
}

// A yielded query has no collision result. Retry it using the cached cells next tick.
type Probe = Result<bool, ()>;

fn sweep(
    b: Bounds,
    movement: Point,
    mut blocked: impl FnMut(Pos, Bounds, Point) -> Probe,
) -> Probe {
    let end = b.at(movement);
    let min = cell(std::array::from_fn(|i| b.min[i].min(end.min[i])));
    let max = cell(std::array::from_fn(|i| b.max[i].max(end.max[i])));
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                if blocked(Pos { x, y, z }, b, movement)? {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

fn block_collision(pos: Pos, b: Bounds, movement: Point, shapes: Option<&[CollisionBox]>) -> bool {
    let at = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    match shapes {
        Some(shapes) => shapes.iter().any(|s| {
            collides(
                b,
                movement,
                Bounds {
                    min: add(at, s.min),
                    max: add(at, s.max),
                },
            )
        }),
        None => collides(
            b,
            movement,
            Bounds {
                min: at,
                max: add(at, [1.0; 3]),
            },
        ),
    }
}

fn swept_blocks_clear(
    bounds: Bounds,
    movement: Point,
    mut shapes: impl FnMut(Pos) -> Option<Vec<CollisionBox>>,
    mut ignore: impl FnMut(Pos) -> bool,
) -> bool {
    sweep(bounds, movement, |pos, b, movement| {
        let shapes = shapes(pos);
        if shapes.as_ref().is_some_and(|shapes| !shapes.is_empty()) && ignore(pos) {
            return Ok(false);
        }
        Ok(block_collision(pos, b, movement, shapes.as_deref()))
    })
    .unwrap_or(false)
}

/// Native box clearance, with the block-only fallback for an older host.
pub(crate) fn box_clear(
    world: World<'_>,
    mob: Entity<'_>,
    body: moddedmc_api::entities::EntityBody,
    at: Point,
    movement: Point,
) -> bool {
    mob.collision_box_clear(
        add(at, movement),
        add(body.min, movement),
        add(body.max, movement),
    )
    .unwrap_or_else(|| crate::flight::clear_body(world, body, movement))
}

/// Exact swept block-shape clearance plus native entity and border checks
/// along the immediate flight corridor. The route search remains block-only.
pub(crate) fn motion_clear(
    world: World<'_>,
    mob: Entity<'_>,
    body: moddedmc_api::entities::EntityBody,
    at: Point,
    movement: Point,
) -> bool {
    motion_clear_filtered(world, mob, body, at, movement, false)
}

pub(crate) fn swarm_motion_clear(
    world: World<'_>,
    mob: Entity<'_>,
    body: moddedmc_api::entities::EntityBody,
    at: Point,
    movement: Point,
) -> bool {
    motion_clear_filtered(world, mob, body, at, movement, true)
}

fn motion_clear_filtered(
    world: World<'_>,
    mob: Entity<'_>,
    body: moddedmc_api::entities::EntityBody,
    at: Point,
    movement: Point,
    swarm: bool,
) -> bool {
    let bounds = Bounds {
        min: body.min.map(|v| v + 1.0e-4),
        max: body.max.map(|v| v - 1.0e-4),
    };
    let pellucida = swarm
        .then(|| {
            crate::CONTENT
                .get()?
                .state("saintsdragons:draconian_pellucida")
        })
        .flatten();
    let blocks_clear = swept_blocks_clear(
        bounds,
        movement,
        |pos| world.collision_shape(pos),
        |pos| {
            pellucida.is_some_and(|id| {
                let mut state = [moddedmc_api::content::UNLOADED_STATE];
                world.read(&[pos], &mut state) && state[0] == id
            })
        },
    );
    if !blocks_clear {
        return false;
    }
    let steps = (length_squared(movement).sqrt().ceil() as usize).max(1);
    (1..=steps).all(|i| {
        let shift = movement.map(|v| v * i as f64 / steps as f64);
        mob.collision_box_clear(
            add(at, shift),
            add(bounds.min, shift),
            add(bounds.max, shift),
        )
        .unwrap_or(true)
    })
}

#[derive(Clone, Copy)]
struct Open {
    key: Key,
    g: f64,
    h: f64,
}
impl Open {
    fn f(self) -> f64 {
        self.g + WEIGHT * self.h
    }
}
impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Open {}
impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f()
            .total_cmp(&self.f())
            .then_with(|| other.h.total_cmp(&self.h))
    }
}

struct Search {
    origin: Point,
    target: Point,
    requested: Point,
    start: Key,
    goal: Key,
    min: Key,
    max: Key,
    bounds: Bounds,
    open: BinaryHeap<Open>,
    parent: HashMap<Key, Key>,
    g: HashMap<Key, f64>,
    closed: HashSet<Key>,
    clear_nodes: HashMap<Key, bool>,
    clear_edges: HashMap<(Key, Key), bool>,
    best: Key,
    best_h: f64,
    visited: usize,
    direct: bool,
}

struct Route {
    points: VecDeque<Point>,
    history: VecDeque<Point>,
    anchor: Point,
    reached: bool,
    direct: bool,
}

fn remember_path_node(history: &mut VecDeque<Point>, point: Point) {
    if history.len() == 32 {
        history.pop_front();
    }
    history.push_back(point);
}

impl Route {
    // AsyncFlightPathResolver.java:173-187; FlightRoutePolicy.java:8.
    // Search::finish appends the exact target after the last grid node.
    fn retarget_endpoint(
        &mut self,
        target: Point,
        mut clear: impl FnMut(Point, Point) -> bool,
    ) -> bool {
        let Some(&end) = self.points.back() else {
            return length_squared(offset(self.anchor, target)) < 1.0e-8;
        };
        if length_squared(offset(end, target)) < 1.0e-8 {
            return true;
        }
        let anchor = self
            .points
            .len()
            .checked_sub(2)
            .map_or(self.anchor, |index| self.points[index]);
        if length_squared(offset(anchor, target)) > 24.0 * 24.0 || !clear(anchor, target) {
            return false;
        }
        *self.points.back_mut().unwrap() = target;
        true
    }

    // AsyncFlightPathGeometry.java:24-96 and AsyncFlightPathResolver.java:190-211,
    // 281-300. Recover progress across the next seven segments, then walk along
    // the path instead of cutting across a sharp horizontal corner.
    fn air_lookahead(
        &mut self,
        at: Point,
        lookahead: f64,
        mut clear: impl FnMut(Point) -> bool,
    ) -> Option<Point> {
        let mut start = self.anchor;
        let mut best = (f64::INFINITY, 0, start);
        for (index, &end) in self.points.iter().take(7).enumerate() {
            let segment = offset(end, start);
            let len_sq = length_squared(segment);
            let progress = if len_sq < 1.0e-4 {
                0.0
            } else {
                (crate::combat::air::dot(offset(at, start), segment) / len_sq).clamp(0.0, 1.0)
            };
            let projection = add(start, scale(segment, progress));
            let gap = length_squared(offset(at, projection));
            if gap < best.0 {
                best = (gap, index, projection);
            }
            start = end;
        }
        for _ in 0..best.1 {
            if let Some(point) = self.points.pop_front() {
                self.anchor = point;
                remember_path_node(&mut self.history, point);
            }
        }
        let first = *self.points.front()?;
        let mut cursor = best.2;
        let mut remaining = lookahead;
        let mut target = *self.points.back()?;
        for (index, &corner) in self.points.iter().enumerate() {
            let segment = offset(corner, cursor);
            let length = length_squared(segment).sqrt();
            if length >= remaining && length > 1.0e-4 {
                target = add(cursor, scale(segment, remaining / length));
                break;
            }
            remaining -= length;
            if let Some(&next) = self.points.get(index + 1) {
                let outgoing = offset(next, corner);
                let a = segment[0].hypot(segment[2]);
                let b = outgoing[0].hypot(outgoing[2]);
                if a * a > 0.001
                    && b * b > 0.001
                    && (segment[0] * outgoing[0] + segment[2] * outgoing[2]) / (a * b) < 0.15
                {
                    target = corner;
                    break;
                }
            }
            cursor = corner;
        }
        if clear(target) {
            Some(target)
        } else if clear(first) {
            Some(first)
        } else if best.0 > 0.0625 && clear(best.2) {
            Some(best.2)
        } else {
            None
        }
    }

    fn debug_points(&self) -> Vec<Point> {
        self.history
            .iter()
            .chain(&self.points)
            .take(512)
            .copied()
            .collect()
    }
    fn should_extend(&self, at: Point) -> bool {
        !self.reached && self.remaining(at) <= 16.0
    }

    fn remaining(&self, at: Point) -> f64 {
        let Some(&first) = self.points.front() else {
            return 0.0;
        };
        let segment = offset(first, self.anchor);
        let progress = if length_squared(segment) < 1.0e-4 {
            0.0
        } else {
            (crate::combat::air::dot(offset(at, self.anchor), segment) / length_squared(segment))
                .clamp(0.0, 1.0)
        };
        let mut previous = add(self.anchor, scale(segment, progress));
        distance(at, previous)
            + self
                .points
                .iter()
                .map(|&point| {
                    let segment = distance(previous, point);
                    previous = point;
                    segment
                })
                .sum::<f64>()
    }

    fn usable(&self, at: Point, width: f64) -> bool {
        self.points.len() >= 3
            || self
                .points
                .back()
                .is_some_and(|&end| distance(at, end) > (width * 0.5).max(2.0))
    }

    fn useful_result(&self, origin: Point, target: Point, width: f64) -> bool {
        self.reached
            || self.points.back().is_some_and(|&end| {
                distance(end, target) + (width * 0.25).max(1.0) < distance(origin, target)
            })
    }
}

#[derive(Clone, Copy)]
struct AirProgress {
    last_position: Point,
    position: Point,
    last_sample: Option<u64>,
    stuck_ticks: u8,
    retries: u8,
    retry_at: Option<u64>,
    failed: bool,
}

impl AirProgress {
    fn new(at: Point) -> Self {
        Self {
            last_position: at,
            position: at,
            last_sample: None,
            stuck_ticks: 0,
            retries: 0,
            retry_at: None,
            failed: false,
        }
    }

    // AsyncFlightStuckDetector: twenty ticks without half a block of progress.
    fn sample(&mut self, now: u64, at: Point, following: bool) -> bool {
        self.position = at;
        if !following || self.last_sample == Some(now) {
            return false;
        }
        self.last_sample = Some(now);
        if distance(self.last_position, at) < 0.5 {
            self.stuck_ticks += 1;
        } else {
            self.last_position = at;
            self.stuck_ticks = 0;
            self.retries = 0;
        }
        self.stuck_ticks >= 20
    }

    fn fail(&mut self, now: u64) {
        self.stuck_ticks = 0;
        self.retries += 1;
        self.failed = self.retries > 5;
        self.retry_at = Some(now + 30);
    }

    fn in_backoff(&self, now: u64) -> bool {
        self.retry_at.is_some_and(|retry_at| now < retry_at)
    }
}

#[derive(Default)]
struct DescentSteering {
    leg: Option<DescentLeg>,
    next_attempt: u64,
    next_check: u64,
}

struct DescentLeg {
    target: Point,
    start: Point,
    destination: Point,
    expires: u64,
}

impl DescentSteering {
    #[allow(clippy::too_many_arguments)]
    fn guide(
        &mut self,
        at: Point,
        motion: Point,
        yaw: f32,
        now: u64,
        mut route: Point,
        destination: Point,
        final_landing: bool,
        dive: bool,
        speed: f64,
        preferred_turn: f64,
        mut clear: impl FnMut(Point, Point) -> bool,
    ) -> Point {
        use crate::combat::air::{dot, forward, length, unit};
        let remaining = offset(destination, at);
        if remaining[1] < -4.0 && route[1] > at[1] && clear(at, destination) {
            route = add(at, scale(unit(remaining), length(remaining).min(16.0)));
        }
        if dive {
            self.leg = None;
            return route;
        }
        if let Some(leg) = &self.leg {
            let mut direction = offset(leg.target, leg.start);
            direction[1] = 0.0;
            if final_landing
                || distance(leg.destination, destination) > 12.0
                || now >= leg.expires
                || distance(at, leg.target) < 4.0
                || dot(offset(at, leg.target), direction) >= 0.0
                || (now >= self.next_check && !clear(at, leg.target))
            {
                self.leg = None;
            } else {
                if now >= self.next_check {
                    self.next_check = now + 4;
                }
                return leg.target;
            }
        }
        let next = offset(route, at);
        if !final_landing
            && remaining[1] < -12.0
            && remaining[0].hypot(remaining[2]) < -remaining[1] * 1.4
            && next[1] < -1.0
            && next[0].hypot(next[2]) < -next[1] * 1.5
            && now >= self.next_attempt
        {
            self.next_attempt = now + 12;
            let heading = [motion[0], 0.0, motion[2]];
            let heading = if length_squared(heading) < 0.04 {
                forward(yaw)
            } else {
                unit(heading)
            };
            let len = (-remaining[1] * 0.7).clamp(12.0, 28.0);
            for angle in [0.0, preferred_turn * 40.0, -preferred_turn * 40.0] {
                let (sin, cos) = angle.to_radians().sin_cos();
                let candidate = add(
                    at,
                    [
                        (heading[0] * cos + heading[2] * sin) * len,
                        -(-remaining[1] - 6.0).min(len * 0.65),
                        (heading[2] * cos - heading[0] * sin) * len,
                    ],
                );
                if clear(at, candidate) && clear(candidate, route) {
                    self.leg = Some(DescentLeg {
                        target: candidate,
                        start: at,
                        destination,
                        expires: now + ((len / speed.max(0.3)).ceil() as u64 + 30).clamp(40, 120),
                    });
                    self.next_check = now + 4;
                    return candidate;
                }
            }
        }
        route
    }
}

impl Search {
    fn new(origin: Point, requested: Point, bounds: Bounds, height: (i32, i32)) -> Self {
        let delta = offset(requested, origin);
        let target = add(
            origin,
            scale(delta, (MAX_ROUTE / distance(origin, requested)).min(1.0)),
        );
        let (start, goal) = (key(origin), key(target));
        let width = bounds.max[0] - bounds.min[0];
        let h = bounds.max[1] - bounds.min[1];
        let horizontal = 12.max(width.ceil() as i32 + 6);
        let vertical = 8.max(h.ceil() as i32 + 4);
        let margin = [horizontal, vertical, horizontal];
        let mut min = std::array::from_fn(|i| start[i].min(goal[i]) - margin[i]);
        let mut max = std::array::from_fn(|i| start[i].max(goal[i]) + margin[i]);
        min[1] = min[1].max(height.0);
        max[1] = max[1].min(height.1 - 1);
        let best_h = distance(origin, if start == goal { origin } else { center(goal) });
        Self {
            origin,
            target,
            requested,
            start,
            goal,
            min,
            max,
            bounds,
            open: BinaryHeap::from([Open {
                key: start,
                g: 0.0,
                h: best_h,
            }]),
            parent: HashMap::new(),
            g: HashMap::from([(start, 0.0)]),
            closed: HashSet::new(),
            clear_nodes: HashMap::new(),
            clear_edges: HashMap::new(),
            best: start,
            best_h,
            visited: 0,
            direct: true,
        }
    }
    fn position(&self, p: Key) -> Point {
        if p == self.start {
            self.origin
        } else {
            center(p)
        }
    }
    fn within(&self, p: Key) -> bool {
        (0..3).all(|i| p[i] >= self.min[i] && p[i] <= self.max[i])
    }
    fn heuristic(&self, p: Key) -> f64 {
        distance(self.position(p), self.position(self.goal))
    }
    fn segment(
        &self,
        from: Point,
        to: Point,
        clear: &mut impl FnMut(Bounds, Point) -> Probe,
    ) -> Probe {
        let movement = offset(to, from);
        let steps = (distance(from, to) / SWEEP_LENGTH).ceil().max(1.0) as usize;
        let mut cursor = from;
        for i in 1..=steps {
            let end = if i == steps {
                to
            } else {
                add(from, scale(movement, i as f64 / steps as f64))
            };
            if !clear(self.bounds.at(cursor), offset(end, cursor))? {
                return Ok(false);
            }
            cursor = end;
        }
        Ok(true)
    }
    fn edge_key(a: Key, b: Key) -> (Key, Key) {
        if a < b { (a, b) } else { (b, a) }
    }
    fn edge(&mut self, a: Key, b: Key, clear: &mut impl FnMut(Bounds, Point) -> Probe) -> Probe {
        let edge = Self::edge_key(a, b);
        if let Some(&ok) = self.clear_edges.get(&edge) {
            return Ok(ok);
        }
        let ok = self.segment(self.position(a), self.position(b), clear)?;
        self.clear_edges.insert(edge, ok);
        Ok(ok)
    }
    fn finish(&self, end: Key, reached: bool) -> Route {
        let mut points = VecDeque::new();
        let mut current = end;
        while current != self.start {
            points.push_front(self.position(current));
            let Some(&previous) = self.parent.get(&current) else {
                break;
            };
            current = previous;
        }
        if reached {
            points.push_back(self.target);
        }
        Route {
            points,
            history: VecDeque::new(),
            anchor: self.origin,
            reached: reached && distance(self.target, self.requested) < 1.0e-4,
            direct: self.direct,
        }
    }

    /// One confirmed expansion (or direct-route probe); all returned edges have been swept.
    fn step(
        &mut self,
        clear: &mut impl FnMut(Bounds, Point) -> Probe,
    ) -> Result<Option<Route>, ()> {
        if self.direct {
            if self.goal != self.start
                && self.within(self.goal)
                && self.segment(self.origin, self.position(self.goal), clear)?
                && self.segment(self.position(self.goal), self.target, clear)?
            {
                self.parent.insert(self.goal, self.start);
                return Ok(Some(self.finish(self.goal, true)));
            }
            self.direct = false;
        }
        if self.visited >= MAX_VISITED {
            return Ok(Some(self.finish(self.best, false)));
        }
        let Some(current) = self.open.peek().copied() else {
            return Ok(Some(self.finish(self.best, false)));
        };
        let p = current.key;
        let mut known = self.g.get(&p).copied().unwrap_or(f64::INFINITY);
        if current.g != known || self.closed.contains(&p) {
            self.open.pop();
            return Ok(None);
        }
        if let Some(parent) = self.parent.get(&p).copied()
            && !self.edge(parent, p, clear)?
        {
            let mut repair: Option<(Key, f64)> = None;
            for n in neighbors(p) {
                if !self.closed.contains(&n) {
                    continue;
                }
                let score = self.g[&n] + distance(self.position(n), self.position(p));
                if repair.is_none_or(|(_, g)| score < g) && self.edge(n, p, clear)? {
                    repair = Some((n, score));
                }
            }
            let Some((parent, score)) = repair else {
                self.open.pop();
                self.parent.remove(&p);
                self.g.remove(&p);
                return Ok(None);
            };
            self.parent.insert(p, parent);
            self.g.insert(p, score);
            if score != known {
                self.open.pop();
                self.open.push(Open {
                    key: p,
                    g: score,
                    h: current.h,
                });
                return Ok(None);
            }
            known = score;
        }
        let h = self.heuristic(p);
        if p == self.goal && self.segment(self.position(p), self.target, clear)? {
            self.visited += 1;
            return Ok(Some(self.finish(p, true)));
        }
        if (self.visited + 1).is_multiple_of(GOAL_SWEEP_INTERVAL)
            && !self.closed.contains(&self.goal)
            && self.within(self.goal)
            && self.segment(self.position(p), self.position(self.goal), clear)?
            && self.segment(self.position(self.goal), self.target, clear)?
        {
            self.visited += 1;
            self.parent.insert(self.goal, p);
            return Ok(Some(self.finish(self.goal, true)));
        }
        // Finish every potentially yielding query before committing this expansion.
        for next in neighbors(p) {
            if !self.within(next)
                || self.closed.contains(&next)
                || self.clear_nodes.contains_key(&next)
            {
                continue;
            }
            let ok = clear(self.bounds.at(center(next)), [0.0; 3])?;
            self.clear_nodes.insert(next, ok);
        }
        self.open.pop();
        self.closed.insert(p);
        self.visited += 1;
        if h < self.best_h {
            self.best = p;
            self.best_h = h;
        }
        for next in neighbors(p) {
            if !self.within(next)
                || self.closed.contains(&next)
                || self.clear_nodes.get(&next) != Some(&true)
            {
                continue;
            }
            let mut score = known + distance(self.position(p), self.position(next));
            let mut parent = p;
            if let Some(&ancestor) = self.parent.get(&p) {
                let length = distance(self.position(ancestor), self.position(next));
                let shortcut = self.g[&ancestor] + length;
                if length <= MAX_SHORTCUT
                    && shortcut <= score
                    && self.clear_edges.get(&Self::edge_key(ancestor, next)) != Some(&false)
                {
                    score = shortcut;
                    parent = ancestor;
                }
            }
            if score >= self.g.get(&next).copied().unwrap_or(f64::INFINITY) {
                continue;
            }
            self.parent.insert(next, parent);
            self.g.insert(next, score);
            self.open.push(Open {
                key: next,
                g: score,
                h: self.heuristic(next),
            });
        }
        Ok(None)
    }
}

#[derive(Clone, Copy)]
struct SwarmProgress {
    last_position: Point,
    last_sample: Option<u64>,
    stuck_ticks: u8,
}

impl SwarmProgress {
    fn new(position: Point) -> Self {
        Self {
            last_position: position,
            last_sample: None,
            stuck_ticks: 0,
        }
    }

    // AsyncSwarmFlightController.isStuck samples every ten entity ticks,
    // requiring three consecutive samples with less than 0.2 blocks moved.
    fn sample(&mut self, age: u64, position: Point, calculating: bool) -> bool {
        if calculating || !age.is_multiple_of(10) || self.last_sample == Some(age) {
            return false;
        }
        self.last_sample = Some(age);
        let moved = length_squared(offset(position, self.last_position));
        self.last_position = position;
        if moved < 0.04 {
            self.stuck_ticks += 10;
        } else {
            self.stuck_ticks = 0;
        }
        if self.stuck_ticks >= 30 {
            self.stuck_ticks = 0;
            return true;
        }
        false
    }
}

/// AsyncSwimController: sample movement every ten ticks, retry four times,
/// then reject nearby requests for 100 ticks unless the target changes.
#[derive(Clone, Copy)]
struct SwimProgress {
    target: Point,
    origin: Point,
    last_position: Point,
    position: Point,
    last_sample: u64,
    stuck_ticks: u8,
    retries: u8,
    rejected: Option<(Point, u64)>,
}

impl SwimProgress {
    fn new(at: Point, target: Point, now: u64) -> Self {
        Self {
            target,
            origin: at,
            last_position: at,
            position: at,
            last_sample: now,
            stuck_ticks: 0,
            retries: 0,
            rejected: None,
        }
    }

    fn reset_stuck(&mut self, at: Point, now: u64) {
        self.last_position = at;
        self.last_sample = now;
        self.stuck_ticks = 0;
    }

    fn prepare(&mut self, at: Point, target: Point) {
        self.position = at;
        if distance(self.target, target) > 8.0 || distance(self.origin, at) >= 8.0 {
            self.target = target;
            self.origin = at;
            self.retries = 0;
        }
    }

    fn rejected(&self, target: Point, now: u64) -> bool {
        self.rejected
            .is_some_and(|(point, until)| now < until && distance(point, target) <= 4.0)
    }

    fn fail(&mut self, target: Point, at: Point, now: u64) -> bool {
        self.prepare(at, target);
        self.retries += 1;
        if self.retries <= 4 {
            return false;
        }
        self.rejected = Some((target, now + 100));
        self.retries = 0;
        self.origin = at;
        true
    }

    fn sample(&mut self, at: Point, now: u64) -> bool {
        if now.saturating_sub(self.last_sample) < 10 {
            return false;
        }
        self.last_sample = now;
        if length_squared(offset(at, self.last_position)) < 0.18 * 0.18 {
            self.stuck_ticks += 10;
        } else {
            self.stuck_ticks = 0;
            self.last_position = at;
        }
        if self.stuck_ticks >= 30 {
            self.stuck_ticks = 0;
            return true;
        }
        false
    }
}

struct Request {
    dimension: &'static str,
    target: Point,
    active_target: Point,
    touched: u64,
    submitted: u64,
    swarm: bool,
    swim: bool,
    progress: Option<SwarmProgress>,
    swim_progress: Option<SwimProgress>,
    air: Option<AirProgress>,
    descent: DescentSteering,
    replan: bool,
    search: Option<Search>,
    route: Option<Route>,
    cells: HashMap<Pos, Option<Box<[CollisionBox]>>>,
    water: HashMap<Pos, bool>,
    sweeps: HashMap<[u64; 6], bool>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AirPurpose {
    Cruise,
    Track,
    Maneuver,
    Dive,
}

impl AirPurpose {
    // FlightRoutePolicy.java:21-32: tracking and diving share an objective.
    fn same(self, other: Self) -> bool {
        self == other
            || matches!(self, Self::Track | Self::Dive) && matches!(other, Self::Track | Self::Dive)
    }
}

#[derive(Clone, Copy)]
struct AirObjective {
    dimension: &'static str,
    target: Point,
    purpose: AirPurpose,
    touched: u64,
    arrived_at: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AirCommand {
    Move,
    Arrived,
    Settling,
    Failed,
}

#[derive(Default)]
struct Planner {
    requests: HashMap<i32, Request>,
    objectives: HashMap<i32, AirObjective>,
    queue: VecDeque<i32>,
    tick: u64,
    steps: usize,
    elapsed: Duration,
    cell_reads: usize,
}

impl Planner {
    fn clear_route(&mut self, id: i32) {
        self.requests.remove(&id);
        self.queue.retain(|&entry| entry != id);
    }

    fn forget(&mut self, id: i32) {
        self.clear_route(id);
        self.objectives.remove(&id);
    }

    // AsyncFlightController.java:173-199,228-240,260-289:
    // arrival cancels the path, but retains the request until a new objective
    // or an explicit stop. Repeated pursuit updates retain their recovery budget.
    fn request_air(&mut self, id: i32, next: AirObjective, at: Point, reached: bool) -> AirCommand {
        let previous = self.objectives.get(&id).copied();
        let same_purpose = previous
            .is_some_and(|old| old.dimension == next.dimension && old.purpose.same(next.purpose));
        let same_objective = same_purpose
            && previous.is_some_and(|old| !needs_new_flight_route(at, old.target, next.target));
        if !same_purpose
            && (previous.is_none_or(|old| old.dimension != next.dimension)
                || self
                    .requests
                    .get(&id)
                    .and_then(|r| r.air)
                    .is_some_and(|air| air.failed || air.retry_at.is_some()))
        {
            self.clear_route(id);
        }
        if same_objective
            && self
                .requests
                .get(&id)
                .and_then(|r| r.air)
                .is_some_and(|air| air.failed)
        {
            if let Some(old) = self.objectives.get_mut(&id) {
                old.touched = next.touched;
            }
            if let Some(route) = self.requests.get_mut(&id) {
                route.touched = next.touched;
            }
            return AirCommand::Failed;
        }
        let mut next = next;
        let recovering = self
            .requests
            .get(&id)
            .and_then(|r| r.air)
            .is_some_and(|air| air.in_backoff(next.touched));
        let command = if reached && !recovering {
            let prior_arrival = previous
                .filter(|_| same_objective)
                .and_then(|old| old.arrived_at);
            let arrived_at = prior_arrival.unwrap_or(next.touched);
            next.arrived_at = Some(arrived_at);
            if prior_arrival.is_none() {
                self.clear_route(id);
            }
            if arrived_at == next.touched {
                AirCommand::Arrived
            } else {
                AirCommand::Settling
            }
        } else {
            AirCommand::Move
        };
        self.objectives.insert(id, next);
        command
    }
}
static PLANNER: LazyLock<Mutex<Planner>> = LazyLock::new(|| Mutex::new(Planner::default()));

pub fn debug_snapshot(id: i32) -> serde_json::Value {
    let planner = PLANNER.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(request) = planner.requests.get(&id) else {
        if let Some(objective) = planner.objectives.get(&id)
            && objective.arrived_at.is_some()
        {
            return serde_json::json!({
                "mode": "flight", "state": "ARRIVED", "target": objective.target,
                "reached": true, "searching": false,
            });
        }
        return serde_json::Value::Null;
    };
    serde_json::json!({
        "mode": if request.swim { "swim" } else { "flight" },
        "target": request.target,
        "route": request.route.as_ref().map(Route::debug_points),
        "next": request.route.as_ref().map(|r| r.history.len()),
        "endpoint": request.route.as_ref().and_then(|r| r.points.back().or_else(|| r.history.back()).copied()),
        "reached": request.route.as_ref().map(|r| r.reached),
        "open": request.search.as_ref().map(|s| s.open.iter().take(192).map(|n| center(n.key)).collect::<Vec<_>>()),
        "closed": request.search.as_ref().map(|s| s.closed.iter().take(384).copied().map(center).collect::<Vec<_>>()),
        "candidates": request.search.as_ref().map(|s| s.clear_nodes.keys().take(192).copied().map(center).collect::<Vec<_>>()),
        "start": request.search.as_ref().map(|s| s.origin),
        "visited": request.search.as_ref().map(|s| s.visited),
        "searching": request.search.is_some(),
        "best": request.search.as_ref().map(|s| center(s.best)),
        "goal": request.search.as_ref().map(|s| center(s.goal)),
        "candidateCount": request.search.as_ref().map(|s| s.clear_nodes.len()),
        "submittedTick": request.submitted,
        "requestAgeTicks": planner.tick.saturating_sub(request.submitted),
        "plannerTick": planner.tick,
        "plannerSteps": planner.steps,
        "plannerElapsedMicros": planner.elapsed.as_micros() as u64,
        "plannerCellReads": planner.cell_reads,
    })
}

pub fn forget(id: i32) {
    let mut planner = PLANNER.lock().unwrap_or_else(PoisonError::into_inner);
    planner.forget(id);
}

pub(crate) fn request_air(
    world: World<'_>,
    id: i32,
    at: Point,
    target: Point,
    purpose: AirPurpose,
    reached: bool,
) -> AirCommand {
    let Some(dimension) = world.dimension_id() else {
        return AirCommand::Failed;
    };
    PLANNER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .request_air(
            id,
            AirObjective {
                dimension,
                target,
                purpose,
                touched: tick_count(),
                arrived_at: None,
            },
            at,
            reached,
        )
}

/// Request or consume a route. Until a result arrives, the caller retains its short
/// local collision guard. A missing or exhausted partial route never authorizes motion.
pub fn waypoint(world: World<'_>, mob: Entity<'_>, at: Point, target: Point, swarm: bool) -> Point {
    route_waypoint(world, mob, at, target, swarm, false, 0.0)
        .0
        .unwrap_or(at)
}

/// Ordinary flight with the request's actual arrival distance for stuck detection.
pub(crate) fn air_waypoint(
    world: World<'_>,
    mob: Entity<'_>,
    at: Point,
    target: Point,
    tolerance: f64,
) -> Point {
    route_waypoint(world, mob, at, target, false, false, tolerance)
        .0
        .unwrap_or(at)
}

/// The swarm controller distinguishes a missing visible node from a close node,
/// and applies final-target slowdown only when no cached path is present.
pub fn swarm_waypoint(
    world: World<'_>,
    mob: Entity<'_>,
    at: Point,
    target: Point,
) -> (Option<Point>, bool) {
    route_waypoint(world, mob, at, target, true, false, 0.0)
}

/// Ordinary flight fails only after exhausting its recovery budget. An unfinished
/// partial route or an active recovery is not a successful arrival or terminal failure.
pub(crate) fn exhausted(id: i32, target: Point) -> bool {
    let planner = PLANNER.lock().unwrap_or_else(PoisonError::into_inner);
    planner.requests.get(&id).is_some_and(|r| {
        if let Some(air) = r.air {
            air.failed && !needs_new_flight_route(air.position, r.active_target, target)
        } else {
            distance(r.target, target) <= 4.0
                && r.search.is_none()
                && r.route
                    .as_ref()
                    .is_some_and(|p| !p.reached && p.points.is_empty())
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn guide_descent(
    world: World<'_>,
    mob: Entity<'_>,
    body: moddedmc_api::entities::EntityBody,
    view: moddedmc_api::entities::EntityView,
    route: Point,
    destination: Point,
    taking_off: bool,
    diving: bool,
    speed: f64,
) -> Point {
    let mut planner = PLANNER.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(request) = planner.requests.get_mut(&mob.id()) else {
        return route;
    };
    if request.air.is_none() || distance(view.position, route) < 1e-4 {
        return route;
    }
    let turn = if crate::MOBS
        .get()
        .and_then(|m| m.uuid(mob))
        .is_some_and(|id| id[15] & 1 != 0)
    {
        -1.0
    } else {
        1.0
    };
    request.descent.guide(
        view.position,
        view.motion,
        view.yaw,
        tick_count(),
        route,
        destination,
        taking_off,
        diving,
        speed,
        turn,
        |from, to| crate::flight::corridor_clear(world, body, view.position, from, to),
    )
}

/// Water routes use the same bounded search queue, but never cross a dry route cell.
pub fn swim_waypoint(world: World<'_>, mob: Entity<'_>, at: Point, target: Point) -> Point {
    route_waypoint(world, mob, at, target, false, true, 0.0)
        .0
        .unwrap_or(at)
}

pub(crate) fn swim_moving(id: i32, now: u64) -> bool {
    let planner = PLANNER.lock().unwrap_or_else(PoisonError::into_inner);
    planner.requests.get(&id).is_some_and(|r| {
        r.swim
            && now.saturating_sub(r.touched) <= 1
            && (r.search.is_some()
                || r.route
                    .as_ref()
                    .is_some_and(|route| !route.points.is_empty()))
    })
}

fn route_waypoint(
    world: World<'_>,
    mob: Entity<'_>,
    at: Point,
    target: Point,
    swarm: bool,
    swim: bool,
    arrival_tolerance: f64,
) -> (Option<Point>, bool) {
    let (Some(dimension), Some(body)) = (world.dimension_id(), mob.body()) else {
        return (if swim { None } else { Some(target) }, true);
    };
    let id = mob.id();
    let now = tick_count();
    let mut planner = PLANNER.lock().unwrap_or_else(PoisonError::into_inner);
    let age = mob.age().map_or(now, |age| age as u64);
    // Legacy waypoint, swim and swarm callers own their own completion.
    if arrival_tolerance <= 0.0 && planner.objectives.remove(&id).is_some() {
        planner.clear_route(id);
    }
    let width = body.max[0] - body.min[0];
    let ordinary_air = !swarm && !swim;
    let air_lookahead = || air_lookahead_distance(mob.view().map_or([0.0; 3], |v| v.motion));
    let air_clear = |point| crate::flight::corridor_clear(world, body, at, at, point);
    if swim
        && let Some(r) = planner.requests.get_mut(&id)
        && r.dimension == dimension
        && let Some(progress) = r.swim_progress.as_mut()
    {
        r.touched = now;
        if progress.rejected(target, now) {
            return (None, true);
        }
        progress.prepare(at, target);
        if r.route
            .as_ref()
            .is_some_and(|route| !route.points.is_empty())
            && progress.sample(at, now)
        {
            r.route = None;
            r.replan = true;
            if progress.fail(target, at, now) {
                r.search = None;
                return (None, true);
            }
        }
    }
    if ordinary_air
        && let Some(r) = planner.requests.get_mut(&id)
        && r.dimension == dimension
        && let Some(air) = r.air.as_mut()
    {
        r.touched = now;
        air.position = at;
        if air.failed {
            if !needs_new_flight_route(at, r.active_target, target) {
                return (None, true);
            }
            *air = AirProgress::new(at);
            r.replan = true;
        }
        r.active_target = target;
        if air.retry_at.is_some() {
            if air.in_backoff(now) {
                // Pursuit updates cannot restart the backoff or refill its budget.
                return (None, true);
            }
            air.retry_at = None;
            r.replan = true;
        }
        if r.search.is_none()
            && !r.replan
            && !needs_new_flight_route(at, r.target, target)
            && let Some(route) = r.route.as_mut()
            && route.reached
            && !route.retarget_endpoint(target, |start, end| {
                crate::flight::corridor_clear(world, body, at, start, end)
            })
        {
            route.reached = false;
            r.replan = true;
        }
        let tolerance = if arrival_tolerance > 0.0 {
            arrival_tolerance
        } else {
            1.5 * (width * 2.0).sqrt().max(1.0)
        };
        let following = r.route.is_some() && distance(at, target) > tolerance;
        if air.sample(now, at, following) {
            air.fail(now);
            r.route = None;
            r.search = None;
            return (None, true);
        }
    }
    let replace = planner.requests.get_mut(&id).is_none_or(|r| {
        let stuck = r.progress.as_mut().is_some_and(|progress| {
            progress.sample(age, at, r.search.is_some() && r.route.is_none())
        });
        r.dimension != dimension
            || r.swarm != swarm
            || r.swim != swim
            || stuck
            || (swarm && distance(r.target, target) >= 1.0)
            || (ordinary_air
                && r.search.is_none()
                && now.saturating_sub(r.submitted) >= 6
                && (r.replan || r.route.as_ref().is_some_and(|p| p.should_extend(at))))
            || (!swarm
                && r.search.is_none()
                && if swim {
                    r.replan
                        || (now.saturating_sub(r.submitted) >= 20
                            && distance(r.target, target) > 3.0)
                } else {
                    now.saturating_sub(r.submitted) >= 6
                        && needs_new_flight_route(at, r.target, target)
                })
            || (swarm && distance(r.target, target) > 24.0)
            || (!swarm
                && !ordinary_air
                && r.search.is_none()
                && now.saturating_sub(r.submitted) >= 20
                && r.route
                    .as_ref()
                    .is_none_or(|p| p.points.is_empty() && !p.reached))
            || (swarm && r.search.is_none() && now.saturating_sub(r.submitted) >= 35)
            || (swim && r.search.is_some() && distance(r.target, target) > 3.0)
    });
    if replace {
        let pending = planner
            .requests
            .values()
            .filter(|r| r.search.is_some())
            .count();
        if pending < MAX_REQUESTS
            || planner
                .requests
                .get(&id)
                .is_some_and(|r| r.search.is_some())
        {
            let bounds = Bounds {
                min: offset(body.min, at),
                max: offset(body.max, at),
            };
            let height = moddedmc_api::worldgen_lookup::require()
                .ok()
                .and_then(|lookup| lookup.height_bounds(world))
                .unwrap_or((-64, 320));
            // Continue following the old route while extending a useful partial path.
            let previous = planner.requests.get_mut(&id).and_then(|r| {
                (r.dimension == dimension
                    && ((swim && r.swim)
                        || (swarm && r.swarm)
                        || (ordinary_air
                            && r.air.is_some()
                            && r.route.as_ref().is_some_and(|p| {
                                !p.points.is_empty()
                                    && (!needs_new_flight_route(at, r.target, target)
                                        || p.points.back().is_some_and(|&end| {
                                            distance(end, target) + (width * 0.25).max(1.0)
                                                < distance(at, target)
                                        }))
                            }))))
                .then(|| r.route.take())
                .flatten()
            });
            let (air, descent) = if ordinary_air {
                planner
                    .requests
                    .get_mut(&id)
                    .filter(|r| r.dimension == dimension)
                    .map_or(
                        (Some(AirProgress::new(at)), DescentSteering::default()),
                        |r| {
                            (
                                Some(r.air.unwrap_or_else(|| AirProgress::new(at))),
                                std::mem::take(&mut r.descent),
                            )
                        },
                    )
            } else {
                (None, DescentSteering::default())
            };
            let progress = swarm.then(|| {
                planner
                    .requests
                    .get(&id)
                    .filter(|r| r.dimension == dimension && r.swarm)
                    .and_then(|r| r.progress)
                    .unwrap_or_else(|| SwarmProgress::new(at))
            });
            let swim_progress = swim.then(|| {
                planner
                    .requests
                    .get(&id)
                    .filter(|r| r.dimension == dimension && r.swim)
                    .and_then(|r| r.swim_progress)
                    .unwrap_or_else(|| SwimProgress::new(at, target, now))
            });
            planner.requests.insert(
                id,
                Request {
                    dimension,
                    target,
                    active_target: target,
                    touched: now,
                    submitted: now,
                    swarm,
                    swim,
                    progress,
                    swim_progress,
                    air,
                    descent,
                    replan: false,
                    search: Some(Search::new(at, target, bounds, height)),
                    route: previous,
                    cells: HashMap::new(),
                    water: HashMap::new(),
                    sweeps: HashMap::new(),
                },
            );
            planner.queue.retain(|&entry| entry != id);
            planner.queue.push_back(id);
        }
    }
    let Some(request) = planner.requests.get_mut(&id) else {
        return (if swim { None } else { Some(target) }, true);
    };
    if request.dimension != dimension || request.swim != swim || request.swarm != swarm {
        return (if swim { None } else { Some(target) }, true);
    }
    request.touched = now;
    if request
        .air
        .is_some_and(|air| air.failed || air.in_backoff(now))
    {
        return (None, true);
    }
    let Some(route) = request.route.as_mut() else {
        return (
            if swim || (ordinary_air && request.search.is_none()) {
                None
            } else if ordinary_air {
                safe_direct_air_lookahead(at, target, air_lookahead(), air_clear)
            } else {
                Some(target)
            },
            true,
        );
    };
    if route.direct && route.reached && !swim {
        if ordinary_air {
            let endpoint = if request.search.is_some() {
                route.points.back().copied().unwrap_or(target)
            } else {
                target
            };
            let point = safe_direct_air_lookahead(at, endpoint, air_lookahead(), air_clear);
            if point.is_none() {
                request.replan = true;
            }
            return (point, true);
        }
        return (Some(target), true);
    }
    if swarm && !route.points.is_empty() {
        return (
            swarm_lookahead(&mut route.points, &mut route.history, at, |point| {
                swarm_motion_clear(world, mob, body, at, offset(point, at))
            }),
            false,
        );
    }
    if swim {
        let arrival = (width * 0.55).clamp(1.25, 2.5);
        let reached = (width * 0.7).clamp(1.5, 3.5);
        let lookahead = (width * 1.5).clamp(3.0, 7.0);
        let clear = |point| {
            let movement = offset(point, at);
            let samples = (distance(point, at) / 0.5).ceil().max(1.0) as usize;
            motion_clear(world, mob, body, at, movement)
                && (1..=samples).all(|i| {
                    crate::swim_route::wet(
                        world,
                        add(at, scale(movement, i as f64 / samples as f64)),
                    )
                })
        };
        let waypoint = swim_lookahead(route, at, reached, lookahead, arrival, clear);
        if waypoint.is_none()
            && route.points.is_empty()
            && route.reached
            && let Some(progress) = request.swim_progress.as_mut()
        {
            progress.retries = 0;
            progress.target = target;
            progress.origin = at;
        }
        return (waypoint, true);
    }
    let arrival = 0.8;
    while route
        .points
        .front()
        .is_some_and(|&p| distance(at, p) <= arrival)
    {
        if let Some(point) = route.points.pop_front() {
            route.anchor = point;
            remember_path_node(&mut route.history, point);
        }
    }
    if ordinary_air && !route.points.is_empty() {
        let lookahead = air_lookahead();
        let point = route.air_lookahead(at, lookahead, air_clear);
        if point.is_none() {
            request.replan = true;
        }
        return (
            point.or_else(|| safe_direct_air_lookahead(at, target, lookahead, air_clear)),
            true,
        );
    }
    if ordinary_air {
        if route.reached || request.search.is_some() {
            let point = safe_direct_air_lookahead(at, target, air_lookahead(), air_clear);
            if point.is_none() {
                request.replan = true;
            }
            return (point, true);
        }
        return (None, true);
    }
    (
        route.points.front().copied().or_else(|| {
            ((route.reached || swarm || (ordinary_air && request.search.is_some())) && !swim)
                .then_some(target)
        }),
        true,
    )
}

/// Reject a stale result when the immediate movement is obstructed; leave a pending
/// search intact so a stopped controller can still receive its detour.
pub fn blocked(id: i32) {
    let mut planner = PLANNER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(request) = planner.requests.get_mut(&id)
        && !request.swarm
        && !request.swim
        && request.search.is_none()
    {
        if request.air.is_some() {
            request.replan = true;
        } else {
            request.route = None;
            request.submitted = tick_count().saturating_sub(20);
        }
    }
}

/// Advance pending searches outside the movement callbacks, round-robin, with both a
/// work cap, a host cell-read cap and a time limit checked between host queries.
/// The host exposes live cells rather than immutable
/// snapshots; cache each cell on first access, and keep the controller's local check.
pub fn tick(world: World<'_>, now: u64) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let mut planner = PLANNER.lock().unwrap_or_else(PoisonError::into_inner);
    let mut pellucida = None;
    advance(
        &mut planner,
        dimension,
        now,
        TICK_LIMITS,
        |pos| world.fluid_id(pos).is_some_and(|f| f.ends_with("water")),
        |pos, swarm| {
            world.collision_shape(pos).map(|shapes| {
                if !shapes.is_empty()
                    && swarm
                    && pellucida
                        .get_or_insert_with(|| {
                            crate::CONTENT
                                .get()
                                .and_then(|c| c.state("saintsdragons:draconian_pellucida"))
                        })
                        .is_some_and(|id| {
                            let mut state = [moddedmc_api::content::UNLOADED_STATE];
                            world.read(&[pos], &mut state) && state[0] == id
                        })
                {
                    return Box::<[CollisionBox]>::default();
                }
                shapes.into_boxed_slice()
            })
        },
    );
}

fn advance(
    planner: &mut Planner,
    dimension: &str,
    now: u64,
    limits: TickLimits,
    mut read_water: impl FnMut(Pos) -> bool,
    mut read_shapes: impl FnMut(Pos, bool) -> Option<Box<[CollisionBox]>>,
) {
    if planner.tick != now {
        planner.tick = now;
        planner.steps = 0;
        planner.elapsed = Duration::ZERO;
        planner.cell_reads = 0;
        planner
            .requests
            .retain(|_, r| now.saturating_sub(r.touched) <= LEASE);
        planner
            .objectives
            .retain(|_, objective| now.saturating_sub(objective.touched) <= LEASE);
        let Planner {
            requests, queue, ..
        } = &mut *planner;
        queue.retain(|id| requests.contains_key(id));
    }
    if planner.queue.is_empty() {
        return;
    }
    let started = Instant::now();
    let deadline = started + limits.time.saturating_sub(planner.elapsed);
    let mut skipped = 0;
    while planner.steps < limits.steps
        && planner.cell_reads < limits.cell_reads
        && Instant::now() < deadline
    {
        let Some(id) = planner.queue.pop_front() else {
            break;
        };
        let mut reads = planner.cell_reads;
        let Some(r) = planner.requests.get_mut(&id) else {
            continue;
        };
        if r.dimension != dimension {
            planner.queue.push_back(id);
            skipped += 1;
            if skipped >= planner.queue.len() {
                break;
            }
            continue;
        }
        skipped = 0;
        let Some(search) = r.search.as_mut() else {
            continue;
        };
        let search_bounds = search.bounds;
        let result = search.step(&mut |b, movement| {
            let sweep_key = std::array::from_fn(|i| {
                if i < 3 {
                    b.min[i].to_bits()
                } else {
                    movement[i - 3].to_bits()
                }
            });
            if let Some(&ok) = r.sweeps.get(&sweep_key) {
                return Ok(ok);
            }
            if Instant::now() >= deadline {
                return Err(());
            }
            if r.swim {
                // Sample the path's feet anchor at half-block intervals, including both ends.
                // The body itself is swept against real collision shapes below.
                let start = std::array::from_fn(|i| b.min[i] - search_bounds.min[i]);
                let steps = (length_squared(movement).sqrt() * 2.0).ceil().max(1.0) as usize;
                for i in 0..=steps {
                    let pos = cell(add(start, scale(movement, i as f64 / steps as f64)));
                    if let std::collections::hash_map::Entry::Vacant(entry) = r.water.entry(pos) {
                        if reads >= limits.cell_reads || Instant::now() >= deadline {
                            return Err(());
                        }
                        reads += 1;
                        entry.insert(read_water(pos));
                    }
                    if !r.water[&pos] {
                        r.sweeps.insert(sweep_key, false);
                        return Ok(false);
                    }
                }
            }
            let ok = sweep(b, movement, |pos, b, movement| {
                if let std::collections::hash_map::Entry::Vacant(entry) = r.cells.entry(pos) {
                    if reads >= limits.cell_reads || Instant::now() >= deadline {
                        return Err(());
                    }
                    reads += 1;
                    let shapes = read_shapes(pos, r.swarm);
                    entry.insert(shapes);
                }
                Ok(block_collision(pos, b, movement, r.cells[&pos].as_deref()))
            })?;
            r.sweeps.insert(sweep_key, ok);
            Ok(ok)
        });
        let yielded = result.is_err();
        if let Ok(Some(route)) = result {
            if let Some(air) = r.air.as_mut() {
                let width = search_bounds.max[0] - search_bounds.min[0];
                let moved =
                    needs_new_flight_route(search.origin, search.requested, r.active_target);
                let still_useful = route.points.back().is_some_and(|&end| {
                    distance(end, r.active_target) + (width * 0.25).max(1.0)
                        < distance(search.origin, r.active_target)
                });
                if moved && !still_useful {
                    r.replan = true;
                } else if route.useful_result(search.origin, search.requested, width) {
                    let mut route = route;
                    r.replan = moved;
                    if moved {
                        route.reached = false;
                    }
                    r.route = Some(route);
                } else if !r
                    .route
                    .as_ref()
                    .is_some_and(|p| p.usable(air.position, width))
                {
                    air.fail(now);
                    r.route = None;
                }
            } else if let Some(progress) = r.swim_progress.as_mut() {
                r.replan = false;
                if !route.reached || route.points.is_empty() {
                    if r.route.as_ref().is_none_or(|p| p.points.is_empty()) {
                        progress.fail(r.target, progress.position, now);
                        r.route = None;
                    }
                } else {
                    progress.reset_stuck(progress.position, now);
                    r.route = Some(route);
                }
            } else {
                r.route = Some(route);
            }
            r.search = None;
            if r.swarm {
                r.submitted = now;
            }
            r.cells = HashMap::new();
            r.water = HashMap::new();
            r.sweeps = HashMap::new();
        } else {
            planner.queue.push_back(id);
        }
        planner.steps += 1;
        planner.cell_reads = reads;
        if yielded {
            break;
        }
    }
    planner.elapsed += started.elapsed();
}

#[cfg(test)]
mod tests {
    #[test]
    fn arrival_cancels_pending_route_and_retains_objective_until_reissued_or_stopped() {
        // AsyncFlightController.java:173-199,228-240,260-289;
        // FlightRoutePolicy.java:21-32.
        let mut planner = Planner::default();
        let at = [0.0; 3];
        let mut request = AirObjective {
            dimension: "minecraft:overworld",
            target: [2.0, 0.0, 0.0],
            purpose: AirPurpose::Track,
            touched: 1,
            arrived_at: None,
        };
        assert_eq!(planner.request_air(1, request, at, false), AirCommand::Move);
        planner.queue.push_back(1);
        request.touched = 2;
        assert_eq!(
            planner.request_air(1, request, at, true),
            AirCommand::Arrived
        );
        assert!(planner.queue.is_empty());
        assert_eq!(planner.objectives[&1].arrived_at, Some(2));
        request.touched = 3;
        request.purpose = AirPurpose::Dive;
        assert_eq!(
            planner.request_air(1, request, at, true),
            AirCommand::Settling
        );
        request.purpose = AirPurpose::Maneuver;
        assert_eq!(
            planner.request_air(1, request, at, true),
            AirCommand::Arrived
        );
        request.touched = 4;
        assert_eq!(planner.request_air(1, request, at, false), AirCommand::Move);
        assert_eq!(planner.objectives[&1].arrived_at, None);
        planner.forget(1);
        assert!(!planner.objectives.contains_key(&1));
        assert_eq!(
            planner.request_air(1, request, at, true),
            AirCommand::Arrived
        );
    }

    #[test]
    fn flight_lookahead_recovers_progress_and_respects_sharp_corners() {
        // AsyncFlightPathGeometry.java:36-83: nearest segment and sharp corner dot.
        let mut route = Route {
            anchor: [0.0; 3],
            history: VecDeque::new(),
            points: VecDeque::from([[4.0, 0.0, 0.0], [12.0, 0.0, 0.0], [12.0, 0.0, 12.0]]),
            reached: true,
            direct: false,
        };
        assert_eq!(
            route.air_lookahead([5.0, 0.0, 0.0], 6.0, |_| true),
            Some([11.0, 0.0, 0.0])
        );
        assert_eq!(route.anchor, [4.0, 0.0, 0.0]);
        assert_eq!(
            route.air_lookahead([8.0, 0.0, 0.0], 12.0, |_| true),
            Some([12.0, 0.0, 0.0])
        );
        assert_eq!(
            route.air_lookahead([12.0, 0.0, 2.0], 6.0, |_| true),
            Some([12.0, 0.0, 8.0])
        );
    }

    #[test]
    fn flight_lookahead_checks_fallback_and_bounds_direct_steering() {
        // AsyncFlightPathResolver.java:254-267, 281-300; AsyncFlightController.java:105.
        let mut route = Route {
            anchor: [0.0; 3],
            history: VecDeque::new(),
            points: VecDeque::from([[4.0, 0.0, 0.0], [12.0, 0.0, 0.0]]),
            reached: true,
            direct: false,
        };
        let at = [1.0, 0.0, 1.0];
        assert_eq!(
            route.air_lookahead(at, 6.0, |p| p[0] <= 4.0),
            Some([4.0, 0.0, 0.0])
        );
        assert_eq!(
            route.air_lookahead(at, 6.0, |p| p[0] <= 1.0),
            Some([1.0, 0.0, 0.0])
        );
        assert_eq!(route.air_lookahead(at, 6.0, |_| false), None);
        assert_eq!(air_lookahead_distance([0.0; 3]), 6.0);
        assert_eq!(air_lookahead_distance([1.0, 0.0, 0.0]), 14.0);
        assert_eq!(air_lookahead_distance([10.0, 0.0, 0.0]), 24.0);
        assert_eq!(
            safe_direct_air_lookahead([0.0; 3], [30.0, 0.0, 0.0], 6.0, |_| true),
            Some([6.0, 0.0, 0.0])
        );
        assert_eq!(
            safe_direct_air_lookahead([0.0; 3], [30.0, 0.0, 0.0], 6.0, |_| false),
            None
        );
    }

    #[test]
    fn flight_endpoint_retargets_from_last_grid_node_only_when_clear() {
        // AsyncFlightPathResolver.java:173-187; FlightRoutePolicy.java:8.
        let grid = [10.0, 0.0, 0.0];
        let mut route = Route {
            anchor: [0.0; 3],
            history: VecDeque::new(),
            points: VecDeque::from([grid, [10.5, 0.0, 0.0]]),
            reached: true,
            direct: false,
        };
        let first = [11.0, 0.0, 0.0];
        assert!(route.retarget_endpoint(first, |from, to| from == grid && to == first));
        assert_eq!(route.points, VecDeque::from([grid, first]));
        let second = [12.0, 0.0, 0.0];
        assert!(!route.retarget_endpoint(second, |_, _| false));
        assert_eq!(route.points.back(), Some(&first));
        assert!(!route.retarget_endpoint([34.01, 0.0, 0.0], |_, _| true));
        assert!(route.retarget_endpoint([34.0, 0.0, 0.0], |from, _| from == grid));
        assert_eq!(route.points.len(), 2);
        route.points.pop_front();
        route.anchor = grid;
        assert!(route.retarget_endpoint(second, |from, to| from == grid && to == second));
        route.anchor = route.points.pop_front().unwrap();
        assert!(route.retarget_endpoint(second, |_, _| false));
        assert!(!route.retarget_endpoint(first, |_, _| true));
    }

    #[test]
    fn partial_route_extends_within_sixteen_blocks_and_requires_useful_progress() {
        let route = Route {
            anchor: [0.0; 3],
            history: VecDeque::new(),
            points: VecDeque::from([[10.0, 0.0, 0.0], [20.0, 0.0, 0.0]]),
            reached: false,
            direct: false,
        };
        assert!(!route.should_extend([3.99, 0.0, 0.0]));
        assert!(route.should_extend([4.0, 0.0, 0.0]));
        assert!(route.usable([4.0, 0.0, 0.0], 4.0));
        assert!(!route.usable([18.0, 0.0, 0.0], 4.0));
        assert!(route.useful_result([0.0; 3], [30.0, 0.0, 0.0], 4.0));
        assert!(!route.useful_result([19.0, 0.0, 0.0], [30.0, 0.0, 0.0], 4.0));
    }

    #[test]
    fn swim_stuck_detector_counts_thirty_ticks_and_resets_on_movement() {
        let origin = [0.0; 3];
        let target = [20.0, 0.0, 0.0];
        let mut progress = SwimProgress::new(origin, target, 0);
        assert!(!progress.sample(origin, 9));
        assert!(!progress.sample(origin, 10));
        assert!(!progress.sample([0.1, 0.0, 0.0], 20));
        assert!(!progress.sample([0.18, 0.0, 0.0], 30));
        assert!(!progress.sample([0.18, 0.0, 0.0], 40));
        assert!(!progress.sample([0.18, 0.0, 0.0], 50));
        assert!(progress.sample([0.18, 0.0, 0.0], 60));
    }

    #[test]
    fn swim_retries_reject_nearby_targets_and_reset_after_progress() {
        let at = [0.0; 3];
        let target = [20.0, 0.0, 0.0];
        let mut progress = SwimProgress::new(at, target, 0);
        for i in 0..4 {
            assert!(!progress.fail(target, at, i * 20));
        }
        assert!(progress.fail(target, at, 80));
        assert!(progress.rejected([24.0, 0.0, 0.0], 179));
        assert!(!progress.rejected([24.01, 0.0, 0.0], 179));
        assert!(!progress.rejected(target, 180));
        assert!(!progress.fail(target, at, 181));
        assert!(!progress.fail([28.0, 0.0, 0.0], at, 182));
        assert_eq!(progress.retries, 2);
        progress.prepare(at, [28.01, 0.0, 0.0]);
        assert_eq!(progress.retries, 0);
        assert!(!progress.fail(target, at, 183));
        progress.prepare([8.0, 0.0, 0.0], target);
        assert_eq!(progress.retries, 0);
    }

    #[test]
    fn swim_lookahead_recovers_displacement_without_skipping_obstruction() {
        let mut route = Route {
            anchor: [0.0; 3],
            history: VecDeque::new(),
            points: VecDeque::from([
                [2.0, 0.0, 0.0],
                [4.0, 0.0, 0.0],
                [6.0, 0.0, 0.0],
                [8.0, 0.0, 0.0],
            ]),
            reached: true,
            direct: false,
        };
        assert_eq!(
            swim_lookahead(&mut route, [4.4, 0.0, 0.0], 1.5, 7.0, 1.25, |p| p[0] < 8.0),
            Some([6.0, 0.0, 0.0])
        );
        assert_eq!(
            swim_lookahead(&mut route, [7.0, 0.0, 0.0], 1.5, 7.0, 1.25, |_| true),
            None
        );
        assert!(route.points.is_empty());
    }

    #[test]
    fn flight_recovery_backs_off_thirty_ticks_and_fails_after_five_retries() {
        let mut progress = AirProgress::new([0.0; 3]);
        for tick in 0..19 {
            assert!(!progress.sample(tick, [0.0; 3], true));
        }
        assert!(progress.sample(19, [0.0; 3], true));
        for retry in 0..5 {
            let now = 19 + retry * 30;
            progress.fail(now);
            assert!(!progress.failed);
            assert!(progress.in_backoff(now + 29));
            assert!(!progress.in_backoff(now + 30));
        }
        progress.fail(169);
        assert!(progress.failed);

        let mut progress = AirProgress::new([0.0; 3]);
        progress.fail(0);
        assert!(!progress.sample(30, [0.49, 0.0, 0.0], true));
        assert_eq!(progress.retries, 1);
        assert!(!progress.sample(31, [0.5, 0.0, 0.0], true));
        assert_eq!(progress.retries, 0);
        assert_eq!(progress.stuck_ticks, 0);
    }

    #[test]
    fn descent_approach_retains_leg_checks_corridor_and_skips_explicit_dives() {
        let at = [0.0, 30.0, 0.0];
        let destination = [0.0, 10.0, 0.0];
        let mut steering = DescentSteering::default();
        let leg = steering.guide(
            at,
            [0.0; 3],
            0.0,
            0,
            destination,
            destination,
            false,
            false,
            1.0,
            1.0,
            |_, _| true,
        );
        assert_eq!(leg, [0.0, 30.0 - 14.0 * 0.65, 14.0]);
        assert_eq!(steering.next_attempt, 12);
        assert_eq!(steering.next_check, 4);
        assert_eq!(steering.leg.as_ref().map(|leg| leg.expires), Some(44));
        assert_eq!(
            steering.guide(
                at,
                [0.0; 3],
                0.0,
                3,
                destination,
                destination,
                false,
                false,
                1.0,
                1.0,
                |_, _| false
            ),
            leg
        );
        assert_eq!(
            steering.guide(
                at,
                [0.0; 3],
                0.0,
                4,
                destination,
                destination,
                false,
                false,
                1.0,
                1.0,
                |_, _| false
            ),
            destination
        );
        assert!(steering.leg.is_none());
        assert_eq!(
            steering.guide(
                at,
                [0.0; 3],
                0.0,
                12,
                destination,
                destination,
                false,
                true,
                1.0,
                1.0,
                |_, _| true
            ),
            destination
        );
        assert!(steering.leg.is_none());
    }

    #[test]
    fn flight_route_replans_for_altitude_heading_and_distance() {
        let at = [0.0; 3];
        assert!(needs_new_flight_route(
            at,
            [10.0, 0.0, 0.0],
            [14.0, 0.0, 0.0]
        ));
        assert!(needs_new_flight_route(
            at,
            [10.0, 0.0, 0.0],
            [10.0, 2.0, 0.0]
        ));
        assert!(needs_new_flight_route(at, [2.0, 0.0, 0.0], [0.0, 0.0, 2.0]));
        assert!(!needs_new_flight_route(
            at,
            [0.5, 0.0, 0.0],
            [0.0, 0.0, 0.5]
        ));
        assert!(!needs_new_flight_route(
            at,
            [10.0, 0.0, 0.0],
            [11.0, 1.0, 1.0]
        ));
    }

    #[test]
    fn swarm_stuck_recovery_samples_entity_age_and_resets_after_motion() {
        let mut progress = SwarmProgress::new([0.0; 3]);
        assert!(!progress.sample(10, [0.0; 3], true));
        assert!(!progress.sample(11, [0.0; 3], false));
        assert!(!progress.sample(20, [0.0; 3], false));
        assert!(!progress.sample(20, [0.0; 3], false));
        assert!(!progress.sample(30, [0.0; 3], false));
        assert!(!progress.sample(40, [0.21, 0.0, 0.0], false));
        assert!(!progress.sample(50, [0.21, 0.0, 0.0], false));
        assert!(!progress.sample(60, [0.21, 0.0, 0.0], false));
        assert!(progress.sample(70, [0.21, 0.0, 0.0], false));
        assert!(!progress.sample(80, [0.21, 0.0, 0.0], false));
    }
    #[test]
    fn swarm_lookahead_advances_only_across_consecutive_clear_nodes() {
        let points = [
            [1.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [5.0, 0.0, 0.0],
        ];
        let mut route = VecDeque::from(points);
        let mut history = VecDeque::new();
        assert_eq!(
            swarm_lookahead(&mut route, &mut history, [0.0; 3], |p| p[0] != 3.0),
            Some(points[1])
        );
        assert_eq!(route.front(), Some(&points[1]));
        assert_eq!(
            swarm_lookahead(&mut route, &mut history, [0.0; 3], |_| true),
            Some(points[2])
        );
        assert_eq!(
            swarm_lookahead(&mut route, &mut history, [0.0; 3], |_| false),
            None
        );
        assert_eq!(history, VecDeque::from([points[0], points[1]]));
        let mut last = VecDeque::from([[1.0, 0.0, 0.0]]);
        assert_eq!(
            swarm_lookahead(&mut last, &mut history, [0.0; 3], |_| true),
            Some(points[0])
        );
    }
    use super::*;

    #[test]
    fn debug_path_keeps_only_the_last_32_consumed_nodes_and_caps_the_slice() {
        let mut route = Route {
            points: (40..600).map(|n| [f64::from(n), 0., 0.]).collect(),
            history: VecDeque::new(),
            anchor: [0.; 3],
            reached: true,
            direct: false,
        };
        for n in 0..40 {
            remember_path_node(&mut route.history, [f64::from(n), 0., 0.]);
        }
        let points = route.debug_points();
        assert_eq!(route.history.len(), 32);
        assert_eq!(points.len(), 512);
        assert_eq!(points[0], [8., 0., 0.]);
        assert_eq!(points[32], [40., 0., 0.]);
    }

    #[test]
    fn eight_dragon_tick_cost() {
        measure_eight_dragon_ticks(TickLimits {
            steps: 32,
            cell_reads: 512,
            time: Duration::from_millis(2),
        });
        measure_eight_dragon_ticks(TICK_LIMITS);
    }

    fn measure_eight_dragon_ticks(limits: TickLimits) {
        let mut planner = Planner::default();
        let dimension = "minecraft:overworld";
        let bounds = Bounds {
            min: [-0.9, 0.0, -0.9],
            max: [0.9, 2.0, 0.9],
        };
        for id in 0..8 {
            let z = f64::from(id) * 12.0 + 0.5;
            let origin = [0.5, 8.5, z];
            let target = [40.5, 8.5, z];
            planner.requests.insert(
                id,
                Request {
                    dimension,
                    target,
                    active_target: target,
                    touched: 0,
                    submitted: 0,
                    swarm: false,
                    swim: false,
                    progress: None,
                    swim_progress: None,
                    air: Some(AirProgress::new(origin)),
                    descent: DescentSteering::default(),
                    replan: false,
                    search: Some(Search::new(origin, target, bounds, (-64, 320))),
                    route: None,
                    cells: HashMap::new(),
                    water: HashMap::new(),
                    sweeps: HashMap::new(),
                },
            );
            planner.queue.push_back(id);
        }
        let mut times = Vec::new();
        for now in 1..=4000 {
            for r in planner.requests.values_mut() {
                r.touched = now;
            }
            let start = Instant::now();
            advance(
                &mut planner,
                dimension,
                now,
                limits,
                |_| true,
                |pos, _| {
                    let solid = pos.x == 18 && (5..=12).contains(&pos.y);
                    Some(if solid {
                        vec![CollisionBox {
                            min: [0.0; 3],
                            max: [1.0; 3],
                        }]
                        .into_boxed_slice()
                    } else {
                        Box::default()
                    })
                },
            );
            times.push(start.elapsed());
            assert!(planner.steps <= limits.steps);
            assert!(planner.cell_reads <= limits.cell_reads);
            if planner.queue.is_empty() {
                break;
            }
        }
        assert!(planner.queue.is_empty(), "eight requests must finish");
        assert_eq!(
            planner
                .requests
                .values()
                .filter(|r| r.route.as_ref().is_some_and(|p| p.reached))
                .count(),
            8
        );
        times.sort_unstable();
        let mean = times.iter().sum::<Duration>() / times.len() as u32;
        eprintln!(
            "8-dragon planner ({} steps / {} cells / {} us): {} active ticks, mean {:.3} ms, median {:.3} ms, p95 {:.3} ms, max {:.3} ms (synthetic cells, excludes ABI latency)",
            limits.steps,
            limits.cell_reads,
            limits.time.as_micros(),
            times.len(),
            mean.as_secs_f64() * 1000.0,
            times[times.len() / 2].as_secs_f64() * 1000.0,
            times[(times.len() - 1) * 95 / 100].as_secs_f64() * 1000.0,
            times.last().unwrap().as_secs_f64() * 1000.0
        );
    }

    #[test]
    fn routes_around_wall_with_bounded_expansions_and_confirmed_edges() {
        let bounds = Bounds {
            min: [-0.3, 0.0, -0.3],
            max: [0.3, 0.8, 0.3],
        };
        let wall = Bounds {
            min: [4.0, -2.0, -2.0],
            max: [5.0, 4.0, 2.0],
        };
        let mut clear = |b, m| Ok(!collides(b, m, wall));
        let mut search = Search::new([0.5, 0.5, 0.5], [10.5, 0.5, 0.5], bounds, (-64, 320));
        let mut route = None;
        for _ in 0..MAX_VISITED * 4 {
            if let Some(result) = search.step(&mut clear).unwrap() {
                route = Some(result);
                break;
            }
        }
        let route = route.expect("bounded search");
        assert!(route.reached);
        assert!(search.visited < 300, "visited {}", search.visited);
        assert!(route.points.len() >= 2);
        let mut from = search.origin;
        for to in route.points {
            assert!(search.segment(from, to, &mut clear).unwrap());
            from = to;
        }
        assert_eq!(from, search.requested);
    }

    #[test]
    fn clear_route_and_truncated_route_use_java_limit() {
        let bounds = Bounds {
            min: [-0.5, 0.0, -0.5],
            max: [0.5, 1.0, 0.5],
        };
        let mut search = Search::new([0.5; 3], [200.5, 0.5, 0.5], bounds, (-64, 320));
        let route = search.step(&mut |_, _| Ok(true)).unwrap().unwrap();
        assert!(!route.reached);
        assert_eq!(route.points.back(), Some(&[128.5, 0.5, 0.5]));
        assert_eq!(search.visited, 0);
    }

    #[test]
    fn swept_swarm_clearance_passes_ignored_block_but_not_thin_obstacles() {
        let body = Bounds {
            min: [0.0; 3],
            max: [0.5; 3],
        };
        let movement = [4.0, 0.0, 0.0];
        let pane = Pos { x: 2, y: 0, z: 0 };
        let shapes = |pos| {
            Some(if pos == pane {
                vec![CollisionBox {
                    min: [0.45, 0.0, 0.0],
                    max: [0.55, 1.0, 1.0],
                }]
            } else {
                Vec::new()
            })
        };
        assert!(!swept_blocks_clear(body, movement, shapes, |_| false));
        assert!(swept_blocks_clear(body, movement, shapes, |pos| pos == pane));
        assert!(!swept_blocks_clear(
            body,
            movement,
            |pos| { if pos == pane { None } else { shapes(pos) } },
            |pos| pos == pane
        ));
    }

    #[test]
    fn swept_boxes_detect_thin_obstacles_but_not_touching_or_moving_away() {
        let body = Bounds {
            min: [0.0; 3],
            max: [1.0; 3],
        };
        let obstacle = Bounds {
            min: [2.0, 0.0, 0.0],
            max: [2.1, 1.0, 1.0],
        };
        assert!(collides(body, [4.0, 0.0, 0.0], obstacle));
        assert!(!collides(body, [1.0, 0.0, 0.0], obstacle));
        assert!(!collides(
            body.at([1.0, 0.0, 0.0]),
            [-1.0, 0.0, 0.0],
            obstacle
        ));
    }
}
