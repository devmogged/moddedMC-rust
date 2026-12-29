//! RelicheirusPushTreesGoal, release 2.0.2. Native cells are only taken by
//! the serialized world tick after the creature really completes its push.

use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{
        EntityChange, EntityView, NativeTerrainCell, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION,
        SET_YAW,
    },
    content::{self, Content, World},
    entities::{self, Entity},
    mob_ai::{self, Goal, StatefulGoal, goal_control},
    mobs,
    tags::{self, Tags},
};

use super::{Key, active, key, tree};
use crate::canopy_foragers::{alternating, perimeter, relicheirus_stance};

const LOGS: &str = "alexscaves:relicheirus_knockable_logs";
const FOLIAGE: &str = "alexscaves:relicheirus_knockable_leaves";
const UNMOVABLE: &str = "alexscaves:unmovable";
const PUSH_FRAME: i64 = 35;
const MAX_CAPTURE: usize = moddedmc_api::abi::MAX_NATIVE_TERRAIN_CAPTURE_CELLS;

struct Pending {
    id: i32,
    root: Pos,
    direction: u8,
    when: i64,
    cells: Vec<NativeTerrainCell>,
}

static PENDING: LazyLock<Mutex<HashMap<Key, Pending>>> = LazyLock::new(Mutex::default);

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mob_ai::require_stateful_goals()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add::<Push>(
            registry,
            &Goal {
                kind: crate::relicheirus::PREDATOR,
                key: 0xcabb_2e84_066f_30d1,
                priority: 5,
                controls: goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
            },
        )
}

#[derive(Default)]
struct Push {
    target: Option<Pos>,
    next: i64,
    started: i64,
    braced: Option<i64>,
    queued: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TreeCell {
    Log,
    Foliage,
    Air,
    Other,
}

fn classify(content: Content, tags: Tags, state: u32) -> TreeCell {
    let Some(select) = content.describe_state(state) else {
        return TreeCell::Other;
    };
    let block = select.split('[').next().unwrap_or_default();
    if tags.contains("block", UNMOVABLE, block) {
        return TreeCell::Other;
    }
    if tags.contains("block", LOGS, block) {
        TreeCell::Log
    } else if tags.contains("block", FOLIAGE, block) {
        TreeCell::Foliage
    } else if matches!(
        block,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ) {
        TreeCell::Air
    } else {
        TreeCell::Other
    }
}

fn kind(world: World<'_>, at: Pos) -> Option<TreeCell> {
    Some(classify(
        content::require().ok()?,
        tags::require().ok()?,
        world.block_state(at)?,
    ))
}

fn target(world: World<'_>, view: EntityView) -> Option<Pos> {
    let (content, tag) = (content::require().ok()?, tags::require().ok()?);
    let [x, y, z] = view.position.map(|axis| axis.floor() as i32);
    let mut states = HashMap::new();
    let mut cell = |pos| {
        let state = world.block_state(pos)?;
        Some(
            *states
                .entry(state)
                .or_insert_with(|| classify(content, tag, state)),
        )
    };
    for dy in alternating(0, 6) {
        for ring in 0..25 {
            for (dx, dz) in perimeter(ring) {
                let root = Pos {
                    x: x + dx,
                    y: y + dy - 1,
                    z: z + dz,
                };
                if cell(root) != Some(TreeCell::Log) {
                    continue;
                }
                let mut top = root;
                while cell(top) == Some(TreeCell::Log) {
                    top.y += 1;
                }
                if cell(top) == Some(TreeCell::Foliage) {
                    return Some(root);
                }
            }
        }
    }
    None
}

fn bottom(world: World<'_>, mut at: Pos) -> Option<Pos> {
    let min = world.min_y()?;
    while at.y > min
        && matches!(
            kind(world, at)?,
            TreeCell::Foliage | TreeCell::Log | TreeCell::Air
        )
    {
        at.y -= 1;
    }
    Some(at)
}

fn inside_released_spread(root: Pos, at: Pos) -> bool {
    let dx = f64::from(at.x - root.x) + 0.5;
    let dz = f64::from(at.z - root.z) + 0.5;
    dx.mul_add(dx, dz * dz) + 0.25 < 12.0
}

fn connected(world: World<'_>, root: Pos) -> Option<Vec<NativeTerrainCell>> {
    let (content, tags) = (content::require().ok()?, tags::require().ok()?);
    let mut states = HashMap::new();
    let mut visited = HashSet::new();
    let mut cells = Vec::new();
    let mut stack = vec![root];
    while let Some(pos) = stack.pop() {
        if !visited.insert((pos.x, pos.y, pos.z)) {
            continue;
        }
        let state = world.block_state(pos)?;
        let cell = *states
            .entry(state)
            .or_insert_with(|| classify(content, tags, state));
        if !matches!(cell, TreeCell::Log | TreeCell::Foliage) {
            continue;
        }
        cells.push(NativeTerrainCell {
            position: pos,
            state,
        });
        if cells.len() == MAX_CAPTURE {
            break;
        }
        if inside_released_spread(root, pos) {
            // Reverse push order for Minecraft's X-fastest, Y, Z depth-first scan.
            for dz in (-1..=1).rev() {
                for dy in (-1..=1).rev() {
                    for dx in (-1..=1).rev() {
                        if (dx, dy, dz) != (0, 0, 0) {
                            stack.push(Pos {
                                x: pos.x + dx,
                                y: pos.y + dy,
                                z: pos.z + dz,
                            });
                        }
                    }
                }
            }
        }
    }
    (!cells.is_empty()).then_some(cells)
}

fn horizontal(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)
}

