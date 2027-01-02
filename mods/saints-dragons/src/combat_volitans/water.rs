//! VolitansWaterCombatMovement (0.9.88). Course decisions are transient.
use super::{aim, distance, learning, motion, unit, wet};
use crate::{
    ENTITIES, MOB_AI, MOBS,
    ai::random,
    flight::{add, cell, length_squared, offset},
};
use moddedmc_api::{
    Pos,
    content::{UNLOADED_STATE, World},
    entities::{ENTITY_PLAYER, Entity, EntityView},
};

type Point = [f64; 3];

mod entry;
pub(crate) use entry::Entry;

#[derive(Default)]
pub(super) struct Course {
    opponent: Option<([u8; 16], i32)>,
    destination: Option<Point>,
    observed_center: Option<Point>,
    next_decision: u64,
    committed_until: u64,
    melee_until: u64,
    separate_until: u64,
    was_melee: bool,
    was_breath: bool,
    side: f64,
    blocked: bool,
    shore: Option<ShoreExit>,
}

struct ShoreExit {
    target: i32,
    origin: Point,
    direction: Point,
    started: u64,
    stable: u8,
    reached_dry: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Anchor {
    pub(crate) id: i32,
    pub(crate) position: Point,
    pub(crate) center: Point,
    pub(crate) width: f64,
    pub(crate) wet: bool,
}

pub(crate) fn anchor(world: World<'_>, id: i32) -> Option<Anchor> {
    let entities = ENTITIES.get()?;
    let mut current = id;
    // DragonTargetingHelper.movementAnchor follows a player's root vehicle.
    if entities.with_entity(world, id, |e| {
        e.view().is_some_and(|v| v.kind & ENTITY_PLAYER != 0)
    })? {
        for _ in 0..32 {
            let Some(vehicle) = entities
                .with_entity(world, current, |e| e.vehicle())
                .flatten()
            else {
                break;
            };
            if vehicle == current {
                break;
            }
            current = vehicle;
        }
    }
    entities
        .with_entity(world, current, |e| {
            let body = e.body()?;
            let view = e.view()?;
            Some(Anchor {
                id: current,
                position: view.position,
                center: std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5),
                width: body.max[0] - body.min[0],
                wet: e.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0
                    || wet(world, view.position),
            })
        })
        .flatten()
}

impl Course {
    pub(super) fn tick_shore_exit(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        target: Option<i32>,
        now: u64,
    ) -> bool {
        let Some(shore) = self.shore.as_mut() else {
            return false;
        };
        if target != Some(shore.target)
            || anchor(world, shore.target).is_none_or(|a| a.wet)
            || now.saturating_sub(shore.started) >= 80
        {
            self.shore = None;
            return false;
        }
        let Some(body) = mob.body() else {
            self.shore = None;
            return false;
        };
        let width = body.max[0] - body.min[0];
        let height = body.max[1] - body.min[1];
        let in_water = wet(world, view.position);
        shore.reached_dry |= !in_water;
        let progress: f64 = offset(view.position, shore.origin)
            .iter()
            .zip(shore.direction)
            .map(|(a, b)| a * b)
            .sum();
        if !in_water && view.on_ground && progress >= (width * 0.85).max(2.5) {
            shore.stable += 1;
            if shore.stable >= 8 {
                self.shore = None;
                return false;
            }
        } else {
            shore.stable = 0;
        }
        let scale = width.max(height);
        let minimum = (0.12 + scale * 0.018).clamp(0.16, 0.26);
        let forward: f64 = view
            .motion
            .iter()
            .zip(shore.direction)
            .map(|(a, b)| a * b)
            .sum();
        let mut velocity = add(
            view.motion,
            shore.direction.map(|v| v * (minimum - forward).max(0.0)),
        );
        if in_water {
            let lift = if shore.reached_dry {
                0.04
            } else {
                (0.10 + scale * 0.025).clamp(0.14, 0.36)
            };
            velocity[1] = velocity[1].max(lift);
        } else if !mob.can_move_by([velocity[0], 0.0, velocity[2]]) {
            velocity[1] = velocity[1].max(0.12);
        }
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        motion(mob, velocity);
        true
    }

