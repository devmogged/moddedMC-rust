//! Ignivorus's scripted leap, landing and recovery.
use super::*;
use crate::codex::traits::bonuses;
use moddedmc_api::{Pos, abi::heightmap, effects::ParticleOption};

const WINDUP: i32 = 20;
const ASCENT: i32 = 20;
const DESCENT: i32 = 10;
const RECOVERY: i64 = 18;
const FAILSAFE: i32 = 6;
const RINGS: [(f64, f64, u32); 3] = [(5.0, 10.0, 40), (10.0, 15.0, 60), (15.0, 20.0, 80)];

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct State {
    airborne: bool,
    grounded: i32,
    direction: [f64; 3],
    velocity: [f64; 3],
    pub(super) impact: bool,
    pub(super) recovery_until: i64,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Windup,
    Move,
    Land,
    Abort,
}

impl State {
    fn step(&mut self, age: i32, grounded: bool) -> Step {
        if age <= WINDUP {
            return Step::Windup;
        }
        if grounded {
            self.grounded += 1;
            if self.airborne {
                return Step::Land;
            }
            if self.grounded >= FAILSAFE {
                return Step::Abort;
            }
        } else {
            self.airborne = true;
            self.grounded = 0;
        }
        Step::Move
    }
}

fn height(tick: i32) -> f64 {
    if tick <= ASCENT {
        let remaining = 1.0 - f64::from(tick.max(0)) / f64::from(ASCENT);
        15.0 * (1.0 - remaining * remaining)
    } else {
        let progress = f64::from(tick - ASCENT) / f64::from(DESCENT);
        15.0 * (1.0 - progress * progress)
    }
}

fn arc_step(direction: [f64; 3], tick: i32) -> [f64; 3] {
    [
        direction[0] * 1.4,
        height(tick) - height(tick - 1),
        direction[2] * 1.4,
    ]
}

fn stop_motion(mob: Entity<'_>) {
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [0.0; 3],
        ..Default::default()
    });
}

pub(super) fn cancel(mob: Entity<'_>, s: &mut super::State) {
    if s.attack == Some(Attack::Leap) {
        stop_motion(mob);
    }
    s.leap = State::default();
}

pub(super) fn horizontal_direction(direction: [f64; 3]) -> Option<[f64; 3]> {
    let horizontal = [direction[0], 0.0, direction[2]];
    (length(horizontal) >= 0.001).then(|| unit(horizontal))
}

pub(super) fn initial_direction(aim: Option<[f64; 3]>, yaw: f32) -> [f64; 3] {
    aim.and_then(horizontal_direction)
        .unwrap_or_else(|| forward(yaw))
}

pub(super) fn start(s: &mut super::State, direction: [f64; 3]) {
    s.leap = State {
        direction,
        velocity: arc_step(direction, 1),
        ..Default::default()
    };
}

fn min_height(world: World<'_>) -> i32 {
    moddedmc_api::worldgen_lookup::require()
        .ok()
        .and_then(|lookup| lookup.height_bounds(world))
        .map_or(-64, |bounds| bounds.0)
}

fn impact_near_ground(world: World<'_>, at: [f64; 3]) -> bool {
    let pos = crate::flight::cell(at);
    world
        .surface_height(pos.x, pos.z, heightmap::MOTION_BLOCKING_NO_LEAVES)
        .filter(|y| *y > min_height(world))
        .is_some_and(|y| (0.0..=7.0).contains(&(at[1] - f64::from(y) - 1.0)))
}

/// Returns true when the leap ends. Only a landing causes damage and recovery.
pub(super) fn tick(
    world: World<'_>,
    mob: Entity<'_>,
    s: &mut super::State,
    view: EntityView,
) -> bool {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    stop_motion(mob);
    match s.leap.step(s.age, view.on_ground) {
        Step::Windup => false,
        Step::Move => {
            if !s.leap.impact
                && s.leap.airborne
                && s.leap.velocity[1] < -0.05
                && impact_near_ground(world, view.position)
            {
                crate::multipart::trigger(world, mob, "leap_impact");
                s.leap.impact = true;
            }
            if s.rider.is_some() {
                s.leap.direction = forward(view.yaw);
            }
            s.leap.velocity = arc_step(s.leap.direction, s.age - WINDUP);
            mob.move_by(s.leap.velocity);
            false
        }
        Step::Land => {
            slam(world, mob, view.position);
            tracked_sound(world, mob, view.position, "impact", 1.0, 1.0, 43);
            if !s.leap.impact {
                crate::multipart::trigger(world, mob, "leap_impact");
                s.leap.impact = true;
            }
            s.leap.recovery_until = now() + RECOVERY;
            s.locked_until = s.leap.recovery_until;
            s.phase_animation = None;
            true
        }
        Step::Abort => {
            s.leap = State::default();
            true
        }
    }
}

