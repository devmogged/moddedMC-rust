//! The released Corrodent's evade, soil chase, idle dig, and resurfacing.

use std::{
    collections::{HashMap, VecDeque},
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    Pos,
    abi::{EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW},
    content::World,
    effects::{self, SOUND_HOSTILE},
    entities::Entity,
    mobs,
};

use crate::{
    burrow_terrain::{self, Terrain},
    terrain_actor::Key,
};

const FORBIDDEN: &str = "alexscaves:corrodent_blocks_digging";
const STOP: &str = "alexscaves:corrodent_dig_stop";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Mode {
    Evade,
    Hunt,
    Idle,
    Surface,
}

#[derive(Clone, Copy)]
struct Drive {
    tick: i64,
    started: i64,
    wanted: [f64; 3],
    speed: f64,
    surface: bool,
    finishing: bool,
}

static DRIVES: LazyLock<Mutex<HashMap<Key, Drive>>> = LazyLock::new(Mutex::default);

fn key(world: World<'_>, mob: Entity<'_>) -> Option<Key> {
    Some((world.dimension_id()?, mobs::require().ok()?.uuid(mob)?))
}

pub(super) struct Dig {
    pub(super) mode: Mode,
    pub(super) started: i64,
    until: i64,
    replan: i64,
    route: VecDeque<Pos>,
    goal: Option<Pos>,
    exit: Option<Pos>,
    progress_tick: i64,
    progress_position: [f64; 3],
}

impl Dig {
    pub(super) fn begin(
        world: World<'_>,
        mob: Entity<'_>,
        now: i64,
        mode: Mode,
        prey: Option<[f64; 3]>,
    ) -> Option<Self> {
        let mut terrain = Terrain::new(world, FORBIDDEN)?;
        let view = mob.view()?;
        let start = terrain.soil(Pos::from_coords(view.position))?;
        let until = if mode == Mode::Evade {
            now + 60 + i64::from(mob.combat_random_int(40)?)
        } else {
            now
        };
        let mut dig = Self {
            mode,
            started: now,
            until,
            replan: now,
            route: VecDeque::new(),
            goal: None,
            exit: None,
            progress_tick: now,
            progress_position: view.position,
        };
        let route = dig.choose(mob, &mut terrain, start, prey);
        if !route {
            if mode == Mode::Idle {
                return None;
            }
            dig.route.push_back(start);
            dig.replan = now + 8;
        }
        Some(dig)
    }

    /// Update goal selection at the selector tick. Returns false only after a
    /// genuine emerged body or a failed admission that never entered soil.
    pub(super) fn update(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        now: i64,
        prey: Option<[f64; 3]>,
    ) -> bool {
        let buried = mob.in_wall() == Some(true);
        let age = now.saturating_sub(self.started);
        if age > 40 && !buried {
            finish(world, mob, view, now, self.started);
            return false;
        }
        if self.mode == Mode::Evade && now >= self.until {
            self.mode = if prey.is_some() {
                Mode::Hunt
            } else {
                Mode::Idle
            };
            self.route.clear();
            self.goal = None;
            self.replan = now;
        }
        if self.mode == Mode::Idle && age > 300 {
            self.emerge();
        }
        if self.mode == Mode::Hunt && prey.is_none() {
            self.emerge();
        }
        let Some(mut terrain) = Terrain::new(world, FORBIDDEN) else {
            forget(world, mob);
            return false;
        };
        let at = Pos::from_coords(view.position);
        let Some(start) = terrain.soil(at) else {
            if buried {
                self.emerge();
                return self.issue_exit(world, mob, &mut terrain, now);
            }
            forget(world, mob);
            return false;
        };

        // The released navigator compares against the actual body width
        // on each horizontal axis and one block vertically, rather than a
        // narrow fixed Euclidean radius. It advances at most one node per
        // navigation tick, including the released forward-corner test.
        let Some(body) = mob.body() else {
            return false;
        };
        let width = body.max[0] - body.min[0];
        if let Some(next) = self.route.front()
            && waypoint_reached(view.position, *next, self.route.get(1).copied(), width)
        {
            self.route.pop_front();
        }

        // Match the native navigator's periodic stuck opportunity: a path
        // that made no body-width progress over 100 ticks is not proof that
        // it can be followed indefinitely. Replan against actual loaded
        // terrain, preserving its forbidden-shape fence.
        if now.saturating_sub(self.progress_tick) > 100 {
            if distance_squared(delta(self.progress_position, view.position)) < width * width {
                self.route.clear();
                self.goal = None;
                self.replan = now;
            }
            self.progress_tick = now;
            self.progress_position = view.position;
        }
        if let Some(next) = self.route.front().copied()
            && !terrain.safe_dig(next)
        {
            self.route.clear();
            self.replan = now;
        }
        if self.mode == Mode::Hunt
            && let Some(target) = prey.and_then(|p| terrain.soil(Pos::from_coords(p)))
        {
            if burrow_terrain::squared(start, target) <= 3. {
                self.emerge();
            } else if now >= self.replan && self.goal != Some(target) {
                self.route.clear();
                self.replan = now;
            }
        }
        if self.mode == Mode::Surface {
            return self.issue_exit(world, mob, &mut terrain, now);
        }
        if self.route.is_empty() && now >= self.replan {
            self.replan = now + 8;
            if !self.choose(mob, &mut terrain, start, prey) && self.mode == Mode::Hunt && buried {
                // No traversable target column is not permission to phase
                // into the intervening tag. Recover through genuine air.
                self.emerge();
                return self.issue_exit(world, mob, &mut terrain, now);
            }
        }
        let wanted = self.route.front().copied().unwrap_or(start);
        issue(
            world,
            mob,
            Drive {
                tick: now,
                started: self.started,
                wanted: waypoint(wanted),
                speed: if self.mode == Mode::Hunt { 2. } else { 1. },
                surface: false,
                finishing: false,
            },
        )
        .is_some()
    }

