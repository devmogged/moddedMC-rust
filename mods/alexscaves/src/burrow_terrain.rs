//! Loaded-cell material routing and real, swept native burrow movement.
//! Phasing never grants permission to cross an unknown or a protected shape.

use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap, VecDeque},
};

use moddedmc_api::{
    Pos,
    abi::{CollisionBox, ENTITY_NO_PHYSICS, EntityBody},
    content::{self, Content, World},
    entities::Entity,
    mobs,
    tags::{self, Tags},
};

const MAX_NODES: usize = 768;
const MAX_BODY_CELLS: i32 = 12;
const EPSILON: f64 = 1.0e-7;

#[derive(Clone, Copy)]
struct Cell {
    air: bool,
    diggable: bool,
    wet: bool,
}

pub(crate) struct Terrain<'a> {
    world: World<'a>,
    content: Content,
    tags: Tags,
    forbidden: &'static str,
    cells: HashMap<Pos, Cell>,
}

impl<'a> Terrain<'a> {
    pub(crate) fn new(world: World<'a>, forbidden: &'static str) -> Option<Self> {
        Some(Self {
            world,
            content: content::require().ok()?,
            tags: tags::require().ok()?,
            forbidden,
            cells: HashMap::new(),
        })
    }

    fn cell(&mut self, pos: Pos) -> Option<Cell> {
        if let Some(&cell) = self.cells.get(&pos) {
            return Some(cell);
        }
        let state = self.world.block_state(pos)?;
        let selector = self.content.describe_state(state)?;
        let id = selector.split('[').next()?;
        let wet = self
            .world
            .with_fluid_id(pos, |fluid| fluid != "minecraft:empty")?;
        let air = matches!(
            id,
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        );
        let diggable = !air
            && !wet
            && !self.tags.contains("block", self.forbidden, id)
            && self.world.block_can_occlude(pos)?;
        let cell = Cell { air, diggable, wet };
        self.cells.insert(pos, cell);
        Some(cell)
    }

    pub(crate) fn world_min_y(&self) -> Option<i32> {
        self.world.min_y()
    }

    pub(crate) fn air(&mut self, pos: Pos) -> Option<bool> {
        self.cell(pos).map(|cell| cell.air)
    }

    pub(crate) fn diggable(&mut self, pos: Pos) -> bool {
        self.cell(pos).is_some_and(|cell| cell.diggable)
    }

    pub(crate) fn safe_dig(&mut self, at: Pos) -> bool {
        self.world.min_y().is_some_and(|minimum| at.y > minimum)
            && self.diggable(at)
            && self.diggable(at.offset(0, -1, 0))
    }

    /// Follow the actual release's air-to-soil descent. Never fetch a chunk
    /// or silently skip the first non-air (possibly forbidden) material.
    pub(crate) fn soil(&mut self, mut at: Pos) -> Option<Pos> {
        let floor = self.world.min_y()?;
        while at.y > floor && self.air(at)? {
            at.y -= 1;
        }
        self.safe_dig(at).then_some(at)
    }

    /// A genuine clear body-space exit, not the first air *through* a
    /// protected ceiling. Search the current and neighbouring columns and
    /// require both the entire destination body and swept approach to fit.
    pub(crate) fn surface(&mut self, mob: Entity<'_>) -> Option<Pos> {
        let view = mob.view()?;
        let body = mob.body()?;
        let at = Pos::from_coords(view.position);
        let mut best = None;
        let mut distance = f64::INFINITY;
        for dx in -1..=1 {
            for dz in -1..=1 {
                let mut candidate = at.offset(dx, 0, dz);
                for _ in 0..=512 {
                    let Some(cell) = self.cell(candidate) else {
                        break;
                    };
                    if cell.air && self.exit_reachable(view.position, body, candidate) {
                        let difference = squared(at, candidate);
                        if difference < distance {
                            best = Some(candidate);
                            distance = difference;
                        }
                        break;
                    }
                    // A column may traverse the released diggable material
                    // or open space, but never select air beyond an obstacle.
                    if !cell.air && !cell.diggable {
                        break;
                    }
                    if squared(at, candidate) >= distance {
                        break;
                    }
                    candidate.y = candidate.y.checked_add(1)?;
                }
            }
        }
        best
    }

    pub(crate) fn exit_reachable(
        &mut self,
        position: [f64; 3],
        body: EntityBody,
        exit: Pos,
    ) -> bool {
        let point = [
            f64::from(exit.x) + 0.5,
            f64::from(exit.y),
            f64::from(exit.z) + 0.5,
        ];
        let motion = std::array::from_fn::<_, 3, _>(|i| point[i] - position[i]);
        let mut destination = body;
        translate_body(&mut destination, motion);
        // Ordinary collision here: diggable stone still makes a destination
        // in-wall, even though it is allowed during the physical approach.
        let Some(shapes) = self.blockers(destination, [0.; 3], false) else {
            return false;
        };
        if shapes
            .iter()
            .any(|&shape| (0..3).all(|axis| overlaps(destination, shape, axis)))
        {
            return false;
        }
        // The existing swept-body kernel has a bounded span. Check a long
        // approach in short segments, without moving the actual actor.
        let span = motion.into_iter().map(f64::abs).fold(0., f64::max);
        let steps = (span / 8.).ceil().max(1.) as u32;
        if steps > 65 {
            return false;
        }
        let step = motion.map(|axis| axis / f64::from(steps));
        let mut probe = body;
        for _ in 0..steps {
            let Some(shapes) = self.blockers(probe, step, true) else {
                return false;
            };
            let Some(admitted) = clip_motion(probe, step, &shapes) else {
                return false;
            };
            if (0..3).any(|axis| (admitted[axis] - step[axis]).abs() > EPSILON) {
                return false;
            }
            translate_body(&mut probe, admitted);
        }
        true
    }

