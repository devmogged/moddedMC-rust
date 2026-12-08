//! Released BasinRenderer inventory layout. Displays are transient and never
//! participate in item ownership or recipe evaluation.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
    stacks::{Displays, ItemDisplay, ItemDisplayUpdate},
};

use super::{BASIN_SLOTS, Basin, BasinStack, BasinTanks, FluidStack, is_basin};
use crate::{DISPLAYS, StateIds, kinetics::Kinetics, steam_engine::compose};

#[derive(Default)]
pub(crate) struct Visuals(HashMap<Pos, BasinVisual>);

#[derive(Default)]
struct BasinVisual {
    version: Option<u64>,
    snapshot: Option<Vec<u8>>,
    stacks: Vec<BasinStack>,
    fluids: Vec<FluidStack>,
    fluid_units: u32,
    angle: f32,
    speed: f32,
    items: Vec<Shown>,
    fluid_display: Option<i32>,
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
        if self.0.is_empty() {
            return;
        }
        let mut positions: Vec<Pos> = self.0.keys().copied().collect();
        positions.sort_unstable_by_key(|pos| (pos.x >> 4, pos.z >> 4));
        let mut versions = vec![0u64; positions.len()];
        let has_versions = world.content_entity_versions_batch(&positions, &mut versions);
        let mut pending_updates: Vec<(Pos, usize, ItemDisplayUpdate)> = Vec::new();
        for (pos, version) in positions.into_iter().zip(versions) {
            let Some(basin) = self.0.get_mut(&pos) else {
                continue;
            };
            let version_changed = !has_versions || basin.version != Some(version);
            let changed = if version_changed {
                let snapshot = world.entity(pos);
                let changed = snapshot != basin.snapshot;
                if changed {
                    basin.stacks.clear();
                    basin.fluid_units = 0;
                    let mut fluids = Vec::new();
                    if let Some(data) = snapshot.as_deref().and_then(Basin::from_bytes) {
                        basin.stacks.extend(data.inventories.iter().flat_map(|inv| {
                            (0..BASIN_SLOTS).filter_map(|slot| inv.slot(slot).cloned())
                        }));
                        if let Some(tanks) = BasinTanks::load(&data.data) {
                            fluids.extend(tanks.rendered_fluids().cloned());
                            basin.fluid_units = fluids.iter().map(|fluid| fluid.amount).sum();
                        }
                    }
                    if fluids != basin.fluids {
                        basin.sync_fluids(world, displays, pos, &fluids);
                        basin.fluids = fluids;
                    }
                    basin.snapshot = snapshot;
                }
                if has_versions {
                    basin.version = Some(version);
                }
                changed
            } else {
                false
            };
            if basin.fluid_display.is_none() && !basin.fluids.is_empty() {
                // A transient display can fail to spawn while a chunk is loading.
                let fluids = std::mem::take(&mut basin.fluids);
                basin.sync_fluids(world, displays, pos, &fluids);
                basin.fluids = fluids;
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
            if changed
                || basin.fluid_units > 0
                || basin.speed != 0.0
                || basin.items.iter().any(|shown| shown.id == 0)
            {
                basin.render(world, displays, pos, time, &mut pending_updates);
            }
        }
        if !pending_updates.is_empty() {
            let batch: Vec<ItemDisplayUpdate> =
                pending_updates.iter().map(|(_, _, entry)| *entry).collect();
            let mut applied = vec![0u8; batch.len()];
            displays.update_batch(world, &batch, &mut applied);
            for ((pos, item_idx, entry), ok) in pending_updates.into_iter().zip(applied) {
                if ok != 0 {
                    continue;
                }
                if let Some(basin) = self.0.get_mut(&pos)
                    && let Some(shown) = basin.items.get_mut(item_idx)
                    && let Ok(bytes) = display_stack(&shown.stack)
                {
                    shown.id = displays
                        .spawn_item(world, &bytes, &entry.display)
                        .unwrap_or_default();
                }
            }
        }
    }
}

impl BasinVisual {
    fn clear(&mut self, world: World<'_>, displays: Displays) {
        for shown in self.items.drain(..) {
            displays.remove(world, shown.id);
        }
        if let Some(id) = self.fluid_display.take() {
            displays.remove(world, id);
        }
    }

    fn sync_fluids(
        &mut self,
        world: World<'_>,
        displays: Displays,
        pos: Pos,
        fluids: &[FluidStack],
    ) {
        let Some(bytes) = fluid_stack(fluids) else {
            if let Some(id) = self.fluid_display.take() {
                displays.remove(world, id);
            }
            return;
        };
        if self
            .fluid_display
            .is_some_and(|id| displays.set_item(world, id, &bytes))
        {
            return;
        }
        let pose = ItemDisplay {
            position: [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.125,
                f64::from(pos.z) + 0.5,
            ],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
            context: 0,
            interpolation: 0,
        };
        self.fluid_display = displays.spawn_item(world, &bytes, &pose);
    }

