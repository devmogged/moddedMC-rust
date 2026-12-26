//! Create 6.0.10's ContraptionCollider and ContinuousOBBCollider.

use moddedmc_api::{
    Pos,
    abi::{ENTITY_IS_PLAYER, ENTITY_NO_PHYSICS, ENTITY_PASSENGER},
    content::{CollisionBox, World},
    entities::{
        ENTITY_ALIVE, ENTITY_HANGING, ENTITY_ITEM, ENTITY_LIVING, ENTITY_PLAYER,
        ENTITY_PUSH_IGNORED, EntityChange, SET_MOTION, SET_ON_GROUND,
    },
};
use serde::{Deserialize, Serialize};

use crate::{ENTITIES, contraption::Blocks, seat};

const ENTITY_BOUNDS_EPSILON: f64 = 1.0e-7;
const SEPARATION_EPSILON: f64 = 1.0e-4;
const HORIZONTAL_EPSILON: f64 = 1.0 / 128.0;
const UNIT_AXES: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn dot(left: [f64; 3], right: [f64; 3]) -> f64 {
    left.into_iter().zip(right).map(|(a, b)| a * b).sum()
}

#[derive(Clone, Copy, Debug)]
struct AxisTurn {
    axis: usize,
    sin: f64,
    cos: f64,
}

impl AxisTurn {
    const IDENTITY: Self = Self {
        axis: 1,
        sin: 0.0,
        cos: 1.0,
    };

    fn new(axis: u8, degrees: f32) -> Self {
        let (sin, cos) = f64::from(degrees).to_radians().sin_cos();
        Self {
            axis: usize::from(axis),
            sin,
            cos,
        }
    }

    fn inverse(self) -> Self {
        Self {
            sin: -self.sin,
            ..self
        }
    }

    fn transform(self, mut position: [f64; 3]) -> [f64; 3] {
        let u = (self.axis + 1) % 3;
        let v = (self.axis + 2) % 3;
        let (first, second) = (position[u], position[v]);
        position[u] = first * self.cos - second * self.sin;
        position[v] = first * self.sin + second * self.cos;
        position
    }
}

/// Keep the common single-axis bearing/cart path; only an inclined carriage
/// composes a local pitch and a world heading. The inverse reverses both turns.
#[derive(Clone, Copy, Debug)]
enum Rotation {
    Single(AxisTurn),
    Pair(AxisTurn, AxisTurn),
}

impl Rotation {
    const IDENTITY: Self = Self::Single(AxisTurn::IDENTITY);

    fn new(axis: u8, angle: f32) -> Self {
        Self::Single(AxisTurn::new(axis, angle))
    }

    fn before_yaw(axis: u8, angle: f32, yaw: f32) -> Self {
        if angle == 0.0 {
            return Self::new(1, yaw);
        }
        if yaw == 0.0 {
            return Self::new(axis, angle);
        }
        Self::Pair(AxisTurn::new(axis, angle), AxisTurn::new(1, yaw))
    }

    fn inverse(self) -> Self {
        match self {
            Self::Single(a) => Self::Single(a.inverse()),
            Self::Pair(a, b) => Self::Pair(b.inverse(), a.inverse()),
        }
    }

    fn transform(self, point: [f64; 3]) -> [f64; 3] {
        match self {
            Self::Single(a) => a.transform(point),
            Self::Pair(a, b) => b.transform(a.transform(point)),
        }
    }

    fn identity(self) -> bool {
        matches!(self, Self::Single(turn) if turn.sin == 0.0 && turn.cos == 1.0)
    }

