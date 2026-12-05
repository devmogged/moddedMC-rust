//! CMR 1.2.1-fix1's three stationary Block Spout nozzle partials.
use super::BlockSpoutEntry;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::World,
    stacks::{self, Displays, ItemDisplay},
};
use std::{collections::HashMap, sync::OnceLock};

static DISPLAYS: OnceLock<Displays> = OnceLock::new();
const PARTS: [&str; 3] = ["top", "middle", "bottom"];

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = DISPLAYS.set(stacks::require_displays()?);
    Ok(())
}

/// Released BlockSpoutRenderer's squeeze curve, multiplied by half a block.
fn bottom_offset(ticks: i32) -> f64 {
    match ticks {
        1..=10 => -f64::from(ticks) / 20.,
        11..=90 => -0.5,
        91..=100 => -f64::from(100 - ticks) / 20.,
        _ => 0.,
    }
}

#[derive(Default)]
pub(super) struct Visual {
    parts: [Option<i32>; 3],
}

impl Visual {
    fn clear(&mut self, world: World<'_>, displays: Displays) {
        for id in self.parts.iter_mut().filter_map(Option::take) {
            displays.remove(world, id);
        }
    }

    fn show(&mut self, world: World<'_>, displays: Displays, pos: Pos, ticks: i32) {
        for (index, (slot, model)) in self.parts.iter_mut().zip(PARTS).enumerate() {
            let pose = ItemDisplay {
                position: [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 0.5 + if index == 2 { bottom_offset(ticks) } else { 0. },
                    f64::from(pos.z) + 0.5,
                ],
                rotation: [0., 0., 0., 1.],
                scale: 1.,
                context: 0,
                interpolation: 1,
            };
            if let Some(id) = *slot
                && displays.update(world, id, &pose)
            {
                continue;
            }
            let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {"minecraft:item_model": format!("cmr:moddedmc/parts/block_spout/{model}")}
            })) else {
                continue;
            };
            *slot = displays.spawn_item(world, &stack, &pose);
        }
    }
}

pub(super) fn tick(
    world: World<'_>,
    spouts: &HashMap<Pos, BlockSpoutEntry>,
    visuals: &mut HashMap<Pos, Visual>,
) {
    let Some(&displays) = DISPLAYS.get() else {
        return;
    };
    visuals.retain(|pos, visual| {
        if spouts.contains_key(pos) {
            true
        } else {
            visual.clear(world, displays);
            false
        }
    });
    for (&pos, entry) in spouts {
        visuals
            .entry(pos)
            .or_default()
            .show(world, displays, pos, entry.spout.processing_ticks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_squeeze_curve_and_endpoints() {
        for (ticks, offset) in [
            (-1, 0.),
            (0, 0.),
            (1, -0.05),
            (5, -0.25),
            (10, -0.5),
            (50, -0.5),
            (90, -0.5),
            (95, -0.25),
            (99, -0.05),
            (100, 0.),
            (101, 0.),
        ] {
            assert_eq!(bottom_offset(ticks), offset);
        }
    }
}
