//! Released CEI 2.5.4 printer nozzle and piston partials.
use crate::enchanting::LegacyRandom;
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{self, ContentEvent, World},
    effects::{self, Effects, SOUND_BLOCKS},
    stacks::{self, Displays, ItemDisplay, ItemStacks},
};
use std::{
    collections::{HashMap, hash_map::RandomState},
    hash::{BuildHasher, Hasher},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

static DISPLAYS: OnceLock<Displays> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
const PARTS: [&str; 3] = ["nozzle_top", "nozzle_bottom", "piston"];
type Tag = HashMap<String, Value>;
type WorldVisuals = HashMap<Pos, Visual>;
static WORLDS: LazyLock<Mutex<HashMap<usize, WorldVisuals>>> = LazyLock::new(Mutex::default);

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = DISPLAYS.set(stacks::require_displays()?);
    let _ = STACKS.set(stacks::require()?);
    let _ = EFFECTS.set(effects::require()?);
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

fn normal(facing: usize) -> [f32; 3] {
    [[0., 0., -1.], [1., 0., 0.], [0., 0., 1.], [-1., 0., 0.]][facing]
}

fn template_center(facing: usize) -> [f32; 3] {
    normal(facing).map(|v| 0.5 + v * 7.5 / 16.)
}

pub(super) fn template_hit(facing: usize, hit: [f32; 3]) -> bool {
    hit.into_iter()
        .zip(template_center(facing))
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f32>()
        < 0.25_f32.powi(2)
}

fn template_pose(pos: Pos, facing: usize, block_item: bool) -> ItemDisplay {
    // CenteredSideValueBoxTransform at (8,8,15.5)/16 on the selected face.
    // ValueBoxRenderer uses the released 0.5 value-box scale, with its
    // flat-item size and outward offset; compensate stock display's Y half-turn.
    let scale = 0.5 * (if block_item { 1. } else { 0.5 } + 1. / 64.);
    let center = template_center(facing);
    let normal = normal(facing);
    let yaw = [180_f32, 90., 0., -90.][facing];
    let (sy, cy) = (yaw.to_radians() * 0.5).sin_cos();
    let offset = if block_item { 0. } else { 0.15 * scale };
    let block = [pos.x, pos.y, pos.z];
    ItemDisplay {
        position: std::array::from_fn(|i| {
            f64::from(block[i]) + f64::from(center[i] + normal[i] * offset)
        }),
        rotation: [0., sy, 0., cy],
        scale,
        context: 8,
        interpolation: 0,
    }
}

fn printer_sound(world: World<'_>, pos: Pos) {
    if let Some(&effects) = EFFECTS.get() {
        let mut rng = LegacyRandom::new(RandomState::new().build_hasher().finish() as i64);
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5),
            "create:spout",
            SOUND_BLOCKS,
            0.75,
            0.9 + 0.2 * rng.float(),
        );
    }
}

#[derive(Default)]
struct Visual {
    parts: [Option<i32>; 3],
    tank: crate::printer_tank_visual::TankVisual,
    template: Option<(i32, usize, Value)>,
    last_ticks: Option<i32>,
}

impl Visual {
    fn clear(&mut self, world: World<'_>, displays: Displays) {
        for id in self.parts.iter_mut().filter_map(Option::take) {
            displays.remove(world, id);
        }
        self.tank.clear(world, displays);
        if let Some((id, _, _)) = self.template.take() {
            displays.remove(world, id);
        }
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

    fn show_template(
        &mut self,
        world: World<'_>,
        displays: Displays,
        pos: Pos,
        facing: usize,
        sample: Option<&Value>,
    ) {
        let sample = sample.filter(|value| {
            matches!(value, Value::Compound(stack) if matches!(stack.get("id"), Some(Value::String(id)) if id != "minecraft:air") && matches!(stack.get("count"), Some(Value::Int(n)) if *n > 0))
        });
        if let Some(sample) = sample {
            if self
                .template
                .as_ref()
                .is_some_and(|(_, face, old)| *face == facing && old == sample)
            {
                return;
            }
            if let Some((id, _, _)) = self.template.take() {
                displays.remove(world, id);
            }
            let Ok(bytes) = fastnbt::to_bytes(sample) else {
                return;
            };
            // Use the same block-item classification as Create's factory value box.
            let block_item = STACKS
                .get()
                .and_then(|stacks| stacks.info(&bytes))
                .is_some_and(|info| info.block);
            let pose = template_pose(pos, facing, block_item);
            if let Some(id) = displays.spawn_item(world, &bytes, &pose) {
                self.template = Some((id, facing, sample.clone()));
            }
        } else if let Some((id, _, _)) = self.template.take() {
            displays.remove(world, id);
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
        // A restored in-progress operation does not replay the start sound.
        // Observe committed state rather than playing it from a transport proposal.
        if visual
            .last_ticks
            .is_some_and(|previous| ticks >= 0 && ticks > previous)
        {
            printer_sound(world, pos);
        }
        visual.last_ticks = Some(ticks);
        visual.show(world, displays, pos, ticks);
        visual.tank.tick(world, displays, pos, data.as_ref());
        if let Some(facing) = crate::printer::kind(snapshot.state) {
            visual.show_template(
                world,
                displays,
                pos,
                facing,
                data.as_ref().and_then(|data| data.get("PrintingTemplate")),
            );
        }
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

    #[test]
    fn released_template_hit_is_spherical_and_face_relative() {
        for facing in 0..4 {
            let mut center = template_center(facing);
            let normal = normal(facing);
            for i in 0..3 {
                center[i] += normal[i] / 32.;
            }
            assert!(template_hit(facing, center));
            center[1] += 0.24;
            assert!(template_hit(facing, center));
            center[1] += 0.01;
            assert!(!template_hit(facing, center));
        }
        assert!(!template_hit(0, [0.74, 0.74, 0.]));
    }
}
