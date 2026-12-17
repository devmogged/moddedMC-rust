//! The released SpoutRenderer's three nozzle parts and fluid volumes.
//! The displays are transient: the tank and processing clock remain authoritative.
use moddedmc_api::{
    Pos,
    content::World,
    stacks::{Displays, ItemDisplay},
};

use super::{pipe_connection::FluidStack, rendered_box, spout::TANK_CAPACITY};
use crate::DISPLAYS;

const NOZZLES: [&str; 3] = ["top", "middle", "bottom"];
const HALF_TANK: f32 = 5.5 / 16.0;
const TANK_FLOOR: f64 = 2.5 / 16.0;

#[derive(Default)]
pub(super) struct Visual {
    nozzle: [Attachment; 3],
    tank: Attachment,
    stream: Attachment,
    fluid: Option<FluidStack>,
    fluid_changed: bool,
}

#[derive(Default)]
struct Attachment {
    id: Option<i32>,
    pose: Option<ItemDisplay>,
}

impl Attachment {
    fn clear(&mut self, world: World<'_>, displays: Displays) {
        if let Some(id) = self.id.take() {
            displays.remove(world, id);
        }
        self.pose = None;
    }

    fn show(
        &mut self,
        world: World<'_>,
        displays: Displays,
        pose: ItemDisplay,
        replace_stack: bool,
        stack: impl Fn() -> Option<Vec<u8>>,
    ) {
        if let Some(id) = self.id {
            let carried =
                !replace_stack || stack().is_some_and(|bytes| displays.set_item(world, id, &bytes));
            if carried && (self.pose == Some(pose) || displays.update(world, id, &pose)) {
                self.pose = Some(pose);
                return;
            }
            self.clear(world, displays);
        }
        self.id = stack().and_then(|bytes| displays.spawn_item(world, &bytes, &pose));
        self.pose = self.id.map(|_| pose);
    }
}

impl Visual {
    pub(super) fn needs_tank(&self, pos: Pos, time: u64) -> bool {
        DISPLAYS.get().is_some()
            && (self.nozzle[0].id.is_none() || (time ^ pos.x as u64 ^ pos.z as u64) & 3 == 0)
    }

    pub(super) fn set_fluid(&mut self, fluid: Option<FluidStack>) {
        if self.fluid != fluid {
            self.fluid = fluid;
            self.fluid_changed = true;
        }
    }

    pub(super) fn clear(&mut self, world: World<'_>) {
        if let Some(&displays) = DISPLAYS.get() {
            for part in &mut self.nozzle {
                part.clear(world, displays);
            }
            self.tank.clear(world, displays);
            self.stream.clear(world, displays);
        }
    }

    pub(super) fn render(&mut self, world: World<'_>, pos: Pos, ticks: i32) {
        let Some(&displays) = DISPLAYS.get() else {
            return;
        };
        let amount = self.fluid.as_ref().map_or(0, |fluid| fluid.amount);
        let phase = Phase::new(ticks, amount);
        for (index, (part, name)) in self.nozzle.iter_mut().zip(NOZZLES).enumerate() {
            let y = 0.5 + f64::from(phase.nozzle_step) * index as f64;
            part.show(world, displays, pose(pos, y, 1.0), false, || {
                // The wire carrier is opaque; light the nozzle from the air around it.
                fastnbt::to_bytes(&fastnbt::nbt!({
                    "id": "minecraft:paper", "count": 1i32,
                    "components": {
                        "minecraft:item_model": format!("create:moddedmc/parts/spout/{name}"),
                        "minecraft:custom_data": {"moddedmc:display_light_exterior": 1i8}
                    }
                }))
                .ok()
            });
        }
        let Some(fluid) = self.fluid.as_ref().filter(|fluid| fluid.amount != 0) else {
            self.tank.clear(world, displays);
            self.stream.clear(world, displays);
            return;
        };
        self.tank.show(
            world,
            displays,
            pose(pos, TANK_FLOOR, 1.0),
            self.fluid_changed,
            || fluid_box(fluid, phase.tank_height, HALF_TANK),
        );
        if phase.stream_radius > 0.0 {
            // A fluid-box descriptor is at most a block tall. Use one scaled
            // display for the 1.2-block stream and normalize its local radius.
            let length = 1.2 - 2.0 * phase.stream_radius;
            let stream_pose = pose(pos, f64::from(-1.2 + phase.stream_radius), length);
            let stream_changed = self.fluid_changed || self.stream.pose != Some(stream_pose);
            self.stream
                .show(world, displays, stream_pose, stream_changed, || {
                    fluid_box(fluid, 1.0, phase.stream_radius / length)
                });
        } else {
            self.stream.clear(world, displays);
        }
        self.fluid_changed = false;
    }
}

fn fluid_box(fluid: &FluidStack, height: f32, radius: f32) -> Option<Vec<u8>> {
    rendered_box::stack(
        height,
        radius,
        vec![rendered_box::segment(fluid, -radius, radius)],
    )
}

fn pose(pos: Pos, y: f64, scale: f32) -> ItemDisplay {
    ItemDisplay {
        position: [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + y,
            f64::from(pos.z) + 0.5,
        ],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale,
        context: 0,
        interpolation: 1,
    }
}

struct Phase {
    nozzle_step: f32,
    stream_radius: f32,
    tank_height: f32,
}

impl Phase {
    fn new(ticks: i32, amount: u32) -> Self {
        let time = ticks as f32;
        let progress = (1.0 - (time - 5.0) / 10.0).clamp(0.0, 1.0);
        let envelope = if amount == 0 || ticks < 0 {
            0.0
        } else {
            1.0 - (2.0 * progress - 1.0).powi(2)
        };
        let compression = match ticks {
            ..=-1 => 0.0,
            0..=1 => time / 2.0,
            2..=9 => 1.0,
            _ => envelope,
        };
        let level = if amount == 0 {
            0.0
        } else {
            (amount.min(TANK_CAPACITY) as f32 / TANK_CAPACITY as f32).max(0.175)
        };
        Self {
            nozzle_step: 3.0 * compression / 32.0,
            stream_radius: envelope / 32.0,
            tank_height: 2.0 * HALF_TANK * level,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Phase;

    #[test]
    fn released_tank_and_nozzle_keyframes() {
        let idle = Phase::new(-1, 750);
        assert_eq!(idle.nozzle_step, 0.0);
        assert_eq!(idle.stream_radius, 0.0);
        assert_eq!(idle.tank_height, 0.515625);
        let filling = Phase::new(10, 1000);
        assert_eq!(filling.nozzle_step, 3.0 / 32.0);
        assert_eq!(filling.stream_radius, 1.0 / 32.0);
        assert_eq!(filling.tank_height, 0.6875);
        let drained = Phase::new(5, 0);
        assert_eq!(drained.nozzle_step, 3.0 / 32.0);
        assert_eq!(drained.stream_radius, 0.0);
        assert_eq!(drained.tank_height, 0.0);
        assert_eq!(Phase::new(1, 1).nozzle_step, 1.5 / 32.0);
    }
}