    fn emerge(&mut self) {
        self.mode = Mode::Surface;
        self.route.clear();
        self.goal = None;
        self.exit = None;
    }

    fn issue_exit(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        terrain: &mut Terrain<'_>,
        now: i64,
    ) -> bool {
        let (Some(view), Some(body)) = (mob.view(), mob.body()) else {
            return false;
        };
        if self.exit.is_some_and(|p| terrain.air(p) != Some(true)) {
            self.exit = None;
        }
        if now >= self.replan {
            if self
                .exit
                .is_some_and(|p| !terrain.exit_reachable(view.position, body, p))
            {
                self.exit = None;
            }
            self.replan = now + 8;
        }
        if self.exit.is_none() {
            self.exit = terrain.surface(mob);
            self.replan = now + 8;
        }
        let Some(exit) = self.exit else { return false };
        if mob.in_wall() == Some(false) && view.position[1] >= f64::from(exit.y) - 0.2 {
            finish(world, mob, view, now, self.started);
            return false;
        }
        issue(
            world,
            mob,
            Drive {
                tick: now,
                started: self.started,
                wanted: waypoint(exit),
                speed: 1.,
                surface: true,
                finishing: false,
            },
        )
        .is_some()
    }

    fn choose(
        &mut self,
        mob: Entity<'_>,
        terrain: &mut Terrain<'_>,
        start: Pos,
        prey: Option<[f64; 3]>,
    ) -> bool {
        self.goal = None;
        self.route.clear();
        if self.mode == Mode::Hunt {
            let Some(goal) = prey.and_then(|p| terrain.soil(Pos::from_coords(p))) else {
                return false;
            };
            return self.plan(terrain, start, goal);
        }
        let idle = self.mode == Mode::Idle;
        let Some(view) = mob.view() else { return false };
        let around = if idle {
            Pos::from_coords(view.position)
        } else {
            Pos::from_coords(prey.unwrap_or(view.position))
        };
        let (attempts, bound) = if idle { (20, 32) } else { (10, 16) };
        // Preserve the release's mutable sample position, including its
        // accumulation into later attempts and unloaded-cell refusal.
        let mut at = Pos::default();
        for _ in 0..attempts {
            let Some(dx) = mob.combat_random_int(bound) else {
                return false;
            };
            let Some(dy) = mob.combat_random_int(bound) else {
                return false;
            };
            let Some(dz) = mob.combat_random_int(bound) else {
                return false;
            };
            let Some(x) =
                at.x.checked_add(around.x)
                    .and_then(|v| v.checked_add(dx - bound / 2))
            else {
                break;
            };
            let Some(y) =
                at.y.checked_add(around.y)
                    .and_then(|v| v.checked_add(dy - bound / 2))
            else {
                break;
            };
            let Some(z) =
                at.z.checked_add(around.z)
                    .and_then(|v| v.checked_add(dz - bound / 2))
            else {
                break;
            };
            at = Pos { x, y, z };
            if terrain.world_min_y().is_none_or(|floor| at.y < floor) || terrain.air(at).is_none() {
                break;
            }
            if let Some(goal) = terrain.soil(at)
                && self.plan(terrain, start, goal)
            {
                return true;
            }
        }
        false
    }

