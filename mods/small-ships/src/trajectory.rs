//! Viewer-only cannon trajectory based on the same drag and gravity as a shot.

use crate::ammo::{Ammo, next_velocity};
use moddedmc_api::{
    content::World,
    private_mesh::{self, Mesh, Quad},
};

const HALF_WIDTH: f64 = 0.025;
// Keep each muzzle-relative lease within the host's mesh coordinate limit.
const MAX_RANGE: f64 = 60.;

#[allow(clippy::too_many_arguments)]
pub(crate) fn show(
    world: World<'_>,
    player: i32,
    mount: u8,
    position: [f64; 3],
    direction: [f64; 3],
    ammo: Ammo,
    fine_grain: bool,
    ttl: u8,
) {
    let Ok(meshes) = private_mesh::require() else {
        return;
    };
    let mut velocity =
        direction.map(|axis| axis * ammo.speed() * if fine_grain { 1.5 } else { 1. });
    let quads = path(&mut velocity);
    if quads.is_empty() {
        return;
    }
    meshes.show(
        world,
        player,
        &format!("smallships:trajectory/{mount}"),
        &Mesh {
            texture: "minecraft:textures/block/white_concrete.png",
            origin: position,
            color: 0xd0ff_ffff,
            ttl,
            first_person_only: false,
            quads: &quads,
        },
    );
}

fn path(velocity: &mut [f64; 3]) -> Vec<Quad> {
    let mut quads = Vec::new();
    let mut current = [0.; 3];
    let horizontal = velocity[0].hypot(velocity[2]);
    if !horizontal.is_finite() || horizontal < 1e-6 {
        return quads;
    }
    let perpendicular = [
        -velocity[2] / horizontal * HALF_WIDTH,
        0.,
        velocity[0] / horizontal * HALF_WIDTH,
    ];
    for _ in 0..48 {
        let next: [f64; 3] = std::array::from_fn(|axis| current[axis] + velocity[axis]);
        if next
            .iter()
            .any(|value| !value.is_finite() || value.abs() > MAX_RANGE)
        {
            break;
        }
        // Two crossing ribbons preserve the profile from a deck or overhead.
        for normal in [perpendicular, [0., HALF_WIDTH, 0.]] {
            let vertex = |position: [f64; 3], sign: f64, u, v| {
                std::array::from_fn(|axis| match axis {
                    3 => u,
                    4 => v,
                    _ => (position[axis] + normal[axis] * sign) as f32,
                })
            };
            quads.push(Quad {
                vertices: [
                    vertex(current, 1., 0., 0.),
                    vertex(current, -1., 1., 0.),
                    vertex(next, -1., 1., 1.),
                    vertex(next, 1., 0., 1.),
                ],
            });
        }
        *velocity = next_velocity(*velocity, false);
        current = next;
    }
    quads
}

#[cfg(test)]
mod tests {
    #[test]
    fn preview_uses_first_tick_displacement_then_drag_and_gravity() {
        let quads = super::path(&mut [2.6, 0., 0.]);
        assert_eq!(quads[0].vertices[2][0], 2.6);
        assert_eq!(quads[0].vertices[2][1], 0.);
        assert!((quads[2].vertices[2][0] - 5.174).abs() < 1e-6);
        assert_eq!(quads[2].vertices[2][1], -0.06);
        assert!(quads.len() <= 96);
    }
}