    /// Bounded best-first native-position route through the actual admitted
    /// solid cells. Diagonals require every constituent neighbouring column.
    /// Unavailable cells never become traversable or candidate endpoints.
    pub(crate) fn route(&mut self, start: Pos, goal: Pos) -> Option<VecDeque<Pos>> {
        if !self.safe_dig(start) || !self.safe_dig(goal) {
            return None;
        }
        if start == goal {
            return Some(VecDeque::from([start]));
        }
        let mut open = BinaryHeap::new();
        let mut visited = HashMap::from([(
            start,
            Visit {
                cost: 0.,
                parent: None,
            },
        )]);
        let mut counter = 0;
        open.push(Search {
            pos: start,
            cost: 0.,
            estimate: length(start, goal),
            order: counter,
        });
        let mut best = start;
        for _ in 0..MAX_NODES {
            let Some(node) = open.pop() else { break };
            if visited
                .get(&node.pos)
                .is_none_or(|known| known.cost < node.cost)
            {
                continue;
            }
            if length(node.pos, goal) < length(best, goal) {
                best = node.pos;
            }
            if node.pos == goal {
                return Some(chain(&visited, start, goal));
            }
            for dy in -1..=1 {
                for dx in -1..=1 {
                    for dz in -1..=1 {
                        let Some(next) = self.admitted_neighbor(node.pos, [dx, dy, dz]) else {
                            continue;
                        };
                        let cost = node.cost + length(node.pos, next);
                        if visited.get(&next).is_some_and(|old| old.cost <= cost) {
                            continue;
                        }
                        visited.insert(
                            next,
                            Visit {
                                cost,
                                parent: Some(node.pos),
                            },
                        );
                        counter += 1;
                        open.push(Search {
                            pos: next,
                            cost,
                            estimate: cost + length(next, goal),
                            order: counter,
                        });
                    }
                }
            }
        }
        // Corrodent.canReach accepts the original squared integer endpoint
        // margin. A partial route beyond that margin is not a success.
        (best != start && squared(best, goal) <= 3.).then(|| chain(&visited, start, best))
    }

    fn admitted_neighbor(&mut self, at: Pos, delta: [i32; 3]) -> Option<Pos> {
        if delta == [0; 3] {
            return None;
        }
        for pattern in 1_u8..=7 {
            let components =
                std::array::from_fn::<_, 3, _>(
                    |i| {
                        if pattern & (1 << i) == 0 { 0 } else { delta[i] }
                    },
                );
            if components == [0; 3] {
                continue;
            }
            if !self.safe_dig(at.offset(components[0], components[1], components[2])) {
                return None;
            }
        }
        Some(at.offset(delta[0], delta[1], delta[2]))
    }

    fn blockers(
        &mut self,
        body: EntityBody,
        motion: [f64; 3],
        allow_digging: bool,
    ) -> Option<Vec<CollisionBox>> {
        if !motion.into_iter().all(f64::is_finite) {
            return None;
        }
        let min = std::array::from_fn::<i32, 3, _>(|i| {
            (body.min[i] + motion[i].min(0.) + EPSILON).floor() as i32
        });
        let max = std::array::from_fn::<i32, 3, _>(|i| {
            (body.max[i] + motion[i].max(0.) - EPSILON).floor() as i32
        });
        if (0..3).any(|i| max[i] < min[i] || max[i].abs_diff(min[i]) > MAX_BODY_CELLS as u32) {
            return None;
        }
        let mut shapes = Vec::new();
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                for x in min[0]..=max[0] {
                    let at = Pos { x, y, z };
                    let cell = self.cell(at)?;
                    if allow_digging && cell.diggable {
                        continue;
                    }
                    let origin = [x, y, z].map(f64::from);
                    let mut boxes = if cell.wet {
                        vec![CollisionBox {
                            min: [0.; 3],
                            max: [1.; 3],
                        }]
                    } else {
                        self.world.collision_shape(at)?
                    };
                    for b in &mut boxes {
                        for (i, offset) in origin.into_iter().enumerate() {
                            b.min[i] += offset;
                            b.max[i] += offset;
                        }
                    }
                    shapes.extend(boxes);
                }
            }
        }
        Some(shapes)
    }

    /// Execute one actual native move with no-physics only inside the
    /// already admitted swept body. Immediately restore normal collision.
    /// No changing terrain, no target teleport, and no persistent no-clip.
    pub(crate) fn move_admitted(
        &mut self,
        actor: Entity<'_>,
        motion: [f64; 3],
    ) -> Option<[f64; 3]> {
        let body = actor.body()?;
        let shapes = self.blockers(body, motion, true)?;
        let delta = clip_motion(body, motion, &shapes)?;
        let _phase = NativePhase::begin(actor)?;
        actor.move_by(delta);
        Some(delta)
    }
}

