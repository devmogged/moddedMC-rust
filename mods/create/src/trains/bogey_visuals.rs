//! Running gear for Create 6.0.10 standard carriage bogeys.
use moddedmc_api::{content::World, stacks::ItemDisplay};

use crate::{contraption::StructureTransform, display_model::ModelDisplay, steam_engine::compose};

const RADII: [f64; 2] = [6.5 / 16.0, 12.5 / 16.0];
const FRAME_SCALE: f32 = 511.0 / 512.0;
const HALF_SQRT: f32 = std::f32::consts::FRAC_1_SQRT_2;
const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

pub(super) fn advance_angles(angles: &mut [f32; 2], travelled: f64) {
    for (angle, radius) in angles.iter_mut().zip(RADII) {
        *angle = (f64::from(*angle) - (travelled / radius).to_degrees()).rem_euclid(360.0) as f32;
    }
}

#[derive(Clone, Copy)]
enum Part {
    Frame,
    SmallAxle(f64),
    Belt,
    Piston,
    LargeWheels,
    Pin,
    Shaft(f64),
}

const SMALL: &[Part] = &[Part::Frame, Part::SmallAxle(-1.0), Part::SmallAxle(1.0)];
const LARGE: &[Part] = &[
    Part::Frame,
    Part::Belt,
    Part::Piston,
    Part::LargeWheels,
    Part::Pin,
    Part::Shaft(-1.0),
    Part::Shaft(1.0),
];

impl Part {
    fn model(self, large: bool) -> &'static str {
        match self {
            Self::Frame if large => "create:moddedmc/parts/bogey/large",
            Self::Frame => "create:moddedmc/parts/bogey/small",
            Self::SmallAxle(_) => "create:moddedmc/parts/bogey/small_wheels",
            Self::Belt => "create:moddedmc/parts/bogey/drive_belt",
            Self::Piston => "create:moddedmc/parts/bogey/drive_piston",
            Self::LargeWheels => "create:moddedmc/parts/bogey/large_wheels",
            Self::Pin => "create:moddedmc/parts/bogey/drive_pin",
            Self::Shaft(_) => "create:moddedmc/parts/bogey/shaft",
        }
    }

    fn pose(self, angle: f32) -> ([f64; 3], [f32; 4], f32) {
        let theta = angle.to_radians();
        let (s, c) = (theta * 0.5).sin_cos();
        let roll = [s, 0.0, 0.0, c];
        let (crank_sin, crank_cos) = f64::from(theta).sin_cos();
        match self {
            Self::Frame | Self::Belt => ([0.0; 3], IDENTITY, FRAME_SCALE),
            Self::SmallAxle(z) => ([0.0, 0.75, z], roll, 1.0),
            Self::Piston => ([0.0, 0.0, crank_sin * 0.25], IDENTITY, 1.0),
            Self::LargeWheels => ([0.0, 1.0, 0.0], roll, 1.0),
            Self::Pin => (
                [0.0, 1.0 + crank_cos * 0.25, crank_sin * 0.25],
                IDENTITY,
                1.0,
            ),
            Self::Shaft(z) => (
                [0.0, 0.75, z],
                compose(roll, [0.0, 0.0, HALF_SQRT, HALF_SQRT]),
                1.0,
            ),
        }
    }
}

pub(super) struct BogeyDisplay {
    local: [i32; 3],
    axis_x: bool,
    large: bool,
    parts: Vec<ModelDisplay>,
}

impl BogeyDisplay {
    pub(super) fn new(local: [i32; 3], kind: &str, axis_x: bool) -> Option<Self> {
        let large = match kind {
            "create:small_bogey" => false,
            "create:large_bogey" => true,
            _ => return None,
        };
        Some(Self {
            local,
            axis_x,
            large,
            parts: vec![ModelDisplay::default(); if large { LARGE.len() } else { SMALL.len() }],
        })
    }

    pub(super) fn show(
        &mut self,
        world: World<'_>,
        frame: StructureTransform,
        translation: [f32; 3],
        phases: [f32; 2],
    ) {
        let [x, y, z] = self.local.map(f64::from);
        let yaw = if self.axis_x {
            [0.0, HALF_SQRT, 0.0, HALF_SQRT]
        } else {
            IDENTITY
        };
        let parts = if self.large { LARGE } else { SMALL };
        for (&part, shown) in parts.iter().zip(&mut self.parts) {
            let (offset, rotation, scale) = part.pose(phases[usize::from(self.large)]);
            let [dx, dy, dz] = if self.axis_x {
                [offset[2], offset[1], -offset[0]]
            } else {
                offset
            };
            // OBJ parts use the rail-centered renderer origin, not the
            // center of the bogey block carried a block above the rail.
            let shown_at = frame.item_display(
                ItemDisplay {
                    position: [x + 0.5 + dx, y - 1.0 + dy, z + 0.5 + dz],
                    rotation: compose(yaw, rotation),
                    scale,
                    context: 0,
                    interpolation: 1,
                },
                translation,
            );
            shown.show_interpolated(world, part.model(self.large), &shown_at, 1);
        }
    }

    pub(super) fn clear(&mut self, world: World<'_>) {
        for shown in &mut self.parts {
            shown.clear(world);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_wheels_roll_by_their_own_radius_and_reverse() {
        let mut phase = [0.0; 2];
        advance_angles(&mut phase, RADII[0] * std::f64::consts::FRAC_PI_2);
        assert!((phase[0] - 270.0).abs() < 1e-5);
        assert!((phase[1] - 313.2).abs() < 1e-4);
        advance_angles(&mut phase, -RADII[0] * std::f64::consts::FRAC_PI_2);
        assert!(
            phase
                .into_iter()
                .all(|angle| angle.abs().min((360.0 - angle).abs()) < 1e-4)
        );
    }

    #[test]
    fn large_linkage_orbits_the_wheel_but_its_pin_stays_unrotated() {
        let (pos, rotation, _) = Part::Pin.pose(90.0);
        assert!((pos[1] - 1.0).abs() < 1e-6);
        assert!((pos[2] - 0.25).abs() < 1e-6);
        assert_eq!(rotation, IDENTITY);
        assert!((Part::Piston.pose(270.0).0[2] + 0.25).abs() < 1e-6);
    }
}
