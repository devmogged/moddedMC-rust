//! Potato Cannon muzzle offsets and the projectile's pre-move tick.

use crate::belt_movement::normalize;

use super::projectile_type::ProjectileType;

pub(super) struct Launch {
    pub origin: [f64; 3],
    pub velocity: [f64; 3],
}

pub(super) fn launch(
    eye: [f64; 3],
    yaw: f32,
    pitch: f32,
    main_hand: bool,
    right_arm: bool,
    projectile: &ProjectileType,
) -> Launch {
    let (yaw_sin, yaw_cos) = f64::from(-yaw).to_radians().sin_cos();
    let (pitch_sin, pitch_cos) = f64::from(-pitch).to_radians().sin_cos();
    let flip = if main_hand == right_arm { -1.0 } else { 1.0 };

    // ShootableGadgetItemMethods.getGunBarrelVec rotates around X, then Y.
    let rotate = |[x, y, z]: [f64; 3]| {
        let x = flip * x;
        let pitch_z = z * pitch_cos - y * pitch_sin;
        [
            x * yaw_cos + pitch_z * yaw_sin,
            y * pitch_cos + z * pitch_sin,
            pitch_z * yaw_cos - x * yaw_sin,
        ]
    };
    let offset = rotate([0.75, f64::from(-0.15_f32), 1.5]);
    let correction = rotate([f64::from(-0.05_f32), 0.0, 0.0]);
    let look = [yaw_sin * pitch_cos, pitch_sin, yaw_cos * pitch_cos];
    Launch {
        origin: std::array::from_fn(|axis| eye[axis] + offset[axis]),
        velocity: normalize(std::array::from_fn(|axis| look[axis] + correction[axis]))
            .map(|axis| axis * 2.0 * f64::from(projectile.velocity_multiplier)),
    }
}

/// Gravity precedes drag, even on the first tick after firing or loading.
pub(super) fn advance(velocity: [f64; 3], projectile: &ProjectileType) -> [f64; 3] {
    let [x, y, z] = velocity;
    let gravity = 0.05 * f64::from(projectile.gravity_multiplier);
    [x, y - gravity, z].map(|axis| axis * f64::from(projectile.drag))
}

/// Rotate each pellet's XY offset into the plane perpendicular to the shot.
pub(super) fn spray(
    motion: [f64; 3],
    split: i32,
    mut next_float: impl FnMut() -> f32,
) -> Vec<[f64; 3]> {
    let azimuth = 360.0 * next_float();
    if split <= 1 {
        return vec![motion];
    }
    let forward = normalize(motion);
    let vertical = forward[1];
    let up = if vertical.abs() > 0.999 {
        [0.0, 0.0, vertical.signum()]
    } else {
        [0.0, 1.0, 0.0]
    };
    let right = normalize(cross(forward, up));
    let up = normalize(cross(right, forward));
    let step = 360.0 / split as f32;
    (0..split)
        .map(|index| {
            let angle = azimuth + index as f32 * step + 40.0 * (next_float() - 0.5);
            let (sin, cos) = f64::from(angle).to_radians().sin_cos();
            std::array::from_fn(|axis| {
                motion[axis] - 0.1 * sin * right[axis] + 0.1 * cos * up[axis]
            })
        })
        .collect()
}

fn cross([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}