    fn plan(&mut self, terrain: &mut Terrain<'_>, start: Pos, goal: Pos) -> bool {
        let Some(route) = terrain.route(start, goal) else {
            return false;
        };
        self.route = route;
        self.goal = Some(goal);
        true
    }
}

fn waypoint(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ]
}

fn waypoint_reached(position: [f64; 3], current: Pos, next: Option<Pos>, width: f64) -> bool {
    let point = waypoint(current);
    let offset = delta(point, position);
    if offset[0].abs() < width && offset[2].abs() < width && offset[1].abs() <= 1. {
        return true;
    }
    // Every node produced by Terrain is an admitted walkable soil node.
    // Its native navigator may advance a forward corner if within 2 blocks.
    distance_squared(offset) < 4.
        && next.is_some_and(|following| {
            let forward = delta(point, waypoint(following));
            forward
                .into_iter()
                .zip(offset)
                .map(|(a, b)| a * b)
                .sum::<f64>()
                > 0.
        })
}

fn delta(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| to[i] - from[i])
}
fn distance_squared(vector: [f64; 3]) -> f64 {
    vector.into_iter().map(|axis| axis * axis).sum()
}

fn issue(world: World<'_>, mob: Entity<'_>, drive: Drive) -> Option<()> {
    let key = key(world, mob)?;
    let mut drives = DRIVES.lock().unwrap_or_else(PoisonError::into_inner);
    if drive.tick % 128 == 0 {
        drives.retain(|(dim, _), old| *dim != key.0 || drive.tick.saturating_sub(old.tick) < 128);
    }
    drives.insert(key, drive);
    Some(())
}

pub(super) fn active(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(key), Some(now)) = (key(world, mob), world.game_time()) else {
        return false;
    };
    DRIVES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .is_some_and(|drive| now.saturating_sub(drive.tick) <= 1 && !drive.finishing)
}

pub(super) fn forget(world: World<'_>, mob: Entity<'_>) {
    if let Some(key) = key(world, mob) {
        DRIVES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
    }
    if let Ok(api) = mobs::require() {
        api.set_no_gravity(mob, false);
    }
}

fn finish(world: World<'_>, mob: Entity<'_>, view: EntityView, now: i64, started: i64) {
    issue(
        world,
        mob,
        Drive {
            tick: now,
            started,
            wanted: view.position,
            speed: 0.,
            surface: false,
            finishing: true,
        },
    );
}