    pub(super) fn swim(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        target: i32,
        dest: Point,
        now: u64,
    ) {
        let a = anchor(world, target);
        let speed = if self.was_breath { 0.16 } else { 0.28 }
            * 1.42
            * if a.is_some_and(|a| distance(a.center, view.position) > 15.0) {
                1.5
            } else {
                1.0
            };
        self.blocked = !swim(world, mob, view, dest, speed);
        if !self.blocked {
            return;
        }
        let Some(a) = a.filter(|a| !a.wet) else {
            return;
        };
        let Some(body) = mob.body() else { return };
        let mut direction = offset(a.center, view.position);
        direction[1] = 0.0;
        if length_squared(direction) < 1e-4 {
            return;
        }
        let direction = unit(direction);
        let width = body.max[0] - body.min[0];
        let height = body.max[1] - body.min[1];
        if !dry_shore(world, view.position, direction, width, height) {
            return;
        }
        self.shore = Some(ShoreExit {
            target,
            origin: view.position,
            direction,
            started: now,
            stable: 0,
            reached_dry: false,
        });
        self.tick_shore_exit(world, mob, view, Some(target), now);
    }

    pub(super) fn hold_melee(&mut self) {
        self.was_melee = true;
    }

    pub(super) fn begin_breath(&mut self) {
        self.was_breath = true;
    }

    pub(super) fn making_space(&self, now: u64, prey: bool) -> bool {
        !prey && now < self.separate_until
    }