fn toward(view: EntityView, at: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = std::array::from_fn(|axis| at[axis] - view.position[axis]);
    let factor = f64::from(0.1_f32) / x.hypot(y).hypot(z).max(1.0);
    [
        view.motion[0] + x * factor,
        view.motion[1],
        view.motion[2] + z * factor,
    ]
}

fn fall_direction(root: Pos, actor: EntityView) -> u8 {
    let dx = f64::from(root.x) + 0.5 - actor.position[0];
    let dz = f64::from(root.z) + 0.5 - actor.position[2];
    let yaw = -dx.atan2(dz).to_degrees();
    ((yaw / 90.0 + 0.5).floor() as i32 + 2).rem_euclid(4) as u8
}

impl StatefulGoal for Push {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(now), Some(view), Ok(api)) = (world.game_time(), mob.view(), mobs::require())
        else {
            return false;
        };
        if now < self.next || !active(world, mob) || !api.age(mob).is_some_and(|age| age >= 0) {
            return false;
        }
        self.next = now + 10 + i64::from(mob.combat_random_int(20).unwrap_or(0));
        self.target = target(world, view);
        self.braced = None;
        self.queued = false;
        self.started = now;
        self.target.is_some()
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(target), Some(view), Ok(ai)) = (self.target, mob.view(), mob_ai::require())
        else {
            return;
        };
        if let Some(bottom) = bottom(world, target)
            && let Some((stand, _, _)) = relicheirus_stance(world, bottom, view.position)
        {
            ai.walk_to(mob, stand, 1.0);
        }
    }

    fn should_continue(&mut self, world: World<'_>, _: Entity<'_>) -> bool {
        !self.queued
            && world
                .game_time()
                .is_some_and(|now| now - self.started < 1_200)
            && self
                .target
                .is_some_and(|at| kind(world, at) == Some(TreeCell::Log))
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(target), Some(view), Some(now), Ok(ai)) = (
            self.target,
            mob.view(),
            world.game_time(),
            mob_ai::require(),
        ) else {
            return;
        };
        let Some(stem_floor) = bottom(world, target) else {
            return;
        };
        let Some((stand, _, _)) = relicheirus_stance(world, stem_floor, view.position) else {
            return;
        };
        if horizontal(stand, view.position) >= 4.0 {
            if (now - self.started).rem_euclid(40) == 0 {
                ai.walk_to(mob, stand, 1.0);
            }
            if ai.navigation_waypoint(mob).is_none() {
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: toward(view, stand),
                    ..Default::default()
                });
            }
            return;
        }

        let Some((_, mut lock, yaw)) = relicheirus_stance(world, target, view.position) else {
            return;
        };
        lock[1] = f64::from(target.y) + 0.5;
        let turn = crate::mob_catalog::turn(view.yaw, yaw, 20.0);
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW | SET_MOTION,
            yaw: turn,
            body_yaw: turn,
            head_yaw: turn,
            motion: toward(view, lock),
            ..Default::default()
        });
        let yaw_delta = (yaw - turn + 180.0).rem_euclid(360.0) - 180.0;
        if horizontal(lock, view.position) >= 4.0 || yaw_delta.abs() >= 7.0 {
            return;
        }
        ai.stop(mob);
        if now - *self.braced.get_or_insert(now) < PUSH_FRAME {
            return;
        }
        self.queued = true;
        if let (Some(key), Some(cells)) = (key(world, mob), connected(world, target)) {
            PENDING
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_insert(Pending {
                    id: mob.id(),
                    root: target,
                    direction: fall_direction(target, view),
                    when: now,
                    cells,
                });
            HAS_PENDING.store(true, std::sync::atomic::Ordering::Release);
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
        self.target = None;
        self.braced = None;
    }
}

static HAS_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn publish_ready(world: World<'_>) {
    if !HAS_PENDING.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let (Some(dimension), Some(now), Ok(entities)) =
        (world.dimension_id(), world.game_time(), entities::require())
    else {
        return;
    };
    let entries = {
        let mut map = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
        let entries = map
            .extract_if(|(dim, _), _| *dim == dimension)
            .collect::<Vec<_>>();
        if map.is_empty() {
            HAS_PENDING.store(false, std::sync::atomic::Ordering::Release);
        }
        entries
    };
    for (owned, entry) in entries {
        if now.saturating_sub(entry.when) > 8 {
            continue;
        }
        if entities.with_entity(world, entry.id, |mob| {
            if key(world, mob) != Some(owned) {
                return None;
            }
            tree::takeoff(world, mob, entry.root, entry.direction, &entry.cells)
        }) == Some(Some(false))
        {
            PENDING
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(owned)
                .or_insert(entry);
            HAS_PENDING.store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_spread_uses_horizontal_center_distance_not_a_cube() {
        let root = Pos { x: 0, y: 10, z: 0 };
        assert!(inside_released_spread(root, Pos { x: 1, y: 40, z: 2 }));
        assert!(!inside_released_spread(root, Pos { x: 3, y: 10, z: 3 }));
        let east = EntityView {
            position: [-12., 10., 0.5],
            ..Default::default()
        };
        let north = EntityView {
            position: [0.5, 10., 12.],
            ..Default::default()
        };
        assert_eq!(fall_direction(root, east), 1);
        assert_eq!(fall_direction(root, north), 0);
    }
}
