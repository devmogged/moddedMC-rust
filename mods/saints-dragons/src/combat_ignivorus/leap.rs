//! Ignivorus's scripted leap, landing and recovery.
use super::*;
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

#[test]
fn initial_leap_direction_uses_rider_look_and_vertical_fallback() {
    let direction = initial_direction(Some([3.0, 4.0, 4.0]), 0.0);
    assert!((direction[0] - 0.6).abs() < 1e-9);
    assert!(direction[1].abs() < 1e-9);
    assert!((direction[2] - 0.8).abs() < 1e-9);
    let fallback = initial_direction(Some([0.0, 1.0, 0.0]), 90.0);
    assert!((fallback[0] + 1.0).abs() < 1e-9);
    assert!(fallback[2].abs() < 1e-9);
    assert!(horizontal_direction([0.0001, 8.0, 0.0]).is_none());
}

fn slam_bounds(at: [f64; 3], height: f64) -> ([f64; 3], [f64; 3]) {
    (
        add(at, [-20.0, -1.0, -20.0]),
        add(at, [20.0, height + 1.0, 20.0]),
    )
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
    let (min, max) = slam_bounds(at, body.max[1] - body.min[1]);
    for id in entities.entities_in(world, min, max, mob.id()) {
        entities.with_entity(world, id, |target| {
            if !abilities::enemy(world, mob, target) {
                return;
            }
            let Some(view) = target.view() else { return };
            target.hurt_by(
                mob.id(),
                "minecraft:mob_attack",
                crate::dragon_config::damage("ignivorus", "leap_slam", 50.0),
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
    use super::*;

    #[test]
    fn arc_covers_forty_two_blocks_and_rises_fifteen() {
        let steps: Vec<_> = (1..=30).map(|t| arc_step([0.0, 0.0, 1.0], t)).collect();
        assert!((steps.iter().map(|v| v[2]).sum::<f64>() - 42.0).abs() < 1e-9);
        assert!((steps[..20].iter().map(|v| v[1]).sum::<f64>() - 15.0).abs() < 1e-9);
        assert!((steps.iter().map(|v| v[1]).sum::<f64>()).abs() < 1e-9);
    }

    #[test]
    fn damage_requires_airborne_then_grounded_and_stalled_launch_aborts() {
        let mut s = State::default();
        assert_eq!(s.step(20, true), Step::Windup);
        assert_eq!(s.step(21, true), Step::Move);
        assert_eq!(s.step(22, false), Step::Move);
        assert_eq!(s.step(23, true), Step::Land);
        let mut s = State::default();
        for age in 21..26 {
            assert_eq!(s.step(age, true), Step::Move);
        }
        assert_eq!(s.step(26, true), Step::Abort);
        assert_eq!(RECOVERY, 18);
    }

    #[test]
    fn slam_uses_box_and_additive_normalized_push() {
        assert_eq!(
            slam_bounds([1.0, 2.0, 3.0], 8.0),
            ([-19.0, 1.0, -17.0], [21.0, 11.0, 23.0])
        );
        assert_eq!(slam_push([0.0; 3]), [0.0, 0.8, 5.5]);
        let push = slam_push([0.0, 4.0, 3.0]);
        assert_eq!(push[..2], [0.0, 0.8]);
        assert!((push[2] - 3.3).abs() < 1e-9);
        assert_eq!(RINGS.iter().map(|r| r.2 * 6).sum::<u32>(), 1080);
    }
}