    fn after_ability(&mut self, now: u64, breath: bool) {
        if self.was_melee || (self.was_breath && !breath) {
            self.destination = None;
            self.next_decision = 0;
            self.melee_until = now + 40;
            if self.was_melee {
                self.separate_until = now + 30;
            }
        }
        self.was_melee = false;
        self.was_breath = breath;
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn destination(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        target: i32,
        visible: bool,
        prey: bool,
        breath: bool,
        ranged_ready: bool,
        spacing: f64,
        now: u64,
    ) -> Point {
        let Some(a) = anchor(world, target) else {
            return view.position;
        };
        let Some(uuid) = ENTITIES
            .get()
            .and_then(|e| e.with_entity(world, target, |t| MOBS.get()?.uuid(t)))
            .flatten()
        else {
            return view.position;
        };
        if self.opponent != Some((uuid, a.id)) {
            *self = Self {
                opponent: Some((uuid, a.id)),
                side: if random(2) == 0 { -1.0 } else { 1.0 },
                melee_until: now + 24,
                ..Self::default()
            };
        }
        if !visible {
            return self
                .destination
                .or(self.observed_center)
                .unwrap_or(view.position);
        }
        if self
            .observed_center
            .is_some_and(|old| distance(old, a.center) > 32.0)
        {
            self.destination = None;
        }
        self.observed_center = Some(a.center);
        if !a.wet {
            self.destination = None;
            return a.center;
        }
        self.after_ability(now, breath);
        if let Some(dest) = self.destination {
            if now < self.next_decision {
                return dest;
            }
            // The SDK has no async swim path-end or horizontal-collision signal.
            if now < self.committed_until && distance(view.position, dest) >= 4.0 && !self.blocked {
                return dest;
            }
        }
        self.next_decision = now + 20;
        self.committed_until = now + 40 + random(21);
        // The learning sample currently observes the rider; preserve the vehicle's center.
        let center = if a.id == target {
            learning::predict(mob, 4.0, 4.0).unwrap_or(a.center)
        } else {
            a.center
        };
        let Some(body) = mob.body() else {
            return center;
        };
        let own_center = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
        let height = body.max[1] - body.min[1];
        let radii = (body.max[0] - body.min[0] + a.width) * 0.5;
        let mut away = offset(own_center, center);
        away[1] = 0.0;
        if length_squared(away) < 1e-6 {
            let yaw = f64::from(view.yaw).to_radians();
            away = [-yaw.sin(), 0.0, yaw.cos()];
        } else {
            away = unit(away);
        }
        let gap = (distance(own_center, center) - radii).max(0.0);
        let ranged = breath || ranged_ready;
        let melee = prey || (!ranged && now >= self.melee_until);
        if random(100) < 25 {
            self.side = -self.side;
        }
        let desired = radii + if melee { 2.5 } else { 10.0 + spacing * 0.5 };
        let sweep = if gap > 30.0 {
            15.0
        } else if ranged {
            75.0
        } else {
            45.0
        };
        let sweep = (sweep * self.side).to_radians();
        let mut preferred = None;
        let mut best = None;
        let mouth = offset(aim(mob, view), view.position);
        let range = firing_range();
        let min_y = world.min_y();
        for attempt in 0..6 {
            let vertical = if attempt < 2 {
                (random(10_000) as f64 / 10_000.0 - 0.5) * 4.0
            } else if attempt < 4 {
                -height.min(3.0)
            } else {
                0.0
            };
            let candidate = candidate(center, away, desired, sweep, height, vertical, attempt);
            let preferred = *preferred.get_or_insert(candidate);
            if !can_occupy(world, mob, candidate, view.position, body.min, body.max) {
                continue;
            }
            let origin = add(candidate, mouth);
            let Some(bonus) = sight_bonus(
                origin,
                center,
                range,
                min_y,
                |columns, states| world.read(columns, states),
                || world.clip_colliders(origin, center).map(|trace| trace.hit),
            ) else {
                continue;
            };
            let dir = offset(center, origin);
            let yaw = (-dir[0]).atan2(dir[2]).to_degrees();
            let turn = ((yaw - f64::from(view.body_yaw) + 180.0).rem_euclid(360.0) - 180.0).abs();
            let score = bonus
                - distance(candidate, preferred) * 0.8
                - distance(view.position, candidate) * 0.15
                - turn * 0.025;
            // shortcut: DragonCombatDecisionSupport position failure penalties are not exposed.
            if best.is_none_or(|(_, old, _)| score > old) {
                best = Some((candidate, score, attempt));
            }
        }
        let dest = if let Some((dest, _, attempt)) = best {
            if attempt % 2 != 0 {
                self.side = -self.side;
            }
            if melee {
                self.melee_until = now + 50;
            }
            dest
        } else {
            self.committed_until = self.next_decision;
            add(center, [0.0, -height * 0.5, 0.0])
        };
        self.destination = Some(dest);
        dest
    }
}

fn firing_range() -> f64 {
    // 0.9.88 VolitansBreathCombatComponent.FIRING_RANGE and VolitansBreathMotion.RANGE.
    let full_range = 1.6 * (1.0 - 0.997_f64.powi(27)) / (1.0 - 0.997);
    full_range * 0.9
}

/// DragonCombatPositioning.score rejects unloaded bounds, not just an
/// unloaded ray. A known obstruction remains a valid, lower-ranked course.
fn sight_bonus(
    origin: Point,
    focus: Point,
    range: f64,
    min_y: Option<i32>,
    read: impl FnOnce(&[Pos], &mut [u32]) -> bool,
    collider_hit: impl FnOnce() -> Option<bool>,
) -> Option<f64> {
    let distance_sq = length_squared(offset(focus, origin));
    if !distance_sq.is_finite() || distance_sq > range * range {
        return None;
    }
    // clip_colliders alone treats missing blocks as air. Check one column
    // per chunk first, at a valid Y even when the sight origin is out of bounds.
    // The released range is below 38 blocks: at most four chunks per axis.
    let y = min_y?;
    let (a, b) = (cell(origin), cell(focus));
    let mut columns = [Pos::default(); 16];
    let mut count = 0;
    for x in a.x.min(b.x) >> 4..=a.x.max(b.x) >> 4 {
        for z in a.z.min(b.z) >> 4..=a.z.max(b.z) >> 4 {
            *columns.get_mut(count)? = Pos {
                x: x << 4,
                y,
                z: z << 4,
            };
            count += 1;
        }
    }
    let mut states = [UNLOADED_STATE; 16];
    if !read(&columns[..count], &mut states[..count]) || states[..count].contains(&UNLOADED_STATE) {
        return None;
    }
    Some(if collider_hit()? { 0.0 } else { 30.0 })
}

fn candidate(
    center: Point,
    away: Point,
    desired: f64,
    sweep: f64,
    height: f64,
    vertical: f64,
    attempt: usize,
) -> Point {
    let turn = if attempt.is_multiple_of(2) {
        sweep
    } else {
        -sweep
    };
    let scale = desired * if attempt < 4 { 1.0 } else { 0.65 };
    add(
        center,
        [
            (away[0] * turn.cos() - away[2] * turn.sin()) * scale,
            vertical - height * 0.5,
            (away[0] * turn.sin() + away[2] * turn.cos()) * scale,
        ],
    )
}

fn can_occupy(
    world: World<'_>,
    mob: Entity<'_>,
    at: Point,
    from: Point,
    min: Point,
    max: Point,
) -> bool {
    let shift = offset(at, from);
    let (min, max) = (add(min, shift), add(max, shift));
    for x in [min[0] + 0.05, max[0] - 0.05] {
        for y in [min[1] + 0.05, max[1] - 0.05] {
            for z in [min[2] + 0.05, max[2] - 0.05] {
                if !wet(world, [x, y, z]) {
                    return false;
                }
            }
        }
    }
    mob.collision_box_clear(at, min, max)
        .unwrap_or_else(|| clear_bounds(world, min, max))
}

fn clear_bounds(world: World<'_>, min: Point, max: Point) -> bool {
    // shortcut: block AABB clearance, upgrade when native entity/border collision is available.
    let lo = cell(min);
    let hi = cell(max);
    for x in lo.x..=hi.x {
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                let pos = moddedmc_api::Pos { x, y, z };
                let origin = [f64::from(x), f64::from(y), f64::from(z)];
                if world.collision_shape(pos).is_none_or(|shapes| {
                    shapes.iter().any(|s| {
                        (0..3)
                            .all(|i| min[i] < origin[i] + s.max[i] && max[i] > origin[i] + s.min[i])
                    })
                }) {
                    return false;
                }
            }
        }
    }
    true
}