/// Actual movement override called from the native physics dispatcher.
/// Eligibility is freshly checked against the whole swept body on each step.
pub(super) fn travel(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(key), Some(now), Some(view), Ok(api)) = (
        key(world, mob),
        world.game_time(),
        mob.view(),
        mobs::require(),
    ) else {
        return false;
    };
    let drive = DRIVES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .copied();
    let Some(drive) = drive.filter(|drive| now.saturating_sub(drive.tick) <= 1) else {
        forget(world, mob);
        return false;
    };
    if mob.water_contact().is_some_and(|wet| wet.0 || wet.2) {
        forget(world, mob);
        return false;
    }
    let Some(mut terrain) = Terrain::new(world, FORBIDDEN) else {
        return false;
    };
    let buried = mob.in_wall() == Some(true);
    mob.reset_fall_distance();
    api.set_no_gravity(mob, buried && !drive.finishing);
    if drive.finishing {
        // The source's post-40 exit adds one real upward displacement and
        // a 0.35 motion impulse; a newly introduced obstruction still clips.
        if let Some(actual) = terrain.move_admitted(mob, [0., 1., 0.]) {
            let mut motion = view.motion;
            if actual[1] > 0. {
                motion[1] += 0.35;
            }
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..Default::default()
            });
        }
        if now.saturating_sub(drive.started) >= 5
            && let Ok(fx) = effects::require()
        {
            fx.play_entity_sound(world, mob.id(), STOP, SOUND_HOSTILE, 1., 1.);
        }
        forget(world, mob);
        return true;
    }

    let mut motion = if drive.surface {
        surface_control(view, drive.wanted)
    } else {
        move_control(
            view,
            drive.wanted,
            drive.speed,
            now.saturating_sub(drive.started),
        )
    };
    let at = Pos::from_coords(view.position);
    if !terrain.safe_dig(at) && !drive.surface {
        if terrain.diggable(at.offset(0, 1, 0)) {
            motion[1] += 0.1;
        }
        if terrain.diggable(at.offset(0, -1, 0)) {
            motion[1] -= 0.08;
        }
    }
    let Some(actual) = terrain.move_admitted(mob, motion) else {
        // Never substitute a teleport or unrestricted phasing. Refused
        // movement is held for the selector's next safe route/exit.
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.; 3],
            ..Default::default()
        });
        return true;
    };
    let yaw = if actual[0].abs() + actual[2].abs() > f64::EPSILON {
        -actual[0].atan2(actual[2]).to_degrees() as f32
    } else {
        view.yaw
    };
    mob.change(&EntityChange {
        mask: SET_MOTION | SET_YAW | SET_HEAD_YAW | SET_BODY_YAW,
        motion: actual,
        yaw,
        head_yaw: yaw,
        body_yaw: yaw,
        ..Default::default()
    });
    true
}

/// The released emergence impulse is upward when clear headroom exists;
/// use the same strength and damping toward the actual clear body-space
/// exit if an adjacent solid/forbidden ceiling blocks that direction.
fn surface_control(view: EntityView, wanted: [f64; 3]) -> [f64; 3] {
    let diff = delta(view.position, wanted);
    let distance = distance_squared(diff).sqrt();
    if distance <= f64::EPSILON {
        return [0.; 3];
    }
    std::array::from_fn(|i| (view.motion[i] + diff[i] * 0.3 / distance) * f64::from(0.7_f32))
}

fn move_control(view: EntityView, wanted: [f64; 3], speed: f64, digging_ticks: i64) -> [f64; 3] {
    let diff = delta(view.position, wanted);
    let distance = distance_squared(diff).sqrt();
    if distance <= f64::EPSILON {
        return view.motion;
    }
    let bury = if digging_ticks < 40 { 0.25 } else { 1. };
    std::array::from_fn(|i| {
        (view.motion[i] + diff[i] * speed * bury * 0.025 / distance) * f64::from(0.9_f32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_waypoint_uses_real_width_vertical_tolerance_and_forward_corner() {
        let node = Pos {
            x: 10,
            y: 10,
            z: 10,
        };
        assert!(waypoint_reached([11.2, 11., 10.5], node, None, 0.9));
        assert!(!waypoint_reached([9.4, 10., 10.5], node, None, 0.9));
        assert!(waypoint_reached(
            [11.6, 10., 10.5],
            node,
            Some(node.offset(1, 0, 0)),
            0.9
        ));
        assert!(!waypoint_reached(
            [9.4, 10., 10.5],
            node,
            Some(node.offset(1, 0, 0)),
            0.9
        ));
    }

    #[test]
    fn recovery_steers_toward_the_real_clearance_instead_of_a_solid_ceiling() {
        let view = EntityView {
            position: [4109.82, 204.1, 4106.7],
            ..Default::default()
        };
        let motion = surface_control(view, [4109.5, 204., 4106.5]);
        assert!(motion[0] < 0. && motion[1] < 0. && motion[2] < 0.);
        let up = surface_control(EntityView::default(), [0., 2., 0.]);
        assert!((up[1] - 0.3 * f64::from(0.7_f32)).abs() < 1.0e-8);
    }

    #[test]
    fn initial_burial_is_quarter_speed_until_the_released_threshold() {
        let view = EntityView::default();
        let early = move_control(view, [2., 0., 0.], 1., 39);
        let late = move_control(view, [2., 0., 0.], 1., 40);
        assert!((late[0] / early[0] - 4.).abs() < 1.0e-8);
    }
}
