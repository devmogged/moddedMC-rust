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

pub(super) fn advance_belt(angle: f32, travelled: f64) -> [f32; 2] {
    let step = -(travelled / RADII[1]).to_degrees();
    [((f64::from(angle) + step) % 360.0) as f32, step as f32]
}

/// The large wheel's signed angle, as used by the release sprite shift.
#[derive(Default)]
struct BeltClock {
    anchor: Option<(i64, f32, f32)>,
    key: String,
}

impl BeltClock {
    fn observe(&mut self, now: i64, angle: f32, step: f32) {
        if let Some((tick, initial, old_step)) = self.anchor {
            let predicted =
                (f64::from(initial) + (now - tick) as f64 * f64::from(old_step)) % 360.0;
            if now >= tick
                && (old_step - step).abs() <= 0.001
                && (predicted - f64::from(angle)).abs() <= 0.02
            {
                return;
            }
        }
        self.anchor = Some((now, angle, step));
        self.key = format!("belt@{now}:{}:{}", angle.to_bits(), step.to_bits());
    }

    fn show(&self, shown: &mut ModelDisplay, world: World<'_>, pose: &ItemDisplay, model: &str) {
        let Some((tick, phase, step)) = self.anchor else {
            shown.show_interpolated(world, model, pose, 1);
            return;
        };
        shown.show_item(world, &self.key, pose, Some(1), || {
            fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {
                    "minecraft:item_model": model,
                    "minecraft:custom_data": {"moddedmc:display_sheet": {
                        "scale": 1.0f32, "scale_v": 0.5f32, "v": 0.005_454_153_8f32,
                        "phase_clock": {"tick": tick, "phase": phase, "step": step, "span": 360.0f32}
                    }}
                }
            })).ok()
        });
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
    pub(super) local: [i32; 3],
    axis_x: bool,
    large: bool,
    parts: Vec<ModelDisplay>,
    belt: BeltClock,
}

impl BogeyDisplay {
    pub(super) fn event_source(&self) -> Option<i32> {
        self.parts.iter().find_map(ModelDisplay::entity_id)
    }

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
            belt: BeltClock::default(),
            parts: vec![ModelDisplay::default(); if large { LARGE.len() } else { SMALL.len() }],
        })
    }

    pub(super) fn show(
        &mut self,
        world: World<'_>,
        frame: StructureTransform,
        translation: [f32; 3],
        phases: [f32; 2],
        [belt_angle, belt_step]: [f32; 2],
    ) {
        if self.large
            && let Some(now) = world.game_time()
        {
            self.belt.observe(now, belt_angle, belt_step);
        }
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
            if matches!(part, Part::Belt) {
                self.belt.show(shown, world, &shown_at, part.model(true));
            } else {
                shown.show_interpolated(world, part.model(self.large), &shown_at, 1);
            }
        }
    }

    pub(super) fn belt_moving(&self) -> bool {
        self.belt.anchor.is_some_and(|(_, _, step)| step != 0.0)
    }

    pub(super) fn clear(&mut self, world: World<'_>) {
        self.belt = BeltClock::default();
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
    fn belt_clock_uses_signed_phase_then_coasts_stops_and_reverses() {
        let mut b = BeltClock::default();
        b.observe(10, 0.0, 0.0);
        b.observe(11, -10.0, -10.0);
        let key = b.key.clone();
        for i in 2..=40 {
            b.observe(i + 10, (-10.0 * i as f32) % 360.0, -10.0);
        }
        assert_eq!(key, b.key);
        b.observe(51, -40.0, 0.0);
        b.observe(71, -40.0, 0.0);
        assert_eq!(b.anchor, Some((51, -40.0, 0.0)));
        b.observe(72, -30.0, 10.0);
        assert_eq!(b.anchor, Some((72, -30.0, 10.0)));
        // A wheel travelling more than half a revolution in one tick must
        // not reverse its belt just because two wrapped samples alias.
        let [angle, step] = advance_belt(-30.0, RADII[1] * 1.5 * std::f64::consts::PI);
        b.observe(73, angle, step);
        assert_eq!(b.anchor, Some((73, -300.0, -270.0)));
        assert!((advance_belt(0.0, RADII[1] * std::f64::consts::FRAC_PI_2)[0] + 90.0).abs() < 1e-5);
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
