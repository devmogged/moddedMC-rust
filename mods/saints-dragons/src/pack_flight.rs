//! CindervanePackFlightCoordinator and local flight steering (0.9.88).
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    content::World,
    entities::{
        ENTITY_ALIVE, Entity, EntityBody, EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW,
        SET_MOTION, SET_YAW,
    },
    tick_count,
};

use crate::{
    CINDERVANE, ENTITIES, MOBS,
    flight::{self, add, length_squared, offset},
};

const UPDATE: u64 = 4;
const SLOT_LEASE: u64 = 100;
const SLOT_CLEANUP: u64 = 20;
// The current Rust autonomous controller uses raw blocks/tick rather than Java's
// flight attribute multiplier. Scale its 1.25 cruise speed to the same basis.
const SPEED: f64 = 1.0;

#[derive(Clone, Copy)]
pub struct Leader {
    pub id: i32,
    pub view: EntityView,
    pub height: f64,
    pub airborne: bool,
}

#[derive(Clone, Copy)]
struct Slot {
    index: usize,
    catch_up: bool,
    velocity: [f64; 3],
    updated: u64,
}

#[derive(Default)]
struct Formation {
    heading: f64,
    velocity: [f64; 3],
    moving: bool,
    updated: Option<u64>,
    slots: HashMap<[u8; 16], Slot>,
    next_cleanup: u64,
}

#[derive(Default)]
struct State {
    formations: HashMap<i32, Formation>,
    active: HashMap<i32, bool>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(&mut STATE.lock().unwrap_or_else(PoisonError::into_inner))
}

pub fn landing(id: i32) -> Option<bool> {
    with(|state| state.active.get(&id).copied())
}

pub fn stop(id: i32) {
    crate::flight_route::forget(id);
    crate::landing::forget(id);
    with(|state| {
        state.active.remove(&id);
    });
}

pub fn forget(id: i32) {
    with(|state| {
        state.active.remove(&id);
        state.formations.remove(&id);
    });
}

fn scale(v: [f64; 3], s: f64) -> [f64; 3] {
    v.map(|c| c * s)
}

fn length(v: [f64; 3]) -> f64 {
    length_squared(v).sqrt()
}

fn limit(v: [f64; 3], max: f64) -> [f64; 3] {
    let len = length(v);
    if len > max { scale(v, max / len) } else { v }
}

fn wrap(degrees: f64) -> f64 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

/// CindervanePackFlightCoordinator.updateLeader: damp changes of course and velocity.
impl Formation {
    fn update(&mut self, view: EntityView, now: u64) {
        if self.updated == Some(now) {
            return;
        }
        let elapsed = self.updated.map_or(1, |last| now.saturating_sub(last));
        let reset = self.updated.is_none() || elapsed > 20;
        let [x, _, z] = view.motion;
        let yaw = if x * x + z * z > 0.01 {
            (-x).atan2(z).to_degrees()
        } else if reset {
            f64::from(view.yaw)
        } else {
            self.heading
        };
        if reset {
            self.heading = yaw;
            self.velocity = view.motion;
        } else {
            let turn = 3.0 * elapsed as f64;
            self.heading += wrap(yaw - self.heading).clamp(-turn, turn);
            let blend = 1.0 - 0.8_f64.powf(elapsed as f64);
            self.velocity = add(
                self.velocity,
                scale(offset(view.motion, self.velocity), blend),
            );
        }
        self.moving = length_squared(self.velocity) > if self.moving { 0.0025 } else { 0.01 };
        self.updated = Some(now);
    }

    fn cleanup(&mut self, now: u64, mut valid: impl FnMut([u8; 16]) -> bool) {
        if now >= self.next_cleanup {
            self.slots.retain(|uuid, _| valid(*uuid));
            self.next_cleanup = now + SLOT_CLEANUP;
        }
    }