fn slam_bounds(at: [f64; 3], height: f64) -> ([f64; 3], [f64; 3]) {
    (
        add(at, [-20.0, -1.0, -20.0]),
        add(at, [20.0, height + 1.0, 20.0]),
    )
}

// The original leap queries every living entity intersecting this box.
fn slam_candidates(
    at: [f64; 3],
    height: f64,
    except: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    let (min, max) = slam_bounds(at, height);
    query(min, max, except, moddedmc_api::abi::ENTITY_NON_LIVING)
}

fn slam_target_allowed(attackable: Option<bool>, enemy: impl FnOnce() -> bool) -> bool {
    attackable == Some(true) && enemy()
}

fn slam_push(delta: [f64; 3]) -> [f64; 3] {
    let direction = if length(delta).powi(2) < 1.0e-4 {
        [0.0, 0.0, 1.0]
    } else {
        unit(delta)
    };
    [direction[0] * 5.5, 0.8, direction[2] * 5.5]
}

fn slam(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) {
    particles(world, at);
    let (Some(body), Some(entities)) = (mob.body(), ENTITIES.get()) else {
        return;
    };
    let candidates = slam_candidates(
        at,
        body.max[1] - body.min[1],
        mob.id(),
        |min, max, except, exclude| entities.entities_matching(world, min, max, except, exclude),
    );
    for id in candidates {
        entities.with_entity(world, id, |target| {
            if !slam_target_allowed(target.is_attackable(), || {
                abilities::enemy(world, mob, target)
            }) {
                return;
            }
            let Some(view) = target.view() else { return };
            target.hurt_by(
                mob.id(),
                "minecraft:mob_attack",
                bonuses(world, mob).physical(
                    target,
                    crate::dragon_config::damage("ignivorus", "leap_slam", 50.0),
                ),
            );
            let motion = target.view().map_or(view.motion, |v| v.motion);
            target.change(&EntityChange {
                mask: SET_MOTION,
                motion: add(motion, slam_push(sub(view.position, at))),
                ..Default::default()
            });
        });
    }
}

fn particles(world: World<'_>, at: [f64; 3]) {
    let (Some(content), Some(effects)) = (crate::CONTENT.get(), EFFECTS.get()) else {
        return;
    };
    let Some(dirt) = content.state("minecraft:dirt") else {
        return;
    };
    let random = || crate::ai::random(1 << 24) as f64 / (1 << 24) as f64;
    let min_y = min_height(world);
    let top = crate::flight::cell(at).y;
    for (lo, hi, count) in RINGS {
        for _ in 0..count {
            let angle = random() * std::f64::consts::TAU;
            let radius = lo + random() * (hi - lo);
            let x = at[0] + angle.cos() * radius;
            let z = at[2] + angle.sin() * radius;
            let ground = (min_y + 1..=top).rev().find(|&y| {
                let pos = Pos {
                    x: x as i32,
                    y,
                    z: z as i32,
                };
                world.block_solid(pos) == Some(true)
                    && world.fluid_id(pos).as_deref() == Some("minecraft:empty")
            });
            if let Some(y) = ground {
                for _ in 0..6 {
                    effects.particles_with_options(
                        world,
                        "minecraft:block",
                        [x, f64::from(y) + 1.02, z],
                        [
                            (random() - 0.5) * 0.9,
                            0.25 + random() * 0.85,
                            (random() - 0.5) * 0.9,
                        ],
                        1.0,
                        0,
                        ParticleOption::Block(dirt),
                        None,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{slam_candidates, slam_target_allowed};

    #[test]
    fn slam_query_keeps_the_box_and_all_returned_living_candidates() {
        let ids: Vec<_> = (1000..1300).collect();
        let actual = slam_candidates([3.0, 64.0, -5.0], 8.0, 42, |min, max, except, exclude| {
            assert_eq!(min, [-17.0, 63.0, -25.0]);
            assert_eq!(max, [23.0, 73.0, 15.0]);
            assert_eq!(except, 42);
            assert_eq!(exclude, moddedmc_api::abi::ENTITY_NON_LIVING);
            ids.clone()
        });
        assert_eq!(actual, ids);
    }

    #[test]
    fn slam_requires_attackable_and_the_existing_enemy_filter() {
        let unused_enemy = || panic!("unattackable or unreadable target must be skipped");
        assert!(!slam_target_allowed(Some(false), unused_enemy));
        assert!(!slam_target_allowed(None, unused_enemy));
        assert!(!slam_target_allowed(Some(true), || false));
        assert!(slam_target_allowed(Some(true), || true));
    }
}