    fn render(
        &mut self,
        world: World<'_>,
        displays: Displays,
        pos: Pos,
        time: u64,
        pending_updates: &mut Vec<(Pos, usize, ItemDisplayUpdate)>,
    ) {
        let mut index = 0;
        for (stack, pose) in poses(pos, &self.stacks, self.fluid_units, self.angle, time) {
            if let Some(shown) = self.items.get_mut(index) {
                if shown.stack != *stack {
                    let Ok(bytes) = display_stack(stack) else {
                        continue;
                    };
                    if !displays.set_item(world, shown.id, &bytes) {
                        displays.remove(world, shown.id);
                        shown.id = 0;
                    }
                    shown.stack = stack.clone();
                }
                if shown.id == 0 {
                    if let Ok(bytes) = display_stack(stack) {
                        shown.id = displays
                            .spawn_item(world, &bytes, &pose)
                            .unwrap_or_default();
                    }
                } else if shown.pose != pose {
                    pending_updates.push((
                        pos,
                        index,
                        ItemDisplayUpdate {
                            id: shown.id,
                            display: pose,
                        },
                    ));
                }
                shown.pose = pose;
            } else if let Ok(bytes) = display_stack(stack) {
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

/// A basin's interior is open, but its wire carrier may occlude the entire
/// cell. Sample illumination above it, without changing the saved stack.
fn display_stack(stack: &BasinStack) -> Result<Vec<u8>, fastnbt::error::Error> {
    let mut stack = stack.clone();
    let components = stack
        .components
        .get_or_insert_with(|| Value::Compound(HashMap::new()));
    if let Value::Compound(components) = components {
        let custom = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(HashMap::new()));
        if let Value::Compound(custom) = custom {
            custom.insert("moddedmc:display_light_above".into(), Value::Byte(1));
        }
    }
    fastnbt::to_bytes(&stack.nbt())
}

fn fluid_surface(units: u32) -> f32 {
    if units == 0 {
        return 0.0;
    }
    let fraction = (units as f32 / 2000.0).min(1.0);
    0.125 + 0.75 * (1.0 - (1.0 - fraction).powi(2))
}

/// The companion draws a generic textured fluid box, using the animated block atlas.
/// The ordered tank segments share one height and partition the interior by volume.
fn fluid_stack(fluids: &[FluidStack]) -> Option<Vec<u8>> {
    let total: u32 = fluids.iter().map(|fluid| fluid.amount).sum();
    if total == 0 {
        return None;
    }
    let mut x = -0.375_f32;
    let height = fluid_surface(total) - 0.125;
    let segments: Vec<_> = fluids
        .iter()
        .filter(|fluid| fluid.amount != 0)
        .map(|fluid| {
            let start = x;
            x += 0.75 * fluid.amount as f32 / total as f32;
            let (sprite, color, biome_water, emissive) = fluid_material(&fluid.id);
            let mut segment = fastnbt::nbt!({
                "sprite": sprite, "color": color, "water_tint": i8::from(biome_water),
                "emissive": i8::from(emissive), "x0": start, "x1": x.min(0.375),
            });
            if fluid.id == "create:potion"
                && let Some(Value::Compound(components)) = &fluid.components
                && let Some(contents) = components.get("minecraft:potion_contents")
                && let Value::Compound(fields) = &mut segment
            {
                fields.insert("potion_contents".into(), contents.clone());
            }
            segment
        })
        .collect();
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {"minecraft:custom_data": {
            "moddedmc:display_light_above": 1i8,
            "moddedmc:fluid_box": {"height": height, "depth": 0.375f32, "segments": segments}
        }}
    }))
    .ok()
}

fn fluid_material(id: &str) -> (String, i32, bool, bool) {
    match id {
        "minecraft:water" => ("minecraft:block/water_still".into(), 0xffffff, true, false),
        "minecraft:lava" => ("minecraft:block/lava_still".into(), 0xffffff, false, true),
        _ => {
            let native = moddedmc_api::fluid_world::require_native()
                .ok()
                .and_then(|native| native.definition(id));
            let (texture, color) = if let Some(native) = native {
                (native.still_texture, native.properties.tint_rgb as i32)
            } else {
                // Virtual Create fluids have no world state. Their released still sprites
                // are loaded through the pack's fluid sprite catalog.
                let id = if id == "minecraft:milk" {
                    "create:milk"
                } else {
                    id
                };
                let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", "water"));
                (format!("{namespace}:fluid/{path}_still"), 0xffffff)
            };
            let sprite = texture.split_once(':').map_or_else(
                || texture.clone(),
                |(namespace, path)| {
                    if path.starts_with("block/") {
                        texture.clone()
                    } else {
                        format!("{namespace}:block/moddedmc/fluid/{path}")
                    }
                },
            );
            (sprite, color, false, false)
        }
    }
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

    #[test]
    fn fluid_box_keeps_tank_order_and_proportional_widths() {
        let fluids = [
            FluidStack {
                id: "minecraft:water".into(),
                amount: 750,
                components: None,
            },
            FluidStack {
                id: "minecraft:lava".into(),
                amount: 250,
                components: None,
            },
        ];
        let bytes = fluid_stack(&fluids).unwrap();
        let decoded: Value = fastnbt::from_bytes(&bytes).unwrap();
        let expected = fastnbt::nbt!({
            "id": "minecraft:paper", "count": 1i32,
            "components": {"minecraft:custom_data": {"moddedmc:display_light_above": 1i8, "moddedmc:fluid_box": {
                "height": 0.5625f32, "depth": 0.375f32,
                "segments": [
                    {"sprite": "minecraft:block/water_still", "color": 0xffffffi32,
                     "water_tint": 1i8, "emissive": 0i8, "x0": -0.375f32, "x1": 0.1875f32},
                    {"sprite": "minecraft:block/lava_still", "color": 0xffffffi32,
                     "water_tint": 0i8, "emissive": 1i8, "x0": 0.1875f32, "x1": 0.375f32}
                ]
            }}}
        });
        assert_eq!(decoded, expected);
        assert!(fluid_stack(&[]).is_none());
    }
}
