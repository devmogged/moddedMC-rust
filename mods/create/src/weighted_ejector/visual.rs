//! Unsaved views of released Weighted Ejector lid and item flight, never item custody.
use super::Saved;
use crate::{DISPLAYS, belt_inventory::item_display, kinetics::FACES};
use moddedmc_api::{
    Pos,
    content::World,
    stacks::{Displays, ItemDisplay},
};

#[derive(Default)]
pub(crate) struct View {
    lid: Part,
    held: Part,
    flying: Vec<Part>,
}

#[derive(Default)]
struct Part {
    handle: Option<i32>,
    pose: Option<ItemDisplay>,
    item: Vec<u8>,
}

impl Part {
    fn clear(&mut self, world: World<'_>, displays: Displays) {
        if let Some(id) = self.handle.take() {
            displays.remove(world, id);
        }
        self.pose = None;
        self.item.clear();
    }

    fn update(&mut self, world: World<'_>, displays: Displays, item: &[u8], pose: ItemDisplay) {
        let mut valid = false;
        if let Some(id) = self.handle {
            valid = (item == self.item || displays.set_item(world, id, item))
                && (self.pose == Some(pose) || displays.update(world, id, &pose));
        }
        if !valid {
            self.clear(world, displays);
            self.handle = displays.spawn_item(world, item, &pose);
        }
        if self.handle.is_some() {
            self.pose = Some(pose);
            if item != self.item {
                self.item.clear();
                self.item.extend_from_slice(item);
            }
        }
    }
}

impl View {
    pub(super) fn initialized(&self) -> bool {
        self.lid.handle.is_some()
    }

    pub(super) fn clear(&mut self, world: World<'_>) {
        if let Some(&displays) = DISPLAYS.get() {
            self.lid.clear(world, displays);
            self.held.clear(world, displays);
            for mut part in self.flying.drain(..) {
                part.clear(world, displays);
            }
        }
    }

    pub(super) fn render(&mut self, world: World<'_>, pos: Pos, saved: &Saved) {
        let Some(&displays) = DISPLAYS.get() else {
            return;
        };
        let center = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        ];
        if let Ok(bytes) = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper", "count": 1i32,
            "components":{"minecraft:item_model":"create:moddedmc/parts/weighted_ejector/top",
                          "minecraft:custom_data":{"moddedmc:display_light_exterior":1i8}}
        })) {
            self.lid.update(
                world,
                displays,
                &bytes,
                lid(center, saved.target.facing, saved.lid_progress),
            );
        }
        if let Some(item) = &saved.held_item
            && let Some(bytes) = item.bytes()
        {
            let [x, _, z] = FACES[usize::from(saved.target.facing)];
            let progress = f64::from(item.pos - 0.5);
            let pos = [
                center[0] + f64::from(x) * progress,
                center[1] + 0.4375,
                center[2] + f64::from(z) * progress,
            ];
            self.held.update(
                world,
                displays,
                &bytes,
                item_display(
                    pos,
                    item.angle,
                    crate::belt_inventory::item_is_upright(&item.item),
                ),
            );
        } else {
            self.held.clear(world, displays);
        }
        while self.flying.len() > saved.launched_items.len() {
            self.flying
                .pop()
                .expect("surplus flight view")
                .clear(world, displays);
        }
        self.flying
            .resize_with(saved.launched_items.len(), Part::default);
        for (part, flight) in self.flying.iter_mut().zip(&saved.launched_items) {
            let Some(sample) = flight.sample() else {
                continue;
            };
            let [x, _, z] = FACES[usize::from(flight.target.facing)];
            let pos = [
                center[0] + f64::from(x) * sample.horizontal,
                center[1] + sample.vertical,
                center[2] + f64::from(z) * sample.horizontal,
            ];
            if let Ok(bytes) = fastnbt::to_bytes(&flight.item) {
                part.update(world, displays, &bytes, item_display(pos, 0, false));
            }
        }
    }
}

fn lid(center: [f64; 3], face: u8, progress: f32) -> ItemDisplay {
    let [x, _, z] = FACES[usize::from(face)];
    let yaw = f64::from(-x).atan2(f64::from(-z));
    let pitch = -f64::from(progress) * 70.0_f64.to_radians();
    let (sy, cy) = (yaw * 0.5).sin_cos();
    let (sx, cx) = (pitch * 0.5).sin_cos();
    let (s, c) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let y = 0.5 - 11.25 / 16.0;
    let z = 0.5 - 0.75 / 16.0;
    let dz = y * sp + z * cp - z;
    ItemDisplay {
        position: [
            center[0] + s * dz,
            center[1] + y * cp - z * sp - y,
            center[2] + c * dz,
        ],
        rotation: [
            (cy * sx) as f32,
            (sy * cx) as f32,
            (-sy * sx) as f32,
            (cy * cx) as f32,
        ],
        scale: 1.0,
        context: 0,
        interpolation: 1,
    }
}