    fn project_extents(self, extents: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| {
            dot(
                self.inverse().transform(UNIT_AXES[i]).map(f64::abs),
                extents,
            )
        })
    }

    fn vertical(self) -> bool {
        match self {
            Self::Single(a) => a.axis != 1 && (a.sin != 0.0 || a.cos != 1.0),
            Self::Pair(_, _) => true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Frame {
    origin: [f64; 3],
    rotation: Rotation,
}

impl Frame {
    fn new(anchor: Pos, offset: [f64; 3], rotation: Rotation) -> Self {
        let origin = [anchor.x, anchor.y, anchor.z];
        Self {
            origin: std::array::from_fn(|i| f64::from(origin[i]) + offset[i]),
            rotation,
        }
    }

    pub fn translated(anchor: Pos, offset: [f64; 3]) -> Self {
        Self::new(anchor, offset, Rotation::IDENTITY)
    }

    pub fn rotating(anchor: Pos, axis: u8, angle: f32) -> Self {
        Self::new(anchor, [0.0; 3], Rotation::new(axis, angle))
    }

    pub(crate) fn inclined(anchor: Pos, axis: u8, pitch: f32, yaw: f32) -> Self {
        Self::new(anchor, [0.0; 3], Rotation::before_yaw(axis, pitch, yaw))
    }

    pub fn with_offset(mut self, offset: [f64; 3]) -> Self {
        for (origin, shift) in self.origin.iter_mut().zip(offset) {
            *origin += shift;
        }
        self
    }

    pub fn to_local(self, point: [f64; 3]) -> [f64; 3] {
        let from_pivot = std::array::from_fn(|i| point[i] - self.origin[i] - 0.5);
        self.rotation
            .inverse()
            .transform(from_pivot)
            .map(|n| n + 0.5)
    }

    pub fn to_world(self, point: [f64; 3]) -> [f64; 3] {
        let from_pivot = self.rotation.transform(point.map(|n| n - 0.5));
        std::array::from_fn(|i| from_pivot[i] + self.origin[i] + 0.5)
    }

    pub(crate) fn to_world_direction(self, direction: [f64; 3]) -> [f64; 3] {
        self.rotation.transform(direction)
    }

    fn bounds(self, collider: Collider) -> Collider {
        Collider::from_center(
            self.to_world(collider.center()),
            self.rotation.project_extents(collider.extents()),
        )
    }

    pub(crate) fn displacement_to(self, after: Self) -> [f64; 3] {
        std::array::from_fn(|i| after.origin[i] - self.origin[i])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct Collider {
    min: [f64; 3],
    max: [f64; 3],
}

impl Collider {
    pub const BLOCK: Self = Self {
        min: [0.0; 3],
        max: [1.0; 3],
    };

    pub const fn from_shape(shape: CollisionBox) -> Self {
        Self {
            min: shape.min,
            max: shape.max,
        }
    }

    fn from_center(center: [f64; 3], extent: [f64; 3]) -> Self {
        Self {
            min: std::array::from_fn(|i| center[i] - extent[i]),
            max: std::array::from_fn(|i| center[i] + extent[i]),
        }
    }

    pub fn translate(self, delta: [f64; 3]) -> Self {
        Self {
            min: std::array::from_fn(|i| self.min[i] + delta[i]),
            max: std::array::from_fn(|i| self.max[i] + delta[i]),
        }
    }

    pub fn clip(self, from: [f64; 3], to: [f64; 3]) -> Option<f64> {
        let (mut entry, mut exit) = (0.0f64, 1.0f64);
        for i in 0..3 {
            let delta = to[i] - from[i];
            if delta == 0.0 {
                if from[i] < self.min[i] || from[i] > self.max[i] {
                    return None;
                }
                continue;
            }
            let a = (self.min[i] - from[i]) / delta;
            let b = (self.max[i] - from[i]) / delta;
            entry = entry.max(a.min(b));
            exit = exit.min(a.max(b));
            if entry > exit {
                return None;
            }
        }
        Some(entry)
    }

    fn center(self) -> [f64; 3] {
        std::array::from_fn(|i| (self.min[i] + self.max[i]) * 0.5)
    }

    fn extents(self) -> [f64; 3] {
        std::array::from_fn(|i| (self.max[i] - self.min[i]) * 0.5)
    }

    fn inflate(self, by: f64) -> Self {
        Self {
            min: self.min.map(|n| n - by),
            max: self.max.map(|n| n + by),
        }
    }

    fn union(self, other: Self) -> Self {
        Self {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ContinuousSeparationManifold {
    entry: f64,
    exit: f64,
    discrete: bool,
    separation: f64,
    axis: [f64; 3],
    step_axis: [f64; 3],
    step: f64,
}

impl ContinuousSeparationManifold {
    fn new(step_axis: [f64; 3]) -> Self {
        Self {
            entry: -1.0,
            exit: f64::MAX,
            discrete: true,
            separation: f64::MAX,
            axis: step_axis,
            step_axis,
            step: f64::MAX,
        }
    }
    fn separate(
        &mut self,
        axis: [f64; 3],
        relative_center: f64,
        extents: f64,
        motion: f64,
    ) -> bool {
        let diff = relative_center.abs() - extents;
        if diff > 0.0 {
            if motion.signum() == relative_center.signum() || diff > motion.abs() {
                return true;
            }
            self.discrete = false;
            self.entry = self.entry.max(diff / motion.abs());
            self.exit = self.exit.min((diff + extents) / motion.abs());
        } else {
            let alignment = dot(self.step_axis, axis);
            if alignment != 0.0 {
                let step = (extents - relative_center * alignment.signum()) / alignment.abs();
                if step != 0.0 || alignment.abs() == 1.0 {
                    self.step = step.min(self.step);
                }
            }
        }
        if relative_center != 0.0 && -diff <= self.separation.abs() {
            self.axis = axis;
            self.separation = diff.abs().copysign(relative_center);
        }
        false
    }

    fn time_of_impact(self) -> f64 {
        if self.entry <= self.exit {
            self.entry
        } else {
            -1.0
        }
    }
}

fn with_signed_epsilon(separation: f64) -> f64 {
    if separation == 0.0 {
        0.0
    } else {
        separation + SEPARATION_EPSILON.copysign(separation)
    }
}

#[derive(Clone, Copy, Debug)]
struct CollisionResponse {
    displacement: [f64; 3],
    time: f64,
    surface: bool,
}

fn collide_many(
    entity: Collider,
    rotation: Rotation,
    colliders: &[Collider],
    motion: [f64; 3],
    max_step: f64,
) -> CollisionResponse {
    let center = entity.center();
    let extent = entity.extents();
    let entity_axes = UNIT_AXES.map(|axis| rotation.transform(axis));
    let entity_extent_in_local = rotation.project_extents(extent);
    let local_query_extent: [f64; 3] = std::array::from_fn(|i| {
        extent[i]
            * rotation
                .inverse()
                .transform(UNIT_AXES[i])
                .map(f64::abs)
                .iter()
                .sum::<f64>()
            + 0.5
    });
    let entity_motion = rotation.inverse().transform(motion);
    let mut response = CollisionResponse {
        displacement: [0.0; 3],
        time: 1.0,
        surface: false,
    };
    for vertical in [false, true] {
        if !vertical && rotation.vertical() {
            continue;
        }
        for collider in colliders {
            let block_center = collider.center();
            let block_extent = collider.extents();
            if (0..3).any(|i| {
                (center[i] + motion[i] - block_center[i]).abs()
                    > block_extent[i] + local_query_extent[i]
            }) {
                continue;
            }
            let mut manifold = ContinuousSeparationManifold::new(entity_axes[1]);
            let relative_center =
                std::array::from_fn(|i| center[i] + response.displacement[i] - block_center[i]);
            if (0..3).any(|i| {
                manifold.separate(
                    UNIT_AXES[i],
                    relative_center[i],
                    entity_extent_in_local[i] + block_extent[i],
                    motion[i],
                )
            }) {
                continue;
            }
            let relative_entity = rotation.inverse().transform(relative_center);
            let block_extent_in_entity = rotation.inverse().project_extents(block_extent);
            if (0..3).any(|i| {
                manifold.separate(
                    entity_axes[i],
                    relative_entity[i],
                    extent[i] + block_extent_in_entity[i],
                    entity_motion[i],
                )
            }) {
                continue;
            }
            response.surface |= vertical;
            let time = manifold.time_of_impact();
            if time > 0.0 && time < 1.0 {
                response.time = response.time.min(time);
            } else if manifold.discrete {
                let (axis, separation) = if manifold.step <= max_step {
                    (manifold.step_axis, manifold.step)
                } else {
                    (manifold.axis, manifold.separation)
                };
                if separation < f64::MAX {
                    for (displacement, axis) in response.displacement.iter_mut().zip(axis) {
                        *displacement += axis * with_signed_epsilon(separation);
                    }
                }
            }
        }
        if vertical || (response.displacement[1] == 0.0 && response.time == 1.0) {
            break;
        }
        response.displacement[0] *= 1.0 + HORIZONTAL_EPSILON;
        response.displacement[2] *= 1.0 + HORIZONTAL_EPSILON;
    }
    response
}

fn supported_in_frame(body: Collider, frame: Frame, colliders: &[Collider]) -> bool {
    let [x, y, z] = frame.to_local(body.min);
    let [end_x, _, end_z] = frame.to_local(body.max);
    colliders.iter().any(|shape| {
        let gap = y - shape.max[1];
        (0.0..=SEPARATION_EPSILON + 2.0 * ENTITY_BOUNDS_EPSILON).contains(&gap)
            && x < shape.max[0]
            && end_x > shape.min[0]
            && z < shape.max[2]
            && end_z > shape.min[2]
    })
}

/// Visit grounded living bodies hit during one real carriage step. Reuse the
/// contraption shapes and continuous contact solver, not the rendered model or
/// the broad-phase bounds as a hit test. Position confirmation comes from the
/// host for both players and mobs.
pub(crate) fn grounded_train_contacts(
    world: World<'_>,
    blocks: &Blocks,
    before: Frame,
    after: Frame,
    mut contact: impl FnMut(moddedmc_api::entities::Entity<'_>),
) {
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    let colliders: Vec<_> = blocks.colliders().collect();
    let Some(local) = colliders.iter().copied().reduce(Collider::union) else {
        return;
    };
    let query = before.bounds(local).union(after.bounds(local)).inflate(2.0);
    for id in entities.entities_matching(
        world,
        query.min,
        query.max,
        -1,
        ENTITY_HANGING | ENTITY_NO_PHYSICS | ENTITY_PUSH_IGNORED | ENTITY_PASSENGER,
    ) {
        entities.with_entity(world, id, |entity| {
            let Some(view) = entity.view() else { return };
            if !view.on_ground
                || view.kind & ENTITY_LIVING == 0
                || entity.flags() & ENTITY_ALIVE == 0
            {
                return;
            }
            let Some(body) = entity.body() else { return };
            let body = Collider {
                min: body.min,
                max: body.max,
            };
            let center = body.center();
            let start = before.to_local(center);
            let end = after.to_local(std::array::from_fn(|i| center[i] + view.motion[i]));
            let contact_at = |frame: Frame, center, motion| {
                collide_many(
                    Collider::from_center(center, body.extents()).inflate(ENTITY_BOUNDS_EPSILON),
                    frame.rotation.inverse(),
                    &colliders,
                    motion,
                    0.0,
                )
            };
            let swept = contact_at(before, start, std::array::from_fn(|i| end[i] - start[i]));
            let final_overlap = contact_at(after, end, [0.0; 3]);
            let standing = supported_in_frame(body, before, &colliders);
            let horizontal =
                |displacement: [f64; 3]| displacement[0] != 0.0 || displacement[2] != 0.0;
            if !standing
                && (swept.time < 1.0
                    || horizontal(swept.displacement)
                    || horizontal(final_overlap.displacement))
            {
                contact(entity);
            }
        });
    }
}

pub fn collide_entities(
    world: World<'_>,
    blocks: &mut Blocks,
    anchor: Pos,
    before: [f64; 3],
    after: [f64; 3],
) {
    let before = Frame::translated(anchor, before);
    let after = Frame::translated(anchor, after);
    blocks.tick_bells(world, before, after, None);
    blocks.tick_campfires(world, after);
    collide(world, blocks, before, after);
}

pub(crate) fn collide_elevator(
    world: World<'_>,
    blocks: &mut Blocks,
    anchor: Pos,
    before: [f64; 3],
    after: [f64; 3],
) {
    collide(
        world,
        blocks,
        Frame::translated(anchor, before),
        Frame::translated(anchor, after),
    );
}

pub fn collide_rotating(
    world: World<'_>,
    blocks: &mut Blocks,
    anchor: Pos,
    axis: u8,
    before: f32,
    after: f32,
) {
    let before = Frame::rotating(anchor, axis, before);
    let after = Frame::rotating(anchor, axis, after);
    blocks.tick_bells(world, before, after, None);
    blocks.tick_campfires(world, after);
    collide(world, blocks, before, after);
}

fn collide(world: World<'_>, blocks: &mut Blocks, before: Frame, after: Frame) {
    blocks.harvest(world, before, after);
    blocks.tick_dispensing(world, before, after);
    for local in blocks.seats() {
        let point = seat::position(local);
        seat::move_carrier(world, before.to_world(point), after.to_world(point));
    }
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    let movement = std::array::from_fn::<_, 3, _>(|i| after.origin[i] - before.origin[i]);
    let rotation = after.rotation.inverse();
    let colliders: Vec<_> = blocks.colliders().collect();
    if colliders.is_empty() {
        return;
    }
    let mut bounds = Collider {
        min: [f64::MAX; 3],
        max: [f64::MIN; 3],
    };
    for collider in &colliders {
        for i in 0..3 {
            bounds.min[i] = bounds.min[i].min(collider.min[i]);
            bounds.max[i] = bounds.max[i].max(collider.max[i]);
        }
    }
    let mut query = after.bounds(bounds).inflate(2.0);
    query.max[1] += 32.0;
    let ids = entities.entities_matching(
        world,
        query.min,
        query.max,
        -1,
        ENTITY_HANGING
            | ENTITY_NO_PHYSICS
            | ENTITY_PUSH_IGNORED
            | ENTITY_PASSENGER
            | ENTITY_IS_PLAYER,
    );
    for id in ids {
        entities.with_entity(world, id, |entity| {
            if entity.flags() & ENTITY_ALIVE == 0 {
                return;
            }
            let (Some(view), Some(body)) = (entity.view(), entity.body()) else {
                return;
            };
            if view.kind & ENTITY_PLAYER != 0 {
                return;
            }
            if view.kind & (ENTITY_ITEM | ENTITY_LIVING) == 0 {
                let kind = entity.type_id();
                // shortcut: keep the non-living filter explicit until the host reports all push reactions.
                if !(kind.ends_with("minecart")
                    || kind.ends_with("_boat")
                    || kind.ends_with("_raft"))
                {
                    return;
                }
            }
            let body = Collider {
                min: body.min,
                max: body.max,
            };
            let oriented_body =
                Collider::from_center(after.to_local(body.center()), body.extents())
                    .inflate(ENTITY_BOUNDS_EPSILON);
            let relative_motion =
                rotation.transform(std::array::from_fn(|i| view.motion[i] - movement[i]));
            let mut response = collide_many(
                oriented_body,
                rotation,
                &colliders,
                relative_motion,
                entity.step_height().unwrap_or(0.0),
            );
            if !response.surface
                && movement != [0.0; 3]
                && movement[1] == 0.0
                && view.motion[1] <= 0.0
                && before.rotation.identity()
            {
                // The separation slop leaves a resting body just above the previous top face.
                response.surface = supported_in_frame(body, before, &colliders);
            }
            let mut motion = view.motion;
            let mut change = EntityChange {
                mask: SET_MOTION,
                ..EntityChange::default()
            };
            if response.time != 1.0 {
                let motion_response = after
                    .rotation
                    .transform(relative_motion.map(|n| n * response.time));
                motion[1] = motion_response[1] + movement[1];
            }
            let displacement = after.rotation.transform(response.displacement);
            if displacement != [0.0; 3] {
                for i in 0..3 {
                    let threshold = if i == 1 { 0.0 } else { HORIZONTAL_EPSILON };
                    if displacement[i].abs() > threshold && motion[i] * displacement[i] < 0.0 {
                        motion[i] = if i == 1 { movement[i] } else { 0.0 };
                    }
                }
                entity.move_by(displacement);
            }
            if response.surface {
                entity.reset_fall_distance();
                change.mask |= SET_ON_GROUND;
                change.on_ground = true;
                if view.kind & ENTITY_ITEM != 0 {
                    motion[0] *= 0.5;
                    motion[2] *= 0.5;
                }
                let current = entity.view().map_or(view.position, |view| view.position);
                let contact = after.to_world(before.to_local(current));
                entity.move_by([contact[0] - current[0], 0.0, contact[2] - current[2]]);
            }
            if response.surface || response.displacement != [0.0; 3] || response.time != 1.0 {
                change.motion = motion;
                entity.change(&change);
            }
        });
    }
}
