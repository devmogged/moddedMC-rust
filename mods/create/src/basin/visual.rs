//! Released BasinRenderer inventory layout. Displays are transient and never
//! participate in item ownership or recipe evaluation.
use std::collections::HashMap;

use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
    stacks::{Displays, ItemDisplay},
};

use super::{BASIN_SLOTS, Basin, BasinStack, BasinTanks, is_basin};
use crate::{DISPLAYS, StateIds, kinetics::Kinetics, steam_engine::compose};

#[derive(Default)]
pub(crate) struct Visuals(HashMap<Pos, BasinVisual>);

#[derive(Default)]
struct BasinVisual {
    snapshot: Option<Vec<u8>>,
    stacks: Vec<BasinStack>,
    fluid_units: u32,
    angle: f32,
    speed: f32,
    items: Vec<Shown>,
}

struct Shown {
    id: i32,
    stack: BasinStack,
    pose: ItemDisplay,
}

impl Visuals {
    pub(crate) fn event(&mut self, world: World<'_>, states: &StateIds, event: &ContentEvent) {
        if event.reason == content::NEIGHBOR_CHANGED {
            return;
        }
        if event.reason != content::UNLOADED && is_basin(states, event.state) {
            self.0.entry(event.position).or_default();
        } else if let Some(mut basin) = self.0.remove(&event.position)
            && let Some(&displays) = DISPLAYS.get()
        {
            basin.clear(world, displays);
        }
    }

    pub(crate) fn tick(&mut self, world: World<'_>, kinetics: &Kinetics, time: u64) {
        let Some(&displays) = DISPLAYS.get() else {
            return;
        };
        for (&pos, basin) in &mut self.0 {
            let snapshot = world.entity(pos);
            if snapshot != basin.snapshot {
                basin.stacks.clear();
                basin.fluid_units = 0;
                if let Some(data) = snapshot.as_deref().and_then(Basin::from_bytes) {
                    basin.stacks.extend(data.inventories.iter().flat_map(|inv| {
                        (0..BASIN_SLOTS).filter_map(|slot| inv.slot(slot).cloned())
                    }));
                    if let Some(tanks) = BasinTanks::load(&data.data) {
                        basin.fluid_units = tanks.rendered_fluids().map(|fluid| fluid.amount).sum();
                    }
                }
                basin.snapshot = snapshot;
            }
            let mixer = Pos {
                y: pos.y + 2,
                ..pos
            };
            let moving = kinetics
                .get(mixer)
                .and_then(|be| be.mixer.as_ref())
                .is_some_and(|mixer| mixer.moves_basin_contents());
            let target = if moving { 20.0 } else { 0.0 };
            basin.speed += (target - basin.speed) * 0.1;
            if !moving && basin.speed < 0.001 {
                basin.speed = 0.0;
            }
            basin.angle = (basin.angle + basin.speed).rem_euclid(360.0);
            basin.render(world, displays, pos, time);
        }
    }
}

impl BasinVisual {
    fn clear(&mut self, world: World<'_>, displays: Displays) {
        for shown in self.items.drain(..) {
            displays.remove(world, shown.id);
        }
    }

    fn render(&mut self, world: World<'_>, displays: Displays, pos: Pos, time: u64) {
        let mut index = 0;
        for (stack, pose) in poses(pos, &self.stacks, self.fluid_units, self.angle, time) {
            if let Some(shown) = self.items.get_mut(index) {
                if shown.stack != *stack {
                    let Ok(bytes) = fastnbt::to_bytes(&stack.nbt()) else {
                        continue;
                    };
                    if !displays.set_item(world, shown.id, &bytes) {
                        displays.remove(world, shown.id);
                        shown.id = 0;
                    }
                    shown.stack = stack.clone();
                }
                if shown.id == 0 || (shown.pose != pose && !displays.update(world, shown.id, &pose))
                {
                    if let Ok(bytes) = fastnbt::to_bytes(&stack.nbt()) {
                        shown.id = displays
                            .spawn_item(world, &bytes, &pose)
                            .unwrap_or_default();
                    }
                }
                shown.pose = pose;
            } else if let Ok(bytes) = fastnbt::to_bytes(&stack.nbt()) {
                self.items.push(Shown {
                    id: displays
                        .spawn_item(world, &bytes, &pose)
                        .unwrap_or_default(),
                    stack: stack.clone(),
                    pose,
                });
            }
            index += 1;
        }
        for shown in self.items.drain(index..) {
            displays.remove(world, shown.id);
        }
    }
}