    fn slot(&mut self, id: [u8; 16], now: u64) -> &mut Slot {
        let index = (0..)
            .find(|index| self.slots.values().all(|slot| slot.index != *index))
            .unwrap();
        self.slots.entry(id).or_insert(Slot {
            index,
            catch_up: false,
            velocity: [0.0; 3],
            updated: now.saturating_sub(UPDATE),
        })
    }
}

/// CindervanePackFlightCoordinator.slotPosition: two wings and a rear slot per row.
fn slot_position(at: [f64; 3], height: f64, yaw: f64, index: usize) -> [f64; 3] {
    let row = index / 3;
    let side = index % 3;
    let lateral = match side {
        0 => -7.0,
        1 => 7.0,
        _ => 0.0,
    } * (row + 1) as f64;
    let trailing = 10.0 + (row * 2 + usize::from(side == 2)) as f64 * 8.0;
    let (sin, cos) = yaw.to_radians().sin_cos();
    add(
        at,
        [
            sin * trailing - cos * lateral,
            height + 1.5 + row as f64,
            -cos * trailing - sin * lateral,
        ],
    )
}

fn formation_velocity(
    error: [f64; 3],
    leader: [f64; 3],
    moving: bool,
    separation: [f64; 3],
) -> [f64; 3] {
    let distance = length(error);
    let correction = if distance > 1.5 {
        scale(
            error,
            ((distance - 1.5) * 0.065).min(SPEED * 0.75) / distance,
        )
    } else {
        [0.0; 3]
    };
    let mut velocity = add(leader, correction);
    let horizontal = leader[0].hypot(leader[2]);
    if moving && horizontal > 0.05 {
        let forward = [leader[0] / horizontal, 0.0, leader[2] / horizontal];
        let forward_speed = velocity[0] * forward[0] + velocity[2] * forward[2];
        velocity = add(
            velocity,
            scale(forward, (horizontal * 0.2 - forward_speed).max(0.0)),
        );
    }
    limit(add(velocity, separation), SPEED * 1.65)
}

// The original searches the member's full inflated body, not a bounded point box.
fn separation_candidates(
    min: [f64; 3],
    max: [f64; 3],
    source: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    query(
        min.map(|v| v - 8.0),
        max.map(|v| v + 8.0),
        source,
        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
    )
}

// Java UUID.compareTo compares the signed most-significant long, then the
// signed least-significant long. Do not use the unsigned pack-leader order here.
fn separation_direction(
    delta: [f64; 3],
    distance: f64,
    uuids: impl FnOnce() -> Option<([u8; 16], [u8; 16])>,
) -> Option<[f64; 3]> {
    if distance > 1.0e-4 {
        return Some(scale(delta, 1.0 / distance));
    }
    let (member, other) = uuids()?;
    let key = |uuid: [u8; 16]| {
        let (parts, _) = uuid.as_chunks::<8>();
        (i64::from_be_bytes(parts[0]), i64::from_be_bytes(parts[1]))
    };
    Some([if key(member) < key(other) { -1.0 } else { 1.0 }, 0.0, 0.0])
}

fn separation(world: World<'_>, mob: Entity<'_>, at: [f64; 3], body: EntityBody) -> [f64; 3] {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return [0.0; 3];
    };
    let mut sum = [0.0; 3];
    let width = body.max[0] - body.min[0];
    for id in separation_candidates(body.min, body.max, mob.id(), |min, max, except, exclude| {
        entities.entities_matching(world, min, max, except, exclude)
    }) {
        let Some(Some(away)) = entities.with_entity(world, id, |other| {
            if mobs.kind(other) != Some(CINDERVANE) || other.flags() & ENTITY_ALIVE == 0 {
                return None;
            }
            let view = other.view()?;
            if view.on_ground {
                return None;
            }
            let body = other.body()?;
            let clearance = ((width + body.max[0] - body.min[0]) * 0.5 + 2.0).min(8.0);
            let delta = offset(at, view.position);
            let dist = length(delta);
            if dist >= clearance {
                return None;
            }
            let direction = separation_direction(delta, dist, || {
                Some((mobs.uuid(mob)?, mobs.uuid(other)?))
            })?;
            Some(scale(direction, (1.0 - dist / clearance).powi(2)))
        }) else {
            continue;
        };
        sum = add(sum, away);
    }
    scale(limit(sum, 1.0), SPEED * 0.5)
}

