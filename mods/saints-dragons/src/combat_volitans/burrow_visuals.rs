//! Noninteractive terrain displays for Volitans' burrow effects.
use super::{add, cell, length_squared, offset};
use crate::visuals::display_tick;
use moddedmc_api::{
    InterfaceUnavailable,
    block_displays::{BlockDisplay, BlockDisplays},
    content::World,
};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

static DISPLAYS: OnceLock<BlockDisplays> = OnceLock::new();
static ACTIVE: Mutex<Option<HashMap<&'static str, Vec<Debris>>>> = Mutex::new(None);

struct Debris {
    id: i32,
    start: u64,
    display: BlockDisplay,
    kind: Kind,
}

enum Kind {
    Ground,
    Mound {
        local_height: f32,
    },
    Falling {
        velocity: [f64; 3],
        grounded: bool,
        lifetime: u64,
    },
}

const GROUND_HOLD: u64 = 18;
const GROUND_DESPAWN: u64 = 9;
const MOUND_LIFETIME: u64 = 38;
const MOUND_FADE: u64 = 12;

// The release animation keys are spaced at 24 frames per second.
const GROUND_RISE: [f32; 11] = [
    -18.0, -16.85, -15.26, -13.36, -11.23, -9.0, -6.77, -4.64, -2.74, -1.15, 0.0,
];
const MOUND_RISE: [f32; 11] = [
    -53.0, -42.01, -25.94, -9.9, 1.0, 4.7, 2.3, 0.0, -0.07, -0.04, 0.0,
];
const MOUND_STRETCH: [f32; 11] = [
    1.0, 1.068, 1.1688, 1.2602, 1.3, 1.2333, 1.1, 1.0, 0.9778, 0.9889, 1.0,
];

fn sample(keys: &[f32; 11], age: u64, reverse: bool) -> f32 {
    let frame = (age as f32 * 24.0 / 20.0).min(10.0);
    let frame = if reverse { 10.0 - frame } else { frame };
    let i = frame.floor() as usize;
    let fraction = frame - i as f32;
    keys[i] + (keys[(i + 1).min(10)] - keys[i]) * fraction
}

// Block displays transform around their minimum corner. Keep their centre fixed
// through the release's yaw, vertical stretch and fade.
fn centered(display: &mut BlockDisplay, height: f32) {
    let [_, s, _, c] = display.rotation;
    let [x, y, z] = display.scale.map(|v| v * 0.5);
    let cos = c * c - s * s;
    let sin = 2.0 * s * c;
    display.translation = [-cos * x - sin * z, height - y, sin * x - cos * z];
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = DISPLAYS.set(moddedmc_api::block_displays::require()?);
    Ok(())
}

fn spawn(world: World<'_>, state: u32, position: [f64; 3], yaw: f64, kind: Kind) {
    let (Some(displays), Some(dimension)) = (DISPLAYS.get(), world.dimension_id()) else {
        return;
    };
    let (sin, cos) = (yaw.to_radians() * 0.5).sin_cos();
    let mut display = BlockDisplay {
        position,
        translation: [-0.5, 0.0, -0.5],
        rotation: [0.0, sin as f32, 0.0, cos as f32],
        scale: [1.0; 3],
        transform_interpolation: 1,
        position_interpolation: 1,
        brightness: -1,
    };
    match kind {
        Kind::Ground => centered(&mut display, GROUND_RISE[0] / 16.0),
        Kind::Mound { .. } => centered(&mut display, MOUND_RISE[0] / 16.0),
        Kind::Falling { .. } => {}
    }
    if let Some(id) = displays.spawn(world, state, &display) {
        ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_default()
            .entry(dimension)
            .or_default()
            .push(Debris {
                id,
                start: display_tick(world),
                display,
                kind,
            });
    }
}

pub(super) fn ground(world: World<'_>, state: u32, center: [f64; 3], movement: [f64; 3]) {
    let yaw = movement[2].atan2(movement[0]).to_degrees() - 90.0;
    let (s, c) = yaw.to_radians().sin_cos();
    for side in [-1.0, 1.0] {
        // GroundChunkRenderer draws a full block at each model cube centre.
        for (x, y, z) in [
            (54.0, 5.25, -28.0),
            (55.0, 4.0, -15.0),
            (54.0, 8.0, 0.0),
            (53.0, 4.0, 15.0),
            (54.0, 5.25, 29.0),
        ] {
            let x = x * side / 16.0;
            let z = z / 16.0;
            spawn(
                world,
                state,
                add(center, [x * c - z * s, y / 16.0, x * s + z * c]),
                -yaw,
                Kind::Ground,
            );
        }
    }
}