fn fluid_surface(units: u32) -> f32 {
    if units == 0 {
        return 0.0;
    }
    let fraction = (units as f32 / 2000.0).min(1.0);
    0.125 + 0.75 * (1.0 - (1.0 - fraction).powi(2))
}

fn y_rotation(degrees: f32) -> [f32; 4] {
    let (s, c) = (degrees.to_radians() / 2.0).sin_cos();
    [0.0, s, 0.0, c]
}

fn rotate_y([x, y, z]: [f32; 3], degrees: f32) -> [f32; 3] {
    let (s, c) = degrees.to_radians().sin_cos();
    [x * c + z * s, y, z * c - x * s]
}

/// Minecraft's position-seeded legacy random source keeps each pile stable.
struct Random(u64);

impl Random {
    fn new(pos: Pos) -> Self {
        let hash = pos
            .y
            .wrapping_add(pos.z.wrapping_mul(31))
            .wrapping_mul(31)
            .wrapping_add(pos.x);
        Self((hash as i64 as u64 ^ 0x5deece66d) & ((1 << 48) - 1))
    }

    fn jitter(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(0x5deece66d).wrapping_add(11) & ((1 << 48) - 1);
        ((self.0 >> 24) as f32 / (1 << 24) as f32 - 0.5) / 8.0
    }
}

fn poses(
    pos: Pos,
    stacks: &[BasinStack],
    fluid_units: u32,
    rotation: f32,
    time: u64,
) -> Vec<(&BasinStack, ItemDisplay)> {
    let mut result = Vec::new();
    let surface = fluid_surface(fluid_units);
    let level = (surface - 0.3).clamp(0.125, 0.6);
    let count = stacks.len();
    let radius = if count == 1 { 0.0 } else { 0.125 };
    let mut random = Random::new(pos);
    let (sin_x, cos_x) = (65.0_f32.to_radians() / 2.0).sin_cos();
    for (slot, stack) in stacks.iter().enumerate() {
        let angle = 360.0 * (count - slot) as f32 / count as f32;
        let [x, _, z] = rotate_y([radius, 0.0, 0.0], angle + rotation);
        let bob = if fluid_units > 0 {
            ((time as f32 / 12.0 + angle).sin() + 1.5) / 32.0
        } else {
            0.0
        };
        let yaw = angle + rotation + 35.0;
        let orientation = compose(y_rotation(yaw), [sin_x, 0.0, 0.0, cos_x]);
        let (sx, cx) = 65.0_f32.to_radians().sin_cos();
        for _ in 0..=stack.amount / 8 {
            let [jx, jy, jz] = [random.jitter(), random.jitter(), random.jitter()];
            let [jx, jy, jz] = rotate_y([jx, jy * cx - jz * sx, jy * sx + jz * cx], yaw);
            result.push((
                stack,
                ItemDisplay {
                    position: [
                        f64::from(pos.x) + 0.5 + f64::from(x + jx),
                        f64::from(pos.y) + f64::from(0.2 + level + bob + jy),
                        f64::from(pos.z) + 0.5 + f64::from(z + jz),
                    ],
                    rotation: orientation,
                    scale: 1.0,
                    context: 7, // GROUND, as used by BasinRenderer.renderItem.
                    interpolation: 1,
                },
            ));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_layout_uses_ground_context_and_count_based_copies() {
        let pos = Pos {
            x: 4,
            y: 100,
            z: -2,
        };
        let stacks = [
            BasinStack {
                id: "minecraft:coal".into(),
                amount: 16,
                components: None,
            },
            BasinStack {
                id: "minecraft:iron_ingot".into(),
                amount: 1,
                components: None,
            },
        ];
        let shown = poses(pos, &stacks, 0, 0.0, 0);
        assert_eq!(shown.len(), 4);
        assert!(
            shown
                .iter()
                .all(|(_, pose)| pose.context == 7 && pose.scale == 1.0)
        );
        assert_eq!(shown, poses(pos, &stacks, 0, 0.0, 100));
        assert!(
            shown
                .iter()
                .all(|(_, pose)| (100.2..100.5).contains(&pose.position[1]))
        );
        let wet = poses(pos, &stacks, 2000, 0.0, 0);
        assert!(wet.iter().all(|(_, pose)| pose.position[1] > 100.7));
        assert_eq!(fluid_surface(1000), 0.6875);
        assert_eq!(fluid_surface(2000), 0.875);
    }
}