fn dry_shore(world: World<'_>, position: Point, direction: Point, width: f64, height: f64) -> bool {
    let half = width * 0.5;
    let front = half * (direction[0].abs() + direction[2].abs());
    let lateral = [-direction[2], 0.0, direction[0]];
    let reach = (half * 0.65).clamp(0.75, 2.0);
    for i in 0..3 {
        for j in -1..=1 {
            let sample = add(
                add(
                    position,
                    direction.map(|v| v * (front + 0.3 + f64::from(i) * 0.5)),
                ),
                lateral.map(|v| v * reach * f64::from(j)),
            );
            for dy in [0, 1, -1, 2, -2, 3, -3] {
                let feet = add(sample, [0.0, f64::from(dy), 0.0]).map(f64::floor);
                let floor = cell(add(feet, [0.0, -1.0, 0.0]));
                if world.collision_shape(floor).is_none_or(|s| s.is_empty()) {
                    continue;
                }
                if (0..(height.ceil() as i32).max(2)).all(|y| {
                    let p = add(feet, [0.0, f64::from(y), 0.0]);
                    world.fluid_id(cell(p)).as_deref() == Some("minecraft:empty")
                        && world.collision_shape(cell(p)).is_some_and(|s| s.is_empty())
                }) {
                    return true;
                }
            }
        }
    }
    false
}

fn swim(world: World<'_>, mob: Entity<'_>, view: EntityView, dest: Point, speed: f64) -> bool {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    let next = crate::flight_route::swim_waypoint(world, mob, view.position, dest);
    let delta = offset(next, view.position);
    if length_squared(delta) < 0.25 {
        motion(mob, [0.0; 3]);
        return false;
    }
    let step = unit(delta).map(|x| x * speed.min(length_squared(delta).sqrt()));
    if mob.can_move_by(step) {
        motion(mob, step);
        return true;
    }
    crate::flight_route::blocked(mob.id());
    motion(mob, [0.0; 3]);
    false
}

#[cfg(test)]
mod tests {
    use super::{Pos, firing_range, sight_bonus};

    fn loaded(_: &[Pos], states: &mut [u32]) -> bool {
        states.fill(0);
        true
    }

    #[test]
    fn an_unloaded_off_ray_chunk_rejects_both_diagonal_directions() {
        let a = [-0.25, 2.0, -0.25];
        let b = [16.0, 2.0, 16.0];
        for (from, to) in [(a, b), (b, a)] {
            let result = sight_bonus(
                from,
                to,
                firing_range(),
                Some(-64),
                |chunks, states| {
                    assert_eq!(chunks.len(), 9);
                    for (chunk, state) in chunks.iter().zip(states) {
                        assert_eq!(chunk.y, -64);
                        if (chunk.x, chunk.z) != (-16, 16) {
                            *state = 0;
                        }
                    }
                    true
                },
                || panic!("must reject before tracing"),
            );
            assert_eq!(result, None);
        }
    }

    #[test]
    fn a_known_collider_loses_the_bonus_but_missing_evidence_rejects() {
        let range = firing_range();
        assert!((37.4..37.401).contains(&range));
        let a = [0.0; 3];
        let b = [range, 0.0, 0.0];
        let score = |hit| sight_bonus(a, b, range, Some(0), loaded, || hit);
        assert_eq!(score(Some(false)), Some(30.0));
        assert_eq!(score(Some(true)), Some(0.0));
        assert_eq!(score(None), None);
        assert_eq!(
            sight_bonus(a, b, range, None, |_, _| panic!(), || panic!()),
            None
        );
        assert_eq!(
            sight_bonus(a, b, range, Some(0), |_, _| false, || panic!()),
            None
        );
        for to in [[range + 0.001, 0.0, 0.0], [0.0, f64::NAN, 0.0]] {
            assert_eq!(
                sight_bonus(a, to, range, Some(0), |_, _| panic!(), || panic!()),
                None
            );
        }
    }
}
