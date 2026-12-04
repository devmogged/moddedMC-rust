//! Sunbird beacon search and flight goal (EntitySunbird.java).
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{EntityChange, goal_control, goal_phase, heightmap},
    content::{self, World},
    entities::{self, Entity},
    mob_ai::{self, Goal},
    world_points,
};
use serde::{Deserialize, Serialize};

use super::{pack6a::SUNBIRD, random};

pub const FLY: u64 = 0x11fa_9749_4bdc_1141;
const KEY: &str = "alexsmobs:sunbird_flight";
const BEACON: &str = "minecraft:beacon";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    beacon: Option<[i32; 3]>,
    target: Option<[i32; 3]>,
    clockwise: bool,
    search_after: i32,
    last_age: i32,
}

impl State {
    fn load(bird: Entity<'_>, age: i32) -> Self {
        let mut state = bird
            .data(KEY)
            .and_then(|bytes| fastnbt::from_bytes::<Self>(&bytes).ok())
            .unwrap_or_default();
        if state.search_after == 0 || state.last_age > age {
            state.search_after = 50;
            state.clockwise = random(2) == 0;
            state.target = None;
        }
        state
    }

    fn save(&mut self, bird: Entity<'_>, age: i32) {
        self.last_age = age;
        if let Ok(bytes) = fastnbt::to_bytes(self) {
            bird.set_data(KEY, &bytes);
        }
    }
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ai = mob_ai::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    moddedmc_api::mobs::require_physics()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .configure(reg, SUNBIRD, travel)?;
    ai.replace_goals(reg, SUNBIRD)?;
    ai.add_goal(
        reg,
        &Goal {
            kind: SUNBIRD,
            key: FLY,
            priority: 3,
            controls: goal_control::MOVE,
        },
    )
}

fn travel(world: World<'_>, bird: Entity<'_>, input: [f64; 3]) -> bool {
    let (Ok(physics), Some(view), Some((water, _, lava))) = (
        moddedmc_api::mobs::require_physics(),
        bird.view(),
        bird.water_contact(),
    ) else {
        return false;
    };
    let (speed, drag) = if water {
        (0.02_f32, 0.8_f32)
    } else if lava {
        (0.02, 0.5)
    } else {
        let ground = pos([
            view.position[0] as i32,
            (view.position[1] - 1.) as i32,
            view.position[2] as i32,
        ]);
        let friction = if view.on_ground {
            physics.block_slipperiness(world, ground).unwrap_or(0.6)
        } else {
            1.
        };
        (0.2, 0.91 * friction)
    };
    if !physics.move_relative(bird, input, f64::from(speed)) {
        return false;
    }
    if let Some(moving) = bird.view() {
        bird.move_by(moving.motion);
        if let Some(moved) = bird.view() {
            bird.change(&EntityChange {
                mask: entities::SET_MOTION,
                motion: moved.motion.map(|v| v * f64::from(drag)),
                ..Default::default()
            });
        }
    }
    true
}

pub fn search(world: World<'_>, bird: Entity<'_>, age: i32) {
    if age <= 1
        && let Ok(goals) = mob_ai::require_goal_control()
    {
        use moddedmc_api::abi::native_goal_kind;
        goals.add(
            bird,
            native_goal_kind::LOOK_AT_ENTITY,
            4,
            32.,
            "minecraft:player",
        );
        goals.add(bird, native_goal_kind::LOOK_AROUND, 5, 1., "");
    }
    let mut state = State::load(bird, age);
    if age < state.search_after {
        if state.last_age == 0 || state.last_age > age {
            state.save(bird, age);
        }
        return;
    }
    let (Some(view), Ok(points)) = (bird.view(), world_points::require()) else {
        return;
    };
    let center = pos(view.position.map(|axis| axis.floor() as i32));
    let active = |p| {
        points
            .beacon_beam(world, p)
            .is_some_and(|beam| !beam.is_empty())
    };
    let previous = state.beacon.map(pos);
    let next = closest_beacon(
        points.points(world, BEACON, center, 64).unwrap_or_default(),
        view.position,
        active,
    )
    .or_else(|| previous.filter(|&p| active(p)));
    if next != previous {
        state.target = None;
    }
    state.beacon = next.map(|p| [p.x, p.y, p.z]);
    state.search_after = age.saturating_add(100 + random(200) as i32);
    state.save(bird, age);
}

fn closest_beacon(
    positions: Vec<Pos>,
    from: [f64; 3],
    active: impl Fn(Pos) -> bool,
) -> Option<Pos> {
    let mut best = None;
    let mut best_distance = f64::INFINITY;
    for p in positions {
        let distance = distance_squared(from, [f64::from(p.x), f64::from(p.y), f64::from(p.z)]);
        if distance < best_distance && active(p) {
            best_distance = distance;
            best = Some(p);
        }
    }
    best
}