/// Guard immediate motion while a route is pending, or if the world changed after planning.
fn steer(world: World<'_>, body: EntityBody, desired: [f64; 3]) -> [f64; 3] {
    let clear = |v| (1..=4).all(|i| flight::clear_body(world, body, scale(v, f64::from(i) / 4.0)));
    if clear(desired) {
        return desired;
    }
    let [x, y, z] = desired;
    for angle in [45.0_f64, -45.0, 90.0, -90.0] {
        let (s, c) = angle.to_radians().sin_cos();
        let alternative = [x * c - z * s, y.max(0.1), x * s + z * c];
        if clear(alternative) {
            return alternative;
        }
    }
    for candidate in [[0.0, 0.45, 0.0], scale(desired, 0.5), scale(desired, 0.25)] {
        if clear(candidate) {
            return candidate;
        }
    }
    [0.0; 3]
}

fn move_dragon(mob: Entity<'_>, view: EntityView, motion: [f64; 3]) {
    let yaw = if motion[0].hypot(motion[2]) > 0.01 {
        f64::from(view.yaw)
            + wrap((-motion[0]).atan2(motion[2]).to_degrees() - f64::from(view.yaw))
                .clamp(-12.0, 12.0)
    } else {
        f64::from(view.yaw)
    } as f32;
    mob.reset_fall_distance();
    mob.change(&EntityChange {
        mask: SET_MOTION | SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        ..EntityChange::default()
    });
}

/// CindervanePackFollowBehaviour.followAirFormation, updated every four ticks.
pub fn follow(world: World<'_>, mob: Entity<'_>, view: EntityView, leader: Leader) {
    let Some(body) = mob.body() else { return };
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return;
    };
    let Some(uuid) = mobs.uuid(mob) else { return };
    let Some(leader_uuid) = entities
        .with_entity(world, leader.id, |entity| mobs.uuid(entity))
        .flatten()
    else {
        return;
    };
    let now = tick_count();
    let refresh = with(|state| {
        state.active.insert(mob.id(), false);
        state.formations.retain(|_, f| {
            f.updated
                .is_some_and(|t| now.saturating_sub(t) <= SLOT_LEASE)
        });
        let formation = state.formations.entry(leader.id).or_default();
        formation.update(leader.view, now);
        formation.cleanup(now, |member_uuid| {
            mobs.by_uuid(world, &member_uuid)
                .and_then(|id| {
                    entities.with_entity(world, id, |member| {
                        crate::cindervane_wild::pack_member(member)
                            && crate::cindervane_wild::link(member, crate::cindervane_wild::PACK)
                                == Some(leader_uuid)
                            && member.view().is_some_and(|view| {
                                length_squared(offset(view.position, leader.view.position))
                                    <= (crate::cindervane_wild::PACK_RADIUS * 2.0).powi(2)
                            })
                    })
                })
                .unwrap_or(false)
        });
        let slot = formation.slot(uuid, now);
        now.saturating_sub(slot.updated) >= UPDATE || slot.updated == 0
    });
    let repel = if refresh {
        separation(world, mob, view.position, body)
    } else {
        [0.0; 3]
    };
    let (desired, destination) = with(|state| {
        let formation = state.formations.get_mut(&leader.id).unwrap();
        let (heading, velocity, moving) = (formation.heading, formation.velocity, formation.moving);
        let slot = formation.slot(uuid, now);
        if refresh {
            let error = offset(
                slot_position(leader.view.position, leader.height, heading, slot.index),
                view.position,
            );
            slot.catch_up = length(error) > if slot.catch_up { 10.0 } else { 18.0 };
            slot.velocity = formation_velocity(error, velocity, moving, repel);
            slot.updated = now;
        }
        (
            slot.velocity,
            slot_position(leader.view.position, leader.height, heading, slot.index),
        )
    });
    // The carrier is subject to ordinary gravity. A small upward correction supports
    // hover; takeoff climbs before lateral travel, as the Java takeoff controller does.
    let waypoint = crate::flight_route::waypoint(world, mob, view.position, destination, false);
    let desired = if waypoint != destination {
        limit(offset(waypoint, view.position), SPEED)
    } else {
        desired
    };
    let desired = if view.on_ground {
        [0.0, 0.45, 0.0]
    } else {
        [
            desired[0],
            (desired[1] + 0.08).clamp(-0.42, 0.45),
            desired[2],
        ]
    };
    let motion = steer(world, body, desired);
    if motion == [0.0; 3] && desired != [0.0; 3] {
        crate::flight_route::blocked(mob.id());
    }
    move_dragon(mob, view, motion);
}

