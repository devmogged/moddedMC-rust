//! Stationary SnowmanCoolerRenderer. Each companion turns toward its own viewer.
use super::{CoolerEntry, Heat};
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{Content, UNLOADED_STATE, World, WorldExtension},
    stacks::{self, Displays, ItemDisplay},
};
use std::{collections::HashMap, sync::OnceLock};

static CONTENT: OnceLock<Content> = OnceLock::new();
static DISPLAYS: OnceLock<Displays> = OnceLock::new();
const PREFIX: &str = "cmr:moddedmc/parts/snowman_cooler/";

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::DescribeState)?;
    let _ = CONTENT.set(content);
    let _ = DISPLAYS.set(stacks::require_displays()?);
    Ok(())
}

fn model(heat: Heat, active: bool) -> &'static str {
    match (heat, active) {
        (Heat::Idle, _) => "inert",
        (Heat::Freezing, true) => "super_active",
        (Heat::Freezing, false) => "super",
        (_, true) => "active",
        (_, false) => "idle",
    }
}

fn is_block(world: World<'_>, pos: Pos, names: &[&str]) -> bool {
    let mut state = [UNLOADED_STATE];
    world.read(&[pos], &mut state)
        && state[0] != UNLOADED_STATE
        && CONTENT
            .get()
            .and_then(|api| api.describe_state(state[0]))
            .is_some_and(|s| s.split('[').next().is_some_and(|id| names.contains(&id)))
}

fn active_above(world: World<'_>, pos: Pos) -> bool {
    is_block(
        world,
        Pos {
            y: pos.y.saturating_add(1),
            ..pos
        },
        &[
            "create:basin",
            "create:fluid_tank",
            "create:creative_fluid_tank",
        ],
    )
}

fn stock_keeper(world: World<'_>, pos: Pos) -> bool {
    [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
        .into_iter()
        .any(|(x, z)| {
            is_block(
                world,
                Pos {
                    x: pos.x.saturating_add(x),
                    z: pos.z.saturating_add(z),
                    ..pos
                },
                &["create:stock_ticker"],
            )
        })
}

fn head_y(pos: Pos, tick: u64, heat: Heat, animation: f64) -> f64 {
    let phase =
        (i64::from(pos.x) * 31 + i64::from(pos.y) * 17 + i64::from(pos.z)).rem_euclid(13) as f64;
    (tick as f64 / 16. + phase).sin() / if heat == Heat::Idle { 16. } else { 64. }
        - animation * 0.175 * 0.75
}

fn pose(pos: Pos, y: f64, scale: f32) -> ItemDisplay {
    ItemDisplay {
        position: [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5 + y,
            f64::from(pos.z) + 0.5,
        ],
        rotation: [0., 0., 0., 1.],
        scale,
        context: 0,
        interpolation: 1,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Appearance {
    model: &'static str,
    facing: usize,
    active: bool,
    parent: Option<i32>,
    flame: Option<Heat>,
}

impl Appearance {
    fn stack(self) -> Option<Vec<u8>> {
        let hat = matches!(self.model, "train_hat" | "logistics_hat");
        let yaw = [0.0f32, 270.0, 180.0, 90.0][self.facing];
        let mut data = fastnbt::nbt!({
            "moddedmc:display_full_bright": 1i8,
            "moddedmc:display_motion": {
                "parent": self.parent.unwrap_or(-1),
                "yaw": yaw,
                "offset": if hat { 180.0f32 } else { 0.0 },
                "follow": i8::from(!self.active),
                "rate": if self.active { 0.125f32 } else { 0.25 },
                "limit": if self.active { 180.0f32 } else { 5.0 },
                "corner_origin": i8::from(self.flame.is_some())
            }
        });
        if let (Some(heat), fastnbt::Value::Compound(fields)) = (self.flame, &mut data) {
            // Each 32px texture repeats a 16px tile in both directions.
            let speed = 1.0 / 32.0 + heat as u8 as f32 / 64.0;
            fields.insert(
                "moddedmc:display_sheet".into(),
                fastnbt::nbt!({
                    "scale": 0.5f32, "u": speed / 2.0, "v": speed
                }),
            );
        }
        fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper", "count": 1i32,
            "components": {
                "minecraft:item_model": format!("{PREFIX}{}", self.model),
                "minecraft:custom_data": data
            }
        }))
        .ok()
    }
}

