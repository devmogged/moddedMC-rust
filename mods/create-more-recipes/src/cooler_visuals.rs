//! Stationary projection of the released SnowmanCoolerRenderer.
//! Viewer-local animation, full-bright lighting and scrolling flames need #926.
use super::{CoolerEntry, Heat};
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{Content, UNLOADED_STATE, World, WorldExtension},
    entities::{self, Entities, EntitiesExtension},
    stacks::{self, Displays, ItemDisplay},
};
use std::{collections::HashMap, sync::OnceLock};

static CONTENT: OnceLock<Content> = OnceLock::new();
static DISPLAYS: OnceLock<Displays> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
const PREFIX: &str = "cmr:moddedmc/parts/snowman_cooler/";

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::DescribeState)?;
    let _ = CONTENT.set(content);
    let _ = DISPLAYS.set(stacks::require_displays()?);
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Players)?;
    let _ = ENTITIES.set(entities);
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

fn facing_angle(facing: usize) -> f64 {
    [0., 90., 180., 270.][facing]
}

fn chase_angle(current: f64, target: f64, factor: f64, limit: f64) -> f64 {
    let delta = (target - current + 180.).rem_euclid(360.) - 180.;
    (current + (delta * factor).clamp(-limit, limit)).rem_euclid(360.)
}

fn head_y(pos: Pos, tick: u64, heat: Heat, animation: f64) -> f64 {
    let phase =
        (i64::from(pos.x) * 31 + i64::from(pos.y) * 17 + i64::from(pos.z)).rem_euclid(13) as f64;
    (tick as f64 / 16. + phase).sin() / if heat == Heat::Idle { 16. } else { 64. }
        - animation * 0.175 * 0.75
}

fn pose(pos: Pos, y: f64, yaw: f64, scale: f32) -> ItemDisplay {
    let half = (yaw.to_radians() * 0.5) as f32;
    ItemDisplay {
        position: [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5 + y,
            f64::from(pos.z) + 0.5,
        ],
        rotation: [0., half.sin(), 0., half.cos()],
        scale,
        context: 0,
        interpolation: 1,
    }
}

#[derive(Default)]
struct Part {
    id: Option<i32>,
    model: &'static str,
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
        model: &'static str,
        pose: ItemDisplay,
    ) {
        if let Some(id) = self.id
            && !displays.update(world, id, &pose)
        {
            self.id = None;
        }
        if self.id.is_none() || self.model != model {
            let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {"minecraft:item_model": format!("{PREFIX}{model}")}
            })) else {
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
            self.model = model;
        }
    }
}

#[derive(Default)]
pub(super) struct Visual {
    parts: [Part; 3],
    yaw: Option<f64>,
    animation: f64,
    stock: bool,
}

pub(super) fn tick(
    world: World<'_>,
    time: u64,
    coolers: &HashMap<Pos, CoolerEntry>,
    visuals: &mut HashMap<Pos, Visual>,
) {
    let (Some(&displays), Some(&entities)) = (DISPLAYS.get(), ENTITIES.get()) else {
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
    if coolers.is_empty() {
        return;
    }
    let players: Vec<_> = entities
        .players(world)
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |entity| entity.view())
                .flatten()
        })
        .map(|view| view.position)
        .collect();
    for (&pos, entry) in coolers {
        let visual = visuals.entry(pos).or_default();
        if visual.yaw.is_none() || time.is_multiple_of(10) {
            visual.stock = stock_keeper(world, pos);
        }
        let heat = if visual.stock && entry.state_heat == Heat::Idle {
            Heat::Fading
        } else {
            entry.state_heat
        };
        let active = entry.state_heat != Heat::Idle && active_above(world, pos);
        visual.animation += (if active { 1. } else { 0. } - visual.animation) * 0.25;
        let facing = facing_angle(entry.facing);
        // All viewers share one display. Use the nearest player until #926 can
        // reproduce the original independent camera-facing angles.
        let target = if active {
            facing
        } else {
            players
                .iter()
                .map(|p| {
                    let dx = p[0] - f64::from(pos.x) - 0.5;
                    let dz = p[2] - f64::from(pos.z) - 0.5;
                    (dx * dx + dz * dz, -dz.atan2(dx).to_degrees() - 90.)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map_or(facing, |(_, yaw)| yaw)
        };
        let yaw = chase_angle(
            visual.yaw.unwrap_or(facing),
            target,
            if active { 0.125 } else { 0.25 },
            if active { f64::MAX } else { 5. },
        );
        visual.yaw = Some(yaw);
        let y = head_y(pos, time, heat, visual.animation);
        let inert = heat == Heat::Idle;
        visual.parts[0].show(
            world,
            displays,
            model(heat, visual.animation * 0.175 > 0.125),
            pose(pos, y, yaw, 1.),
        );
        if entry.goggles {
            visual.parts[1].show(
                world,
                displays,
                if inert { "goggles_small" } else { "goggles" },
                // Anchor inside the cooler, near the actual goggles geometry.
                // The model is translated up by four pixels to preserve its pose.
                pose(pos, y + 0.25, yaw, 1.),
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
                hat,
                pose(
                    pos,
                    y + if inert { 0.5 } else { 0.75 },
                    yaw + 180.,
                    if inert { 0.75 } else { 1. },
                ),
            );
        } else {
            visual.parts[2].clear(world, displays);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_head_models_and_motion() {
        assert_eq!(model(Heat::Idle, true), "inert");
        assert_eq!(model(Heat::Fading, false), "idle");
        assert_eq!(model(Heat::Cooling, true), "active");
        assert_eq!(model(Heat::Freezing, false), "super");
        assert_eq!(model(Heat::Freezing, true), "super_active");
        assert_eq!(chase_angle(350., 10., 0.25, 5.), 355.);
        assert_eq!(chase_angle(10., 350., 0.25, 5.), 5.);
        let pos = Pos { x: 0, y: 0, z: 0 };
        assert_eq!(head_y(pos, 0, Heat::Cooling, 1.), -0.175 * 0.75);
    }

    #[test]
    fn goggles_anchor_stays_in_cooler_through_head_animation() {
        let pos = Pos { x: 0, y: 149, z: 1 };
        for heat in [Heat::Idle, Heat::Fading, Heat::Cooling, Heat::Freezing] {
            for animation in [0., 0.5, 1.] {
                for time in 0..128 {
                    let y = head_y(pos, time, heat, animation);
                    let display = pose(pos, y + 0.25, 0., 1.);
                    assert_eq!(display.position[1].floor(), f64::from(pos.y));
                }
            }
        }
    }
}
