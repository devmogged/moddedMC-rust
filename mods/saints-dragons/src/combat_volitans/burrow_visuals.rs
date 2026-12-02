//! Noninteractive terrain displays for Volitans' burrow effects.
use super::{add, cell, length_squared, offset};
use moddedmc_api::{
    InterfaceUnavailable,
    block_displays::{BlockDisplay, BlockDisplays},
    content::World,
    tick_count,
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
    Mound,
    Falling {
        velocity: [f64; 3],
        grounded: bool,
        lifetime: u64,
    },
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
    display.translation[1] = match kind {
        Kind::Ground => -18.0 / 16.0,
        Kind::Mound => -53.0 / 16.0,
        Kind::Falling { .. } => 0.0,
    };
    if let Some(id) = displays.spawn(world, state, &display) {
        ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_default()
            .entry(dimension)
            .or_default()
            .push(Debris {
                id,
                start: tick_count(),
                display,
                kind,
            });
    }
}

pub(super) fn ground(world: World<'_>, state: u32, center: [f64; 3], movement: [f64; 3]) {
    let yaw = movement[2].atan2(movement[0]).to_degrees() - 90.0;
    let (s, c) = yaw.to_radians().sin_cos();
    for x in [-3.375, 3.375] {
        for z in [-1.75, -0.9375, 0.0, 0.9375, 1.8125] {
            spawn(
                world,
                state,
                add(center, [x * c - z * s, 0.0, x * s + z * c]),
                -yaw,
                Kind::Ground,
            );
        }
    }
}

pub(super) fn mound(world: World<'_>, state: u32, center: [f64; 3], yaw: f32) {
    // Stock block displays reproduce the terrain pillars, not GeckoLib's translucent ground plane.
    for i in 0..8 {
        let angle = f64::from(yaw).to_radians() + f64::from(i) * std::f64::consts::TAU / 8.0;
        let (s, c) = angle.sin_cos();
        for height in 0..3 {
            spawn(
                world,
                state,
                add(center, [c * 4.0, f64::from(height), s * 4.0]),
                -angle.to_degrees(),
                Kind::Mound,
            );
        }
        for (radius, height) in [(3.3, 0.0), (3.8, 0.4), (4.3, 0.0), (3.6, -0.25)] {
            let angle = angle + std::f64::consts::PI / 8.0;
            spawn(
                world,
                state,
                add(center, [angle.cos() * radius, height, angle.sin() * radius]),
                -angle.to_degrees(),
                Kind::Mound,
            );
        }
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
    let progress = if age < 9 {
        age as f32 / 9.0
    } else if age < 18 {
        1.0
    } else if age < 26 {
        (26 - age) as f32 / 8.0
    } else {
        return None;
    };
    Some(-18.0 / 16.0 * (1.0 - progress))
}

fn mound_height(age: u64) -> Option<f32> {
    if age >= 38 {
        return None;
    }
    let progress = (age as f32 / 8.0).min(1.0);
    Some(-53.0 / 16.0 * (1.0 - progress))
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
        let age = tick_count().saturating_sub(debris.start);
        let keep = match &mut debris.kind {
            Kind::Ground => ground_height(age).is_some_and(|height| {
                debris.display.translation[1] = height;
                true
            }),
            Kind::Mound => mound_height(age).is_some_and(|height| {
                debris.display.translation[1] = height;
                if age >= 26 {
                    let scale = (38 - age) as f32 / 12.0;
                    debris.display.scale = [scale; 3];
                }
                true
            }),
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
        assert_eq!(mound_height(38), None);
        assert_eq!(falling_velocity([0.4, 0.5, 0.0]), [0.4, 0.46, 0.0]);
    }
}