pub(super) fn mound(world: World<'_>, state: u32, center: [f64; 3], yaw: f32) {
    // shortcut: the translucent ground plane needs a textured companion mesh;
    // block displays reproduce the 56 terrain cubes and their animated transforms.
    mound_pieces(|p, rotation| {
        let (s, c) = f64::from(yaw).to_radians().sin_cos();
        let [x, y, z] = p.map(|v| v / 16.0);
        spawn(
            world,
            state,
            add(center, [x * c - z * s, y, x * s + z * c]),
            -f64::from(yaw) - rotation,
            Kind::Mound {
                local_height: y as f32 - 0.5,
            },
        );
    });
}

// Model cube centres and parent-bone pivots, in model pixels. GeckoLib mirrors X.
fn mound_pieces(mut emit: impl FnMut([f64; 3], f64)) {
    let mut group = |pivot: [f64; 2], yaw: f64, cubes: &[[f64; 3]]| {
        let (s, c) = yaw.to_radians().sin_cos();
        for &[x, y, z] in cubes {
            let dx = x - pivot[0];
            let dz = z - pivot[1];
            emit(
                [-pivot[0] - dx * c - dz * s, y, pivot[1] - dx * s + dz * c],
                yaw,
            );
        }
    };
    for (yaw, z) in [
        (130.0, [-50.0, 66.0, 68.0, -51.0, -48.0, 65.0]),
        (0.0, [66.0, -50.0, 64.0, -52.0, -48.0, 67.0]),
        (-90.0, [-50.0, 66.0, -52.0, 67.0, 71.0, -47.0]),
        (-135.0, [-50.0, 66.0, -52.0, 64.0, 68.0, -48.0]),
    ] {
        let cubes = std::array::from_fn::<_, 6, _>(|i| [0.0, 8.0 + 16.0 * (i / 2) as f64, z[i]]);
        group([0.0, 8.0], yaw, &cubes);
    }
    for (pivot, yaw, cubes) in [
        (
            [-49.75, 26.0],
            -42.5,
            [
                [-45.0, 7.0, 30.0],
                [-53.0, 14.0, 22.0],
                [-61.0, 7.0, 22.0],
                [-40.0, 4.0, 30.0],
            ],
        ),
        (
            [-25.0, 54.0],
            0.0,
            [
                [-25.0, 14.0, 54.0],
                [-17.0, 7.0, 62.0],
                [-33.0, 7.0, 54.0],
                [-12.0, 4.0, 62.0],
            ],
        ),
        (
            [-54.75, -5.0],
            -82.5,
            [
                [-50.0, 7.0, -1.0],
                [-61.0, 14.0, -6.0],
                [-70.0, 7.0, -11.0],
                [-45.0, 4.0, -1.0],
            ],
        ),
        (
            [-18.75, -45.0],
            -120.0,
            [
                [-14.0, 7.0, -41.0],
                [-22.0, 14.0, -49.0],
                [-30.0, 7.0, -49.0],
                [-9.0, 4.0, -41.0],
            ],
        ),
        (
            [27.25, -45.0],
            -170.0,
            [
                [32.0, 7.0, -41.0],
                [24.0, 14.0, -49.0],
                [16.0, 7.0, -52.0],
                [41.0, 4.0, -38.0],
            ],
        ),
        (
            [51.25, -14.0],
            145.0,
            [
                [56.0, 7.0, -10.0],
                [48.0, 14.0, -18.0],
                [40.0, 7.0, -21.0],
                [65.0, 4.0, -7.0],
            ],
        ),
        (
            [51.25, 29.0],
            110.0,
            [
                [56.0, 7.0, 33.0],
                [48.0, 14.0, 25.0],
                [40.0, 7.0, 22.0],
                [65.0, 4.0, 36.0],
            ],
        ),
        (
            [15.25, 62.0],
            42.5,
            [
                [20.0, 7.0, 66.0],
                [12.0, 14.0, 58.0],
                [4.0, 7.0, 55.0],
                [34.0, 4.0, 70.0],
            ],
        ),
    ] {
        group(pivot, yaw, &cubes);
    }
}

pub(crate) fn falling(world: World<'_>, state: u32, position: [f64; 3], velocity: [f64; 3]) {
    timed_falling(world, state, position, velocity, 48);
}

pub(crate) fn timed_falling(
    world: World<'_>,
    state: u32,
    position: [f64; 3],
    velocity: [f64; 3],
    lifetime: u64,
) {
    spawn(
        world,
        state,
        position,
        0.0,
        Kind::Falling {
            velocity,
            grounded: false,
            lifetime,
        },
    );
}

