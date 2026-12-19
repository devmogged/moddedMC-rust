//! Create 6.0.10's moving Redstone Contact actor for native contraptions.
//!
//! A lease is a projection of a live moving actor, not an independently saved
//! source of power. The actor retains its last admitted visit for reload; the
//! projection coordinates overlapping owners and one-tick shutdown.
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{Pos, content::World};
use serde::{Deserialize, Serialize};

use crate::{DIRECTIONS, collider::Frame, contraption::Blocks, elevator, kinetics::FACES};

const ACTIVE_OFFSET: f64 = 0.65_f32 as f64;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Deserialize, Serialize)]
struct Target {
    coordinates: [i32; 3],
    face: u8,
}

impl Target {
    fn pos(self) -> Pos {
        let [x, y, z] = self.coordinates;
        Pos { x, y, z }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct Actors {
    // Option separates old/uninitialized contraption saves from a known empty body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    actors: Option<Vec<Actor>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Actor {
    local: [i32; 3],
    face: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    visited: Option<[i32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<Target>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Owner {
    Piston(Pos),
    RopePulley(Pos),
    Gantry(Pos),
    Bearing(Pos),
    ClockworkHour(Pos),
    ClockworkMinute(Pos),
    TrainCarriage(i32, usize),
    Minecart([u8; 16]),
}

#[derive(Default)]
struct Lease {
    owners: HashSet<Owner>,
    release: Option<u64>,
}

#[derive(Default)]
struct Leases {
    targets: HashMap<Target, Lease>,
    owners: HashMap<Owner, HashSet<Target>>,
}

impl Leases {
    fn replace(&mut self, owner: Owner, desired: HashSet<Target>, now: u64) -> Vec<Target> {
        let before = self.owners.remove(&owner).unwrap_or_default();
        let until = now.saturating_add(1);
        for target in before.difference(&desired) {
            if let Some(lease) = self.targets.get_mut(target) {
                lease.owners.remove(&owner);
                if lease.owners.is_empty() {
                    lease.release = Some(until);
                }
            }
        }
        let mut entered = Vec::new();
        for target in desired.difference(&before).copied() {
            let lease = self.targets.entry(target).or_default();
            lease.owners.insert(owner);
            lease.release = None;
            entered.push(target);
        }
        if !desired.is_empty() {
            self.owners.insert(owner, desired);
        }
        entered
    }

    fn expire(&mut self, now: u64) -> Vec<Target> {
        let mut expired = Vec::new();
        self.targets.retain(|target, lease| {
            let keep =
                !lease.owners.is_empty() || lease.release.is_none_or(|release| now < release);
            if !keep {
                expired.push(*target);
            }
            keep
        });
        expired
    }
}
static LEVELS: LazyLock<Mutex<HashMap<usize, Leases>>> = LazyLock::new(Mutex::default);

fn sample(frame: Frame, local: [i32; 3], face: u8) -> Option<[i32; 3]> {
    let step = FACES.get(usize::from(face))?;
    let local =
        std::array::from_fn(|i| f64::from(local[i]) + 0.5 + ACTIVE_OFFSET * f64::from(step[i]));
    let point = frame.to_world(local).map(f64::floor);
    point
        .iter()
        .all(|&x| x.is_finite() && x >= f64::from(i32::MIN) && x <= f64::from(i32::MAX))
        .then(|| point.map(|x| x as i32))
}

fn receiver_face(frame: Frame, actor_face: u8) -> Option<u8> {
    let normal = FACES.get(usize::from(actor_face))?.map(f64::from);
    let normal = frame.to_world_direction(normal);
    if !normal.iter().all(|value| value.is_finite()) {
        return None;
    }
    let mut nearest = None;
    let mut best = f64::NEG_INFINITY;
    for (i, candidate) in FACES.iter().enumerate() {
        let score: f64 = normal
            .iter()
            .zip(candidate)
            .map(|(a, b)| a * f64::from(*b))
            .sum();
        if score > best {
            best = score;
            nearest = Some((i as u8) ^ 1);
        }
    }
    nearest
}

impl Actor {
    fn advance(&mut self, world: World<'_>, after: Frame, cancelled: bool) -> bool {
        let current = sample(after, self.local, self.face);
        if cancelled {
            return self.last.take().is_some();
        }
        if self.visited == current {
            return false;
        }
        let previous = std::mem::replace(&mut self.visited, current);
        // In the release, the first visit is bookkeeping only. In a native
        // assembly the first tick can move fractionally within that same cell.
        self.last = previous.and(current).and_then(|coordinates| {
            let target = Target {
                coordinates,
                face: receiver_face(after, self.face)?,
            };
            (elevator::plain_contact_matches(world, target.pos(), target.face) == Some(true))
                .then_some(target)
        });
        true
    }
}

impl Actors {
    pub(crate) fn is_empty(&self) -> bool {
        self.actors.as_ref().is_none_or(Vec::is_empty)
    }

    pub(crate) fn has_active_visit(&self) -> bool {
        self.actors
            .as_ref()
            .is_some_and(|actors| actors.iter().any(|actor| actor.last.is_some()))
    }

    pub(crate) fn tick(
        &mut self,
        world: World<'_>,
        owner: Owner,
        body: &Blocks,
        after: Frame,
        cancelled: bool,
    ) -> bool {
        let actors = self.actors.get_or_insert_with(|| {
            body.block_list
                .iter()
                .filter_map(|block| {
                    let entry = body.palette.get(block.palette_index())?;
                    if entry.name != elevator::CONTACT {
                        return None;
                    }
                    let name = entry.properties.get("facing")?;
                    let face = DIRECTIONS.iter().position(|candidate| *candidate == name)? as u8;
                    Some(Actor {
                        local: block.local_pos(),
                        face,
                        visited: None,
                        last: None,
                    })
                })
                .collect()
        });
        if actors.is_empty() {
            return false;
        }
        let mut changed = false;
        let desired = actors
            .iter_mut()
            .filter_map(|actor| {
                changed |= actor.advance(world, after, cancelled);
                if body.disabled_actors.disables(elevator::CONTACT) {
                    changed |= actor.last.take().is_some();
                    return None;
                }
                let target = actor.last?;
                let matching = elevator::plain_contact_matches(world, target.pos(), target.face);
                // Facing belongs to the admitted visit, not a later sub-cell rotation.
                if target.face >= 6
                    || actor.visited != Some(target.coordinates)
                    || sample(after, actor.local, actor.face) != Some(target.coordinates)
                    || matching == Some(false)
                {
                    actor.last = None;
                    changed = true;
                    return None;
                }
                (matching == Some(true)).then_some(target)
            })
            .collect();
        replace_owner(world, owner, desired);
        changed
    }
}

fn replace_owner(world: World<'_>, owner: Owner, desired: HashSet<Target>) {
    let entered = {
        let mut levels = LEVELS.lock().unwrap_or_else(PoisonError::into_inner);
        if desired.is_empty() && !levels.contains_key(&world.id()) {
            return;
        }
        let level = levels.entry(world.id()).or_default();
        level.replace(owner, desired, moddedmc_api::tick_count())
    };
    for target in entered {
        elevator::refresh_plain_contact(world, target.pos(), target.face);
    }
}

pub(crate) fn clear_owner(world: World<'_>, owner: Owner) {
    replace_owner(world, owner, HashSet::new());
}

pub(crate) fn powered(world: World<'_>, pos: Pos, face: u8) -> bool {
    let levels = LEVELS.lock().unwrap_or_else(PoisonError::into_inner);
    levels.get(&world.id()).is_some_and(|level| {
        level.targets.contains_key(&Target {
            coordinates: [pos.x, pos.y, pos.z],
            face,
        })
    })
}

pub(crate) fn release_expired(world: World<'_>) {
    let now = moddedmc_api::tick_count();
    let expired = {
        let mut levels = LEVELS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(level) = levels.get_mut(&world.id()) else {
            return;
        };
        let expired = level.expire(now);
        if level.targets.is_empty() && level.owners.is_empty() {
            levels.remove(&world.id());
        }
        expired
    };
    for target in expired {
        elevator::refresh_plain_contact(world, target.pos(), target.face);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_contact_last_owner_releases_one_tick_later() {
        let target = Target {
            coordinates: [3, 4, 5],
            face: 2,
        };
        // Distinct actuator families may use the same coordinates as origin.
        let origin = Pos { x: 0, y: 0, z: 0 };
        let a = Owner::Piston(origin);
        let b = Owner::Gantry(origin);
        let mut leases = Leases::default();
        let wanted = || HashSet::from([target]);
        assert_eq!(leases.replace(a, wanted(), 10), [target]);
        leases.replace(b, wanted(), 11);
        leases.replace(a, HashSet::new(), 11);
        assert!(leases.expire(12).is_empty());
        leases.replace(b, HashSet::new(), 13);
        assert!(leases.expire(13).is_empty());
        leases.replace(a, wanted(), 13);
        assert!(leases.expire(14).is_empty());
        leases.replace(a, HashSet::new(), 14);
        assert_eq!(leases.expire(15), [target]);
        assert!(leases.targets.is_empty());
    }

    #[test]
    fn rotating_contact_uses_the_transformed_approach_and_opposed_receiver() {
        let anchor = Pos {
            x: 2790,
            y: 281,
            z: 2790,
        };
        let straight = Frame::rotating(anchor, 1, 25.0);
        assert_eq!(sample(straight, [1, 0, 0], 5), Some([2791, 281, 2789]));
        assert_eq!(receiver_face(straight, 5), Some(4));
        let turned = Frame::rotating(anchor, 1, 68.0);
        assert_eq!(sample(turned, [1, 0, 0], 5), Some([2791, 281, 2788]));
        assert_eq!(receiver_face(turned, 5), Some(3));
        assert_eq!(receiver_face(Frame::rotating(anchor, 1, -90.0), 5), Some(2));
        assert_eq!(receiver_face(turned, 1), Some(0));
        assert_eq!(receiver_face(turned, 31), None);
    }

    #[test]
    fn moving_contact_projects_the_release_offset_without_using_the_body_cell() {
        let anchor = Pos {
            x: -3,
            y: 10,
            z: 20,
        };
        let frame = Frame::translated(anchor, [0.0, 0.0, 0.0]);
        assert_eq!(sample(frame, [0, 2, 0], 5), Some([-2, 12, 20]));
        assert_eq!(sample(frame, [0, 2, 0], 4), Some([-4, 12, 20]));
        let moved = Frame::translated(anchor, [0.0, 0.0, -1.0]);
        assert_eq!(sample(moved, [0, 2, 0], 5), Some([-2, 12, 19]));
        assert_eq!(sample(frame, [0, 2, 0], 99), None);
    }
}
