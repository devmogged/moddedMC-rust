//! Released CEI 2.5.4 printer nozzle and piston partials.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{self, ContentEvent, World},
    stacks::{self, Displays, ItemDisplay},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

static DISPLAYS: OnceLock<Displays> = OnceLock::new();
const PARTS: [&str; 3] = ["nozzle_top", "nozzle_bottom", "piston"];
type Tag = HashMap<String, Value>;
type WorldVisuals = HashMap<Pos, Visual>;
static WORLDS: LazyLock<Mutex<HashMap<usize, WorldVisuals>>> = LazyLock::new(Mutex::default);

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = DISPLAYS.set(stacks::require_displays()?);
    Ok(())
}

// PrinterRenderer.getProgress in the Fabric release. The nozzle transforms
// accumulate because the two partials are rendered in the same pose stack.
fn offsets(ticks: i32) -> [f64; 3] {
    let progress = match ticks {
        1..=4 => f64::from(ticks) / 5.,
        5..=45 => 1.,
        46..=49 => f64::from(50 - ticks) / 5.,
        _ => 0.,
    };
    [3. * progress / 32., 6. * progress / 32., -progress / 2.]
}

#[derive(Default)]
struct Visual {
    parts: [Option<i32>; 3],
    tank: crate::printer_tank_visual::TankVisual,
}

impl Visual {
    fn clear(&mut self, world: World<'_>, displays: Displays) {
        for id in self.parts.iter_mut().filter_map(Option::take) {
            displays.remove(world, id);
        }
        self.tank.clear(world, displays);
    }

    fn show(&mut self, world: World<'_>, displays: Displays, pos: Pos, ticks: i32) {
        for ((slot, part), dy) in self.parts.iter_mut().zip(PARTS).zip(offsets(ticks)) {
            let pose = ItemDisplay {
                position: [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 0.5 + dy,
                    f64::from(pos.z) + 0.5,
                ],
                rotation: [0., 0., 0., 1.],
                scale: 1.,
                context: 0,
                interpolation: 1,
            };
            if let Some(id) = *slot {
                if displays.update(world, id, &pose) {
                    continue;
                }
                displays.remove(world, id);
                *slot = None;
            }
            let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {
                    "minecraft:item_model": format!("create_enchantment_industry:moddedmc/parts/printer/{part}"),
                    "minecraft:custom_data": {"moddedmc:display_light_exterior": 1i8}
                }
            })) else {
                continue;
            };
            *slot = displays.spawn_item(world, &stack, &pose);
        }
    }
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    let Some(&displays) = DISPLAYS.get() else {
        return;
    };
    let mut worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let visuals = worlds.entry(world.id()).or_default();
    for event in events {
        if event.reason == content::UNLOADED {
            if let Some(mut visual) = visuals.remove(&event.position) {
                visual.clear(world, displays);
            }
        } else if matches!(
            event.reason,
            content::LOADED | content::STATE_CHANGED | content::MOVED_STATE_CHANGED
        ) && crate::printer::is_state(event.state)
        {
            visuals.entry(event.position).or_default();
        }
    }
    visuals.retain(|&pos, visual| {
        let Some(snapshot) = world
            .entity_snapshot(pos)
            .filter(|s| crate::printer::is_state(s.state))
        else {
            visual.clear(world, displays);
            return false;
        };
        let data = fastnbt::from_bytes::<Tag>(&snapshot.nbt).ok();
        let ticks = data
            .as_ref()
            .and_then(|data| match data.get("ProcessingTicks") {
                Some(Value::Int(ticks)) if data.contains_key("ActivePrinting") => Some(*ticks),
                _ => None,
            })
            .unwrap_or(-1);
        visual.show(world, displays, pos, ticks);
        visual.tank.tick(world, displays, pos, data.as_ref());
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_piston_and_accumulated_nozzle_offsets() {
        for (ticks, expected) in [
            (-1, [0., 0., 0.]),
            (0, [0., 0., 0.]),
            (5, [0.09375, 0.1875, -0.5]),
            (25, [0.09375, 0.1875, -0.5]),
            (45, [0.09375, 0.1875, -0.5]),
            (50, [0., 0., 0.]),
        ] {
            assert_eq!(offsets(ticks), expected);
        }
        assert_eq!(offsets(1), offsets(49));
        assert_eq!(offsets(4), offsets(46));
        assert!(offsets(49)[2] > offsets(46)[2]);
    }
}
