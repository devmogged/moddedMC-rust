//! Bounded surface navigation for an admitted hull in loaded water.
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, VecDeque},
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{Pos, content::World, tick_count};

type Cell = [i32; 2];

struct Route {
    goal: Cell,
    deadline: u64,
    points: VecDeque<Cell>,
}

static ROUTES: LazyLock<Mutex<HashMap<(usize, i32), Route>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const SEARCH_LIMIT: usize = 768;
const TURN_REACHED: f64 = 1.2;

fn search_reach(reach: f64) -> i32 {
    // A cell is popped as soon as the hull is within TURN_REACHED of its
    // center, and a moving target may be anywhere in its own cell. Plan far
    // enough in that discarding the final turn cannot strand a vessel just
    // outside its real arrival radius. The Captain still stops at that radius.
    (reach - TURN_REACHED - std::f64::consts::FRAC_1_SQRT_2)
        .max(0.)
        .floor() as i32
}

pub(crate) fn steering_target(
    world: World<'_>,
    vessel: i32,
    origin: [f64; 3],
    target: [f64; 3],
    reach: f64,
    radius: i32,
) -> Option<[f64; 3]> {
    let start = [origin[0].floor() as i32, origin[2].floor() as i32];
    let goal = [target[0].floor() as i32, target[2].floor() as i32];
    let y = origin[1].floor() as i32;
    let water = |pos| {
        matches!(
            world.fluid_id(pos).as_deref(),
            Some("minecraft:water" | "minecraft:flowing_water")
        )
    };
    let clear = |[x, z]: Cell| {
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let pos = Pos {
                    x: x + dx,
                    y,
                    z: z + dz,
                };
                if !water(pos) && !water(Pos { y: y - 1, ..pos }) {
                    return false;
                }
                if !world
                    .collision_shape(pos)
                    .is_some_and(|shape| shape.is_empty())
                {
                    return false;
                }
            }
        }
        true
    };
    let now = tick_count();
    let key = (world.id(), vessel);
    {
        let mut routes = ROUTES.lock().ok()?;
        if let Some(route) = routes.get_mut(&key)
            && route.deadline > now
            && distance(route.goal, goal) <= 3
        {
            while route.points.front().is_some_and(|&point| {
                (f64::from(point[0]) + 0.5 - origin[0]).hypot(f64::from(point[1]) + 0.5 - origin[2])
                    <= TURN_REACHED
            }) {
                route.points.pop_front();
            }
            if let Some(&point) = route.points.front() {
                let step = [
                    (point[0] - start[0]).signum(),
                    (point[1] - start[1]).signum(),
                ];
                let next = [start[0] + step[0], start[1] + step[1]];
                if clear(next) {
                    return Some(center(point, origin[1]));
                }
            }
            return None;
        }
    }
    // Land or unavailable chunks never count as water nodes. If the final
    // waypoint is beyond the search budget, progress only along known water.
    let points = water_path(start, goal, search_reach(reach), clear);
    let steering = points.front().map(|&point| center(point, origin[1]));
    let mut routes = ROUTES.lock().ok()?;
    routes.retain(|_, route| route.deadline > now);
    routes.insert(
        key,
        Route {
            goal,
            deadline: now + 40,
            points,
        },
    );
    steering
}

fn center([x, z]: Cell, y: f64) -> [f64; 3] {
    [f64::from(x) + 0.5, y, f64::from(z) + 0.5]
}

fn distance([x, z]: Cell, [a, b]: Cell) -> i32 {
    (x - a).abs() + (z - b).abs()
}

fn water_path(
    start: Cell,
    goal: Cell,
    reach: i32,
    mut clear: impl FnMut(Cell) -> bool,
) -> VecDeque<Cell> {
    let mut queue = BinaryHeap::from([Reverse((distance(start, goal), 0, start))]);
    let mut visited = HashMap::from([(start, (0, start))]);
    let mut blocked = std::collections::HashSet::new();
    let mut best = start;
    for _ in 0..SEARCH_LIMIT {
        let Some(Reverse((_, cost, cell))) = queue.pop() else {
            break;
        };
        if visited
            .get(&cell)
            .is_some_and(|&(previous, _)| previous != cost)
        {
            continue;
        }
        if distance(cell, goal) < distance(best, goal) {
            best = cell;
        }
        if distance(cell, goal) <= reach {
            break;
        }
        for [dx, dz] in [[1, 0], [0, 1], [-1, 0], [0, -1]] {
            let next = [cell[0] + dx, cell[1] + dz];
            if blocked.contains(&next)
                || visited.get(&next).is_some_and(|&(old, _)| old <= cost + 1)
            {
                continue;
            }
            if !visited.contains_key(&next) && !clear(next) {
                blocked.insert(next);
                continue;
            }
            visited.insert(next, (cost + 1, cell));
            queue.push(Reverse((cost + 1 + distance(next, goal), cost + 1, next)));
        }
    }
    let mut path = VecDeque::new();
    while best != start {
        path.push_front(best);
        best = visited[&best].1;
    }
    // Coalesce straight runs while retaining the cells where the hull must turn.
    let mut turns = VecDeque::new();
    let mut previous = start;
    let mut direction = [0, 0];
    for point in path {
        let step = [point[0] - previous[0], point[1] - previous[1]];
        if direction != [0, 0] && direction != step {
            turns.push_back(previous);
        }
        previous = point;
        direction = step;
    }
    if previous != start {
        turns.push_back(previous);
    }
    turns
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captain_keeps_steering_until_the_hull_reaches_the_waypoint() {
        let reach = 150_f64.sqrt();
        let goal = [1025, 1024];
        // On a return trip the cog settled 12.65 blocks out. The old last
        // cell at z=1036.5 was consumed early, leaving no forward input.
        let point = water_path([1025, 1037], goal, search_reach(reach), |_| true)
            .pop_front()
            .unwrap();
        let [x, _, z] = center(point, 0.);
        assert!((x - 1025.04).hypot(z - 1037.145) > TURN_REACHED);
        assert!((x - 1025.5).hypot(z - 1024.5) + TURN_REACHED <= reach);
        // An unavailable channel still stops the search short of the goal.
        let path = water_path([1025, 1037], goal, search_reach(reach), |[x, z]| {
            x == 1025 && z >= 1036
        });
        assert_eq!(path.back(), Some(&[1025, 1036]));
    }
}
