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
                return self.issue_exit(world, mob, &mut terrain, at, now);
            }
            forget(world, mob);
            return false;
        };

        // The native route is allowed to change from beneath us as blocks
        // are placed or flooded. Recheck before every actual movement.
        while self.route.front().is_some_and(|node| {
            let point = waypoint(*node);
            distance_squared(delta(view.position, point)) < 0.16
        }) {
            self.route.pop_front();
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
            return self.issue_exit(world, mob, &mut terrain, at, now);
        }
        if self.route.is_empty() && now >= self.replan {
            self.replan = now + 8;
            if !self.choose(mob, &mut terrain, start, prey) && self.mode == Mode::Hunt && buried {
                // No traversable target column is not permission to phase
                // into the intervening tag. Recover through genuine air.
                self.emerge();
                return self.issue_exit(world, mob, &mut terrain, at, now);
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
        at: Pos,
        now: i64,
    ) -> bool {
        let Some(view) = mob.view() else { return false };
        if self.exit.is_some_and(|p| terrain.air(p) != Some(true)) {
            self.exit = None;
        }
        if self.exit.is_none() {
            self.exit = terrain.surface(at.offset(0, 1, 0));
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
        let [x, y, z] = view.motion;
        [x, y + 0.3, z].map(|component| component * f64::from(0.7_f32))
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
    fn initial_burial_is_quarter_speed_until_the_released_threshold() {
        let view = EntityView::default();
        let early = move_control(view, [2., 0., 0.], 1., 39);
        let late = move_control(view, [2., 0., 0.], 1., 40);
        assert!((late[0] / early[0] - 4.).abs() < 1.0e-8);
    }
}
