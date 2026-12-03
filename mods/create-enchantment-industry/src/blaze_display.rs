//! Floating processing stacks from the CEI 2.5.4 Blaze machine renderers.
use crate::blaze_automation::Machine;
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::World,
    entities::{self, Entities, EntitiesExtension},
    stacks::{self, Displays, ItemDisplay},
};
use std::{collections::HashMap, sync::OnceLock};

type Tag = HashMap<String, Value>;
static DISPLAYS: OnceLock<Displays> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
const SLOTS: [&str; 4] = ["Input0", "Input1", "Output0", "Output1"];

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Players)?;
    let _ = ENTITIES.set(entities);
    let _ = DISPLAYS.set(stacks::require_displays()?);
    Ok(())
}

pub(super) fn has_viewers(world: World<'_>) -> bool {
    ENTITIES.get().is_some_and(|e| !e.players(world).is_empty())
}

struct Rendered {
    id: i32,
    stack: Value,
}

#[derive(Default)]
pub(super) struct FloatingStacks([Option<Rendered>; 4]);

fn pose(pos: Pos, slot: usize, processing: i32, ticks: u64) -> ItemDisplay {
    let slot = slot as f32;
    let animation = if processing == -1 {
        (-slot * std::f32::consts::FRAC_PI_2).sin()
    } else {
        (processing as f32 / 20. + slot * std::f32::consts::PI).sin()
    };
    let phase = (ticks % 72) as f32 * 5. + slot * 180.;
    let (sx, cx) = ((phase + pos.x.rem_euclid(360) as f32).to_radians() * 0.5).sin_cos();
    let (sz, cz) = ((phase + pos.z.rem_euclid(360) as f32).to_radians() * 0.5).sin_cos();
    ItemDisplay {
        position: [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 1.25 + f64::from(1. + animation) * 0.25,
            f64::from(pos.z) + 0.5,
        ],
        rotation: [sx * cz, -sx * sz, cx * sz, cx * cz],
        scale: 0.5,
        context: 8, // FIXED
        interpolation: 1,
    }
}

impl FloatingStacks {
    pub(super) fn clear(&mut self, world: World<'_>) {
        if let Some(&displays) = DISPLAYS.get() {
            for slot in &mut self.0 {
                if let Some(rendered) = slot.take() {
                    displays.remove(world, rendered.id);
                }
            }
        }
    }

    pub(super) fn render(
        &mut self,
        world: World<'_>,
        pos: Pos,
        machine: Machine,
        data: &Tag,
        ticks: u64,
    ) {
        let Some(&displays) = DISPLAYS.get() else {
            return;
        };
        let processing = match data.get("ProcessingTime") {
            Some(Value::Int(time)) => *time,
            _ => -1,
        };
        for (index, rendered) in self.0.iter_mut().enumerate() {
            let key = if machine == Machine::Forger {
                SLOTS.get(index).copied()
            } else {
                (index == 0).then_some("HeldItem")
            };
            let stack = key.and_then(|key| data.get(key)).filter(|value| {
                matches!(value, Value::Compound(tag) if matches!(tag.get("count"), Some(Value::Int(count)) if *count > 0))
            });
            if let Some(stack) = stack {
                let shown = pose(pos, index, processing, ticks);
                if let Some(old) = rendered {
                    let live = displays.update(world, old.id, &shown);
                    if live && old.stack == *stack {
                        continue;
                    }
                    if live
                        && let Ok(bytes) = fastnbt::to_bytes(stack)
                        && displays.set_item(world, old.id, &bytes)
                    {
                        old.stack = stack.clone();
                        continue;
                    }
                    displays.remove(world, old.id);
                }
                *rendered = fastnbt::to_bytes(stack)
                    .ok()
                    .and_then(|bytes| displays.spawn_item(world, &bytes, &shown))
                    .map(|id| Rendered {
                        id,
                        stack: stack.clone(),
                    });
            } else if let Some(old) = rendered.take() {
                displays.remove(world, old.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_idle_heights_and_rotation() {
        let pos = Pos { x: 0, y: 100, z: 0 };
        for (slot, height) in [101.5, 101.25, 101.5, 101.75].into_iter().enumerate() {
            let display = pose(pos, slot, -1, 0);
            assert!((display.position[1] - height).abs() < 1e-6);
            assert_eq!(display.scale, 0.5);
            assert_eq!(display.context, 8);
            let norm: f32 = display.rotation.iter().map(|v| v * v).sum();
            assert!((norm - 1.).abs() < 1e-6);
        }
        assert_ne!(pose(pos, 0, -1, 0).rotation, pose(pos, 0, -1, 1).rotation);
        assert!(pose(pos, 0, 31, 0).position[1] > 101.74);
        assert!(pose(pos, 1, 31, 0).position[1] < 101.26);
    }
}
