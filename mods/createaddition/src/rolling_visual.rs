//! The released Flywheel visual has a second shaft four pixels above the
//! primary kinetic shaft, turning at the opposite signed speed.
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::World,
    stacks::{self, Displays, ItemDisplay},
};
use std::sync::{LazyLock, OnceLock};

static DISPLAYS: OnceLock<Displays> = OnceLock::new();
const MODEL: &str = "createaddition:moddedmc/parts/rolling_mill/upper_shaft";
static STACK: LazyLock<Vec<u8>> = LazyLock::new(|| {
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {
            "minecraft:item_model": MODEL,
            "minecraft:custom_data": {"moddedmc:display_light_exterior": 1i8}
        }
    }))
    .expect("fixed rolling mill display stack")
});

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = DISPLAYS.set(stacks::require_displays()?);
    Ok(())
}

#[derive(Default)]
pub(crate) struct UpperShaft {
    id: Option<i32>,
    phase: f32,
}

impl UpperShaft {
    pub(crate) fn clear(&mut self, world: World<'_>) {
        if let Some((id, displays)) = self.id.take().zip(DISPLAYS.get()) {
            displays.remove(world, id);
        }
        *self = Self::default();
    }

    fn advance(&mut self, rpm: f32) -> bool {
        let delta = if rpm.is_finite() {
            -rpm * std::f32::consts::TAU / 1200.0
        } else {
            0.0
        };
        self.phase = (self.phase + delta).rem_euclid(std::f32::consts::TAU);
        delta != 0.0
    }

    fn pose(&self, pos: Pos, axis: u8) -> ItemDisplay {
        // World-axis spin composed with the same +Y-to-axis orientation as
        // the primary shaft registered by the rolling mill.
        let (s, c) = (self.phase * 0.5).sin_cos();
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let rotation = if axis == 2 {
            [h * c, h * s, h * s, h * c]
        } else {
            [h * s, h * s, -h * c, h * c]
        };
        ItemDisplay {
            position: [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.75,
                f64::from(pos.z) + 0.5,
            ],
            rotation,
            scale: 1.0,
            context: 0,
            interpolation: 0,
        }
    }

    pub(crate) fn tick(&mut self, world: World<'_>, pos: Pos, axis: u8, rpm: f32, tick: u64) {
        let Some(displays) = DISPLAYS.get() else {
            return;
        };
        let moving = self.advance(rpm);
        if self.id.is_some() && !moving && !tick.is_multiple_of(20) {
            return;
        }
        let pose = self.pose(pos, axis);
        if self.id.is_none_or(|id| !displays.update(world, id, &pose)) {
            self.id = displays.spawn_item(world, &STACK, &pose);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upper_shaft_turns_opposite_to_the_driven_shaft() {
        let mut shaft = UpperShaft::default();
        assert!(shaft.advance(300.0));
        assert!((shaft.phase - 1.5 * std::f32::consts::PI).abs() < 1e-6);
        assert!(shaft.advance(-300.0));
        assert!(shaft.phase.abs() < 1e-6);
        assert!(!shaft.advance(0.0));
        assert!(!shaft.advance(f32::NAN));
    }

    #[test]
    fn released_offset_and_both_shaft_axes() {
        let mut shaft = UpperShaft::default();
        shaft.advance(120.0);
        let pos = Pos { x: 2, y: 3, z: 4 };
        for axis in [0, 2] {
            let pose = shaft.pose(pos, axis);
            assert_eq!(pose.position, [2.5, 3.75, 4.5]);
            let [x, y, z, w] = pose.rotation;
            assert!((x * x + y * y + z * z + w * w - 1.0).abs() < 1e-6);
            let normal = [
                2.0 * (x * y - z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z + x * w),
            ];
            for (i, component) in normal.into_iter().enumerate() {
                assert!((component - f32::from(i == axis as usize)).abs() < 1e-6);
            }
        }
    }
}