pub fn goal(phase: u32, world: World<'_>, bird: Entity<'_>) -> bool {
    let (Some(view), Some(age), Some(body)) = (bird.view(), bird.age(), bird.body()) else {
        return false;
    };
    let mut state = State::load(bird, age);
    let target = state.target.map(block_center);
    match phase {
        goal_phase::CAN_START => true,
        goal_phase::CONTINUE => target.is_some_and(|point| {
            distance_squared(view.position, point) > 2.4
                && bird.horizontal_collision() != Some(true)
        }),
        goal_phase::STOP => {
            if state.target.take().is_some() {
                state.save(bird, age);
            }
            false
        }
        goal_phase::START | goal_phase::TICK => {
            let mut changed = false;
            if state.beacon.is_some() && random(100) == 0 {
                state.clockwise = random(2) == 0;
                changed = true;
            }
            let Some(target) = target.or_else(|| {
                let point = if let Some(beacon) = state.beacon {
                    let point = orbit_waypoint(beacon, age, state.clockwise, random(2) as i32);
                    is_air(world, pos(point)).then_some(point)
                } else {
                    wander_waypoint(world, bird, view.position, view.body_yaw)
                }?;
                state.target = Some(point);
                changed = true;
                Some(block_center(point))
            }) else {
                if changed {
                    state.save(bird, age);
                }
                return true;
            };
            if phase == goal_phase::START {
                if changed {
                    state.save(bird, age);
                }
                return true;
            }
            let delta: [f64; 3] = std::array::from_fn(|i| target[i] - view.position[i]);
            let distance = distance_squared(view.position, target).sqrt();
            let size = (0..3).map(|i| body.max[i] - body.min[i]).sum::<f64>() / 3.;
            let speed = if state.beacon.is_some() { 0.8 } else { 1.0 };
            if distance < size || distance * distance < 2.5 {
                state.target = None;
                changed = true;
            }
            let damp = distance < size || distance == 0.;
            let motion = if damp {
                view.motion.map(|axis| axis * 0.5)
            } else {
                std::array::from_fn(|i| view.motion[i] + delta[i] * speed * 0.05 / distance)
            };
            let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
            bird.change(&EntityChange {
                mask: if damp {
                    entities::SET_MOTION
                } else {
                    entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW
                },
                motion,
                yaw,
                body_yaw: yaw,
                ..Default::default()
            });
            if changed {
                state.save(bird, age);
            }
            true
        }
        _ => false,
    }
}

fn orbit_waypoint(beacon: [i32; 3], age: i32, clockwise: bool, rise: i32) -> [i32; 3] {
    let angle = 9.0_f32.to_radians() * (if clockwise { -age } else { age }) as f32;
    [
        (f64::from(beacon[0]) + 5. * f64::from(angle.sin())) as i32,
        beacon[1] + 2 + rise,
        (f64::from(beacon[2]) + 5. * f64::from(angle.cos())) as i32,
    ]
}

fn wander_waypoint(
    world: World<'_>,
    bird: Entity<'_>,
    from: [f64; 3],
    yaw: f32,
) -> Option<[i32; 3]> {
    let radius = -9.45 - random(24) as f64;
    let sign = if random(2) == 0 { -1. } else { 1. };
    let angle = f64::from(yaw.to_radians()) + 3.15 + rand_fraction() * sign;
    let x = (from[0] + radius * (std::f64::consts::PI + angle).sin()) as i32;
    let z = (from[2] + radius * angle.cos()) as i32;
    let ground = world.surface_height(x, z, heightmap::MOTION_BLOCKING_NO_LEAVES)?;
    let y = if from[1] as i32 - ground > 16 {
        (230 + random(40) as i32).max(ground) - ground
    } else {
        from[1] as i32 + random(16) as i32 + 1
    };
    let point = [x, y, z];
    let target = block_center(point);
    let eye = [from[0], from[1] + bird.eye_height()?, from[2]];
    (distance_squared(from, target) > 6.
        && world.raycast(eye, target, Some(bird.id()))?.0.is_none())
    .then_some(point)
}

fn rand_fraction() -> f64 {
    random(1 << 24) as f64 / f64::from(1 << 24)
}

fn is_air(world: World<'_>, pos: Pos) -> bool {
    let mut state = [0];
    world.read(&[pos], &mut state)
        && content::require()
            .ok()
            .and_then(|table| table.describe_state(state[0]))
            .is_some_and(|name| {
                matches!(
                    name.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
}

const fn pos([x, y, z]: [i32; 3]) -> Pos {
    Pos { x, y, z }
}

fn block_center(point: [i32; 3]) -> [f64; 3] {
    point.map(|axis| f64::from(axis) + 0.5)
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_beacon_selection_and_orbit_waypoints() {
        let first = pos([1, 0, 0]);
        let second = pos([3, 0, 0]);
        let third = pos([6, 0, 0]);
        assert_eq!(
            closest_beacon(vec![first, third, second], [0.; 3], |p| p != first),
            Some(second)
        );
        assert_eq!(orbit_waypoint([0, 70, 0], 0, false, 0), [0, 72, 5]);
        assert_eq!(orbit_waypoint([0, 70, 0], 10, false, 1), [5, 73, 0]);
        assert_eq!(orbit_waypoint([0, 70, 0], 10, true, 1), [-5, 73, 0]);
    }
}