pub(super) fn chunk_due(age: u64, previous: Option<[f64; 3]>, center: [f64; 3]) -> bool {
    age.is_multiple_of(6) && previous.is_none_or(|p| length_squared(offset(p, center)) >= 2.25)
}

fn ground_height(age: u64) -> Option<f32> {
    // The first despawn tick is counted at age 18, so removal is at 26.
    (age < GROUND_HOLD + GROUND_DESPAWN - 1).then(|| {
        if age < GROUND_HOLD {
            sample(&GROUND_RISE, age, false) / 16.0
        } else {
            sample(&GROUND_RISE, age - GROUND_HOLD, true) / 16.0
        }
    })
}

fn mound_frame(age: u64) -> Option<(f32, f32, f32)> {
    (age < MOUND_LIFETIME).then(|| {
        let opacity = ((MOUND_LIFETIME - age) as f32 / MOUND_FADE as f32).min(1.0);
        (
            sample(&MOUND_RISE, age, false) / 16.0,
            sample(&MOUND_STRETCH, age, false),
            opacity,
        )
    })
}

fn falling_velocity(mut velocity: [f64; 3]) -> [f64; 3] {
    velocity[1] -= 0.04;
    velocity
}

pub(crate) fn tick(world: World<'_>) {
    let (Some(displays), Some(dimension)) = (DISPLAYS.get(), world.dimension_id()) else {
        return;
    };
    let mut lock = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(active) = lock.as_mut().and_then(|all| all.get_mut(dimension)) else {
        return;
    };
    active.retain_mut(|debris| {
        let age = display_tick(world).saturating_sub(debris.start);
        let keep = match &mut debris.kind {
            Kind::Ground => ground_height(age).is_some_and(|height| {
                centered(&mut debris.display, height);
                true
            }),
            Kind::Mound { local_height } => {
                mound_frame(age).is_some_and(|(height, stretch, opacity)| {
                    debris.display.scale = [opacity, stretch * opacity, opacity];
                    centered(
                        &mut debris.display,
                        height + *local_height * (stretch - 1.0),
                    );
                    true
                })
            }
            Kind::Falling {
                velocity,
                grounded,
                lifetime,
            } => {
                if age > *lifetime || (*grounded && age > 20) {
                    false
                } else {
                    if !*grounded {
                        let step = falling_velocity(*velocity);
                        let next = add(debris.display.position, step);
                        if step[1] < 0.0
                            && world
                                .collision_shape(cell(next))
                                .is_some_and(|boxes| !boxes.is_empty())
                        {
                            *grounded = true;
                        } else {
                            debris.display.position = next;
                            *velocity = step.map(|v| v * 0.98);
                        }
                    }
                    true
                }
            }
        };
        if !keep {
            displays.remove(world, debris.id);
            false
        } else {
            displays.update(world, debris.id, &debris.display)
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terrain_timing_and_spacing() {
        assert!(chunk_due(6, None, [0.0; 3]));
        assert!(!chunk_due(7, None, [0.0; 3]));
        assert!(!chunk_due(12, Some([0.0; 3]), [1.49, 0.0, 0.0]));
        assert!(chunk_due(12, Some([0.0; 3]), [1.5, 0.0, 0.0]));
        assert_eq!(ground_height(18), Some(0.0));
        assert_eq!(ground_height(26), None);
        assert_eq!(mound_frame(38), None);
        assert_eq!(falling_velocity([0.4, 0.5, 0.0]), [0.4, 0.46, 0.0]);
    }

    #[test]
    fn release_animation_keys_and_lifetime() {
        assert_eq!(ground_height(0), Some(-18.0 / 16.0));
        assert_eq!(ground_height(5), Some(-6.77 / 16.0));
        assert_eq!(ground_height(9), Some(0.0));
        assert_eq!(ground_height(23), Some(-11.23 / 16.0));
        assert!(ground_height(25).is_some());
        assert_eq!(mound_frame(0), Some((-53.0 / 16.0, 1.0, 1.0)));
        assert_eq!(mound_frame(5), Some((2.3 / 16.0, 1.1, 1.0)));
        assert_eq!(mound_frame(26), Some((0.0, 1.0, 1.0)));
        assert_eq!(mound_frame(32), Some((0.0, 1.0, 0.5)));
        assert!(mound_frame(37).is_some());
    }

    #[test]
    fn mound_uses_all_release_cube_centres() {
        let mut pieces = Vec::new();
        mound_pieces(|p, yaw| pieces.push((p, yaw)));
        assert_eq!(pieces.len(), 56);
        assert!(pieces.contains(&([0.0, 8.0, 66.0], 0.0)));
        assert!(pieces.contains(&([25.0, 14.0, 54.0], 0.0)));
    }
}