/// Transition back to ground when the leader lands or disappears.
pub fn land(world: World<'_>, mob: Entity<'_>, view: EntityView, leader: Option<Leader>) {
    if view.on_ground {
        stop(mob.id());
        return;
    }
    with(|state| {
        state.active.insert(mob.id(), true);
    });
    let (anchor, separation) =
        leader.map_or((view.position, 0.0), |leader| (leader.view.position, 9.0));
    let motion = crate::landing::motion(world, mob, view, anchor, separation, 0.75);
    move_dragon(mob, view, motion);
}

#[cfg(test)]
mod separation_tests {
    use super::{separation_candidates, separation_direction};

    #[test]
    fn separation_queries_the_inflated_body_and_every_returned_candidate() {
        let ids: Vec<_> = (1000..1300).collect();
        let actual = separation_candidates(
            [-2.0, 64.0, -1.0],
            [2.0, 67.0, 1.0],
            42,
            |min, max, except, exclude| {
                assert_eq!(min, [-10.0, 56.0, -9.0]);
                assert_eq!(max, [10.0, 75.0, 9.0]);
                assert_eq!(except, 42);
                assert_eq!(
                    exclude,
                    moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER
                );
                ids.clone()
            },
        );
        assert_eq!(actual, ids);
    }

    #[test]
    fn coincident_separation_uses_signed_java_uuid_order() {
        let positive = [0; 16];
        let mut negative_most = positive;
        negative_most[0] = 0x80;
        let mut negative_least = positive;
        negative_least[8] = 0x80;
        for lower in [negative_most, negative_least] {
            assert_eq!(
                separation_direction([0.0; 3], 0.0, || Some((lower, positive))),
                Some([-1.0, 0.0, 0.0])
            );
            assert_eq!(
                separation_direction([0.0; 3], 0.0, || Some((positive, lower))),
                Some([1.0, 0.0, 0.0])
            );
        }
        // Most-significant long wins even when the least has opposite signs.
        assert_eq!(
            separation_direction([0.0; 3], 0.0, || Some((negative_most, negative_least))),
            Some([-1.0, 0.0, 0.0])
        );
        assert_eq!(
            separation_direction([0.0; 3], 0.0, || Some((positive, positive))),
            Some([1.0, 0.0, 0.0])
        );
    }

    #[test]
    fn separation_requests_identity_only_at_the_original_tie_boundary() {
        assert_eq!(
            separation_direction([0.0, 0.0, 2.0], 2.0, || panic!("not coincident")),
            Some([0.0, 0.0, 1.0])
        );
        assert_eq!(
            separation_direction([0.0, 0.0, 1.0e-4], 1.0e-4, || None),
            None
        );
        assert_eq!(separation_direction([0.0; 3], 0.0, || None), None);
    }
}
