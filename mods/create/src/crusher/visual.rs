//! The released stationary wheel, rotated around the centre of its carrier.
use std::sync::LazyLock;

use moddedmc_api::{Pos, content::World, stacks::ItemDisplay};

const MODEL: &str = "create:moddedmc/parts/crushing_wheel";
static STACK: LazyLock<Vec<u8>> = LazyLock::new(|| {
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {
            "minecraft:item_model": MODEL,
            "minecraft:custom_data": {
                "moddedmc:display_light_exterior": 1i8,
                // Release OBJ poses are expressed from the block corner.
                "moddedmc:display_motion": {"corner_origin": 1i8}
            }
        }
    }))
    .expect("fixed crushing wheel display stack")
});

#[derive(Default)]
pub(crate) struct WheelDisplay {
    model: crate::display_model::ModelDisplay,
    previous: Option<(u8, f32)>,
}

impl WheelDisplay {
    pub(super) fn clear(&mut self, world: World<'_>) {
        self.model.clear(world);
    }

    pub(super) fn tick(&mut self, world: World<'_>, pos: Pos, axis: u8, rpm: f32, time: u64) {
        let degrees_per_tick = rpm * 0.3;
        let interpolation = (85.0 / degrees_per_tick.abs()).clamp(1.0, 5.0) as u64;
        let state = Some((axis, rpm));
        if self.previous == state
            && !time.is_multiple_of(if rpm == 0.0 { 20 } else { interpolation })
        {
            return;
        }
        self.previous = state;
        let angle = angle(pos, axis, rpm, time.saturating_add(interpolation));
        let spin = crate::steam_engine::spin(usize::from(axis), angle);
        let pose = ItemDisplay {
            position: [pos.x, pos.y, pos.z].map(|coordinate| f64::from(coordinate) + 0.5),
            rotation: crate::steam_engine::compose(spin, crate::relay_orientation(axis)),
            scale: 1.0,
            context: 0,
            interpolation: interpolation as i32,
        };
        self.model
            .show_item(world, MODEL, &pose, Some(interpolation as i32), || {
                Some(STACK.as_slice())
            });
    }
}

fn angle(pos: Pos, axis: u8, rpm: f32, time: u64) -> f32 {
    // The release's shared kinetic renderer offsets even perpendicular cells
    // by 22.5 degrees. Crushing wheels are not the large-cog case.
    let parity = [pos.x, pos.y, pos.z]
        .into_iter()
        .enumerate()
        .filter(|&(index, _)| index != usize::from(axis))
        .fold(0, |parity, (_, coordinate)| parity ^ coordinate);
    let offset = if parity & 1 == 0 { 22.5 } else { 0.0 };
    ((time as f64 * f64::from(rpm) * 0.3 + offset).rem_euclid(360.0) as f32).to_radians()
}

#[cfg(test)]
mod tests {
    use super::angle;
    use moddedmc_api::Pos;

    #[test]
    fn opposite_signed_speeds_keep_the_release_phase_and_parity() {
        let pos = Pos {
            x: -3,
            y: 151,
            z: -1,
        };
        let even = Pos { x: -4, ..pos };
        for (position, rpm, expected) in [(pos, 16.0, 70.5), (pos, -16.0, 334.5), (even, 0.0, 0.0)]
        {
            assert!((angle(position, 2, rpm, 10).to_degrees() - expected).abs() < 0.0001);
        }
    }
}