#[derive(Default)]
struct Part {
    id: Option<i32>,
    appearance: Option<Appearance>,
}
impl Part {
    fn clear(&mut self, world: World<'_>, displays: Displays) {
        if let Some(id) = self.id.take() {
            displays.remove(world, id);
        }
    }
    fn show(
        &mut self,
        world: World<'_>,
        displays: Displays,
        appearance: Appearance,
        pose: ItemDisplay,
    ) {
        if let Some(id) = self.id
            && !displays.update(world, id, &pose)
        {
            self.id = None;
        }
        if self.id.is_none() || self.appearance != Some(appearance) {
            let Some(stack) = appearance.stack() else {
                return;
            };
            if let Some(id) = self.id
                && !displays.set_item(world, id, &stack)
            {
                self.clear(world, displays);
            }
            if self.id.is_none() {
                self.id = displays.spawn_item(world, &stack, &pose);
            }
            self.appearance = Some(appearance);
        }
    }
}

#[derive(Default)]
pub(super) struct Visual {
    parts: [Part; 4],
    animation: f64,
    stock: bool,
}

pub(super) fn tick(
    world: World<'_>,
    time: u64,
    coolers: &HashMap<Pos, CoolerEntry>,
    visuals: &mut HashMap<Pos, Visual>,
) {
    let Some(&displays) = DISPLAYS.get() else {
        return;
    };
    visuals.retain(|pos, visual| {
        if coolers.contains_key(pos) {
            true
        } else {
            for part in &mut visual.parts {
                part.clear(world, displays);
            }
            false
        }
    });
    for (&pos, entry) in coolers {
        let visual = visuals.entry(pos).or_default();
        if visual.parts[0].id.is_none() || time.is_multiple_of(10) {
            visual.stock = stock_keeper(world, pos);
        }
        let heat = if visual.stock && entry.state_heat == Heat::Idle {
            Heat::Fading
        } else {
            entry.state_heat
        };
        let active = entry.state_heat != Heat::Idle && active_above(world, pos);
        visual.animation += (if active { 1. } else { 0. } - visual.animation) * 0.25;
        let y = head_y(pos, time, heat, visual.animation);
        let inert = heat == Heat::Idle;
        let above = visual.animation * 0.175 > 0.125;
        let mut appearance = Appearance {
            model: model(heat, above),
            facing: entry.facing,
            active,
            parent: None,
            flame: None,
        };
        visual.parts[0].show(world, displays, appearance, pose(pos, y, 1.));
        appearance.parent = visual.parts[0].id;
        if entry.goggles {
            visual.parts[1].show(
                world,
                displays,
                Appearance {
                    model: if inert { "goggles_small" } else { "goggles" },
                    ..appearance
                },
                // Anchor inside the cooler, near the actual goggles geometry.
                // The model is translated up by four pixels to preserve its pose.
                pose(pos, y + 0.25, 1.),
            );
        } else {
            visual.parts[1].clear(world, displays);
        }
        let hat = if entry.train_hat {
            Some("train_hat")
        } else if visual.stock {
            Some("logistics_hat")
        } else {
            None
        };
        if let Some(hat) = hat {
            visual.parts[2].show(
                world,
                displays,
                Appearance {
                    model: hat,
                    ..appearance
                },
                pose(
                    pos,
                    y + if inert { 0.5 } else { 0.75 },
                    if inert { 0.75 } else { 1. },
                ),
            );
        } else {
            visual.parts[2].clear(world, displays);
        }
        if above && !inert {
            visual.parts[3].show(
                world,
                displays,
                Appearance {
                    model: if heat == Heat::Freezing {
                        "flame_super"
                    } else {
                        "flame"
                    },
                    flame: Some(heat),
                    ..appearance
                },
                pose(pos, 0., 1.),
            );
        } else {
            visual.parts[3].clear(world, displays);
        }
    }
}