// A native movement failure or unwind must not strand a registered actor
// with unrestricted collision disabled. Restore its actual preimage, not
// a guessed false flag, even when an outside native state had set it.
struct NativePhase<'a> {
    actor: Entity<'a>,
    physics: mobs::MobPhysics,
    before: bool,
}

impl<'a> NativePhase<'a> {
    fn begin(actor: Entity<'a>) -> Option<Self> {
        let physics = mobs::require_physics().ok()?;
        let before = actor.flags() & ENTITY_NO_PHYSICS != 0;
        if !physics.set_no_physics(actor, true) {
            return None;
        }
        Some(Self {
            actor,
            physics,
            before,
        })
    }
}

impl Drop for NativePhase<'_> {
    fn drop(&mut self) {
        self.physics.set_no_physics(self.actor, self.before);
    }
}

#[derive(Clone, Copy)]
struct Visit {
    cost: f64,
    parent: Option<Pos>,
}
#[derive(Clone, Copy)]
struct Search {
    pos: Pos,
    cost: f64,
    estimate: f64,
    order: usize,
}

impl PartialEq for Search {
    fn eq(&self, other: &Self) -> bool {
        self.order == other.order
    }
}
impl Eq for Search {}
impl PartialOrd for Search {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Search {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .estimate
            .total_cmp(&self.estimate)
            .then_with(|| other.order.cmp(&self.order))
    }
}

fn chain(visited: &HashMap<Pos, Visit>, start: Pos, mut at: Pos) -> VecDeque<Pos> {
    let mut path = VecDeque::from([at]);
    while at != start {
        let Some(previous) = visited.get(&at).and_then(|visit| visit.parent) else {
            break;
        };
        at = previous;
        path.push_front(at);
    }
    path
}

pub(crate) fn squared(a: Pos, b: Pos) -> f64 {
    (f64::from(a.x) - f64::from(b.x)).powi(2)
        + (f64::from(a.y) - f64::from(b.y)).powi(2)
        + (f64::from(a.z) - f64::from(b.z)).powi(2)
}
fn length(a: Pos, b: Pos) -> f64 {
    squared(a, b).sqrt()
}

fn translate_body(body: &mut EntityBody, delta: [f64; 3]) {
    for (i, offset) in delta.into_iter().enumerate() {
        body.min[i] += offset;
        body.max[i] += offset;
    }
}

fn overlaps(a: EntityBody, b: CollisionBox, axis: usize) -> bool {
    a.max[axis] > b.min[axis] + EPSILON && a.min[axis] < b.max[axis] - EPSILON
}

fn clip_motion(mut body: EntityBody, delta: [f64; 3], shapes: &[CollisionBox]) -> Option<[f64; 3]> {
    // An externally introduced protected overlap is not proof that we may
    // phase farther inside. Leave that exceptional recovery to native motion.
    if shapes.iter().any(|&b| (0..3).all(|i| overlaps(body, b, i))) {
        return None;
    }
    let (first, second) = if delta[0].abs() < delta[2].abs() {
        (2, 0)
    } else {
        (0, 2)
    };
    let mut admitted = [0.; 3];
    for axis in [1, first, second] {
        let mut movement = delta[axis];
        for &b in shapes {
            if (0..3).filter(|&i| i != axis).any(|i| !overlaps(body, b, i)) {
                continue;
            }
            if movement > 0. && body.max[axis] <= b.min[axis] + EPSILON {
                movement = movement.min((b.min[axis] - body.max[axis]).max(0.));
            } else if movement < 0. && body.min[axis] >= b.max[axis] - EPSILON {
                movement = movement.max((b.max[axis] - body.min[axis]).min(0.));
            }
        }
        body.min[axis] += movement;
        body.max[axis] += movement;
        admitted[axis] = movement;
    }
    Some(admitted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thin_protected_shape_still_blocks_and_allows_sliding() {
        let actor = EntityBody {
            min: [0.; 3],
            max: [0.8; 3],
            ..Default::default()
        };
        let barrier = CollisionBox {
            min: [1., 0., -2.],
            max: [1.1, 2., 5.],
        };
        let actual = clip_motion(actor, [2., 0., 1.5], &[barrier]).unwrap();
        assert!((actual[0] - 0.2).abs() < 1.0e-6);
        assert_eq!(actual[2], 1.5);
    }

    #[test]
    fn existing_protected_overlap_is_not_an_authorized_emergence_path() {
        let actor = EntityBody {
            min: [0.; 3],
            max: [0.8; 3],
            ..Default::default()
        };
        let occupied = CollisionBox {
            min: [0.5; 3],
            max: [1.; 3],
        };
        assert!(clip_motion(actor, [2., 0., 0.], &[occupied]).is_none());
    }
}
