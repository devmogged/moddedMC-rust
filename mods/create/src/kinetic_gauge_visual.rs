use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
    stacks::ItemDisplay,
};

use crate::{
    StateIds,
    display_model::ModelDisplay,
    kinetic_gauge::{Gauge, GaugeType},
    kinetics::{FACES, Kind, Kinetics, face_axis, offset},
    steam_engine::{compose, rotate_vector, spin},
};
use std::collections::HashMap;

const DIAL: &str = "create:moddedmc/parts/kinetic_gauge/dial";
const PIVOT: f32 = 5.75 / 16.0 - 0.5;
const CHASE_FACTOR: f32 = 0.125;
const YAW: [f32; 4] = [90.0, -90.0, 180.0, 0.0];

#[derive(Default)]
pub(crate) struct Visuals {
    placed: HashMap<Pos, Visual>,
}

#[derive(Default)]
struct Visual {
    displays: [[ModelDisplay; 2]; 4],
    last_gauge: Option<Gauge>,
    visible: u8,
    progress: f32,
}

impl Visuals {
    pub(crate) fn event(&mut self, world: World<'_>, states: &StateIds, event: &ContentEvent) {
        if event.reason != content::UNLOADED
            && matches!(states.kind(event.state), Some(Kind::Gauge(_)))
        {
            self.placed.entry(event.position).or_default();
        } else if let Some(mut visual) = self.placed.remove(&event.position) {
            visual.clear(world);
        }
    }

    pub(crate) fn tick(&mut self, world: World<'_>, kinetics: &Kinetics, time: u64) {
        for (&pos, visual) in &mut self.placed {
            let Some(be) = kinetics.get(pos) else {
                continue;
            };
            let Kind::Gauge(gauge) = be.kind else {
                continue;
            };
            visual.update(world, pos, gauge, gauge.dial(be).0, time);
        }
    }
}

impl Visual {
    fn update(&mut self, world: World<'_>, pos: Pos, gauge: Gauge, target: f32, time: u64) {
        let refreshed = self.last_gauge != Some(gauge) || time.is_multiple_of(10);
        let previous_mask = self.visible;
        if refreshed {
            self.last_gauge = Some(gauge);
            self.visible = 0;
            for (side, &step) in FACES[2..].iter().enumerate() {
                let face = side as u8 + 2;
                if face == gauge.facing ^ 1
                    || face_axis(face) == gauge.axis()
                    || (gauge.axis() == 1 && face != gauge.facing)
                    || world.block_solid_render(offset(pos, step)) == Some(true)
                {
                    continue;
                }
                self.visible |= 1 << side;
            }
        }

        let previous_progress = self.progress;
        self.progress = if (target - previous_progress).abs() <= 0.001 {
            target
        } else {
            previous_progress + (target - previous_progress) * CHASE_FACTOR
        };
        if self.progress > 1.0 && crate::belt_inventory::next_int(2) == 0 {
            let weight = crate::belt_inventory::next_int(1 << 24) as f32 / 16_777_216.0;
            self.progress -= (self.progress - 1.0) * weight;
        }
        if previous_mask == self.visible && previous_progress == self.progress && !refreshed {
            return;
        }

        let center = [pos.x, pos.y, pos.z].map(|coordinate| f64::from(coordinate) + 0.5);
        let dial_spin = spin(0, -std::f32::consts::FRAC_PI_2 * self.progress);
        // ItemDisplayRenderer adds a local half-turn before drawing the item.
        let item_flip = spin(1, std::f32::consts::PI);
        let pivot = [0.0, PIVOT, PIVOT];
        let displaced = rotate_vector(dial_spin, pivot);
        let correction = std::array::from_fn(|axis| pivot[axis] - displaced[axis]);
        let head = match gauge.kind {
            GaugeType::Speed => "create:moddedmc/parts/kinetic_gauge/speed",
            GaugeType::Stress => "create:moddedmc/parts/kinetic_gauge/stress",
        };
        for (side, [housing, needle]) in self.displays.iter_mut().enumerate() {
            if self.visible & (1 << side) == 0 {
                housing.clear(world);
                needle.clear(world);
                continue;
            }
            let rotation = spin(1, YAW[side].to_radians());
            let shown = ItemDisplay {
                position: center,
                rotation: compose(rotation, item_flip),
                context: 0,
                scale: 1.0,
                interpolation: 1,
            };
            if refreshed {
                housing.show_exterior(world, head, &shown);
            }
            let displacement = rotate_vector(rotation, correction);
            needle.show_exterior(
                world,
                DIAL,
                &ItemDisplay {
                    position: std::array::from_fn(|axis| {
                        center[axis] + f64::from(displacement[axis])
                    }),
                    rotation: compose(compose(rotation, dial_spin), item_flip),
                    ..shown
                },
            );
        }
    }

    fn clear(&mut self, world: World<'_>) {
        for display in self.displays.iter_mut().flatten() {
            display.clear(world);
        }
    }
}
