//! Stationary projection of the released LiquidBlazeBurnerRenderer parts.
//! Transient displays carry the discrete head, hat, goggles, animated rods
//! and locally scrolling flame. Viewer-local head tracking remains client work.
use super::{Heat, Spec};
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{Content, UNLOADED_STATE, World, WorldExtension},
    entities::{self, Entities, EntitiesExtension},
    stacks::{self, Displays, ItemDisplay},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

static CONTENT: OnceLock<Content> = OnceLock::new();
static DISPLAYS: OnceLock<Displays> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
type WorldVisuals = HashMap<Pos, Visual>;
static LIVE: LazyLock<Mutex<HashMap<usize, WorldVisuals>>> = LazyLock::new(Mutex::default);

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::DescribeState)?;
    let _ = CONTENT.set(content);
    let _ = DISPLAYS.set(stacks::require_displays()?);
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    let _ = ENTITIES.set(entities);
    Ok(())
}

const PREFIX: &str = "createaddition:moddedmc/parts/liquid_burner/";

fn part_model(heat: Heat, active: bool) -> &'static str {
    match (heat, active) {
        (Heat::None | Heat::Smouldering, _) => "inert",
        (Heat::Kindled, true) => "active",
        (Heat::Seething, true) => "super_active",
        (Heat::Seething, false) => "super",
        _ => "idle",
    }
}

fn valid_above(world: World<'_>, pos: Pos) -> bool {
    let above = Pos {
        y: pos.y.saturating_add(1),
        ..pos
    };
    let mut state = [UNLOADED_STATE];
    if !world.read(&[above], &mut state) || state[0] == UNLOADED_STATE {
        return false;
    }
    CONTENT
        .get()
        .and_then(|api| api.describe_state(state[0]))
        .is_some_and(|selector| {
            matches!(
                selector.split('[').next(),
                Some("create:basin" | "create:fluid_tank" | "create:creative_fluid_tank")
            )
        })
}

fn yaw(facing: usize, hat: bool) -> [f32; 4] {
    // Source starts at horizontalAngle(FACING) + 180; the hat adds another pi.
    let angle = [0., 180., 270., 90.][facing] + if hat { 180. } else { 0. };
    let half = (angle as f32).to_radians() * 0.5;
    [0., half.sin(), 0., half.cos()]
}

fn pose(pos: Pos, spec: Spec, active: bool, tick: u64, part: usize) -> ItemDisplay {
    let inert = spec.heat == Heat::Smouldering;
    let bob = bob_angle(pos, tick).sin() / if inert { 16. } else { 64. };
    let head_y = bob - if active { 0.175 * 0.75 } else { 0. };
    let (dy, scale) = match part {
        1 => (
            if inert { 0.5 } else { 0.75 },
            if inert { 0.75 } else { 1. },
        ),
        2 => (0.5, 1.),
        _ => (0., 1.),
    };
    ItemDisplay {
        position: [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5 + head_y + dy,
            f64::from(pos.z) + 0.5,
        ],
        rotation: yaw(spec.facing, part == 1),
        scale,
        context: 0,
        interpolation: 1,
    }
}

fn rod_models(heat: Heat) -> [Option<&'static str>; 2] {
    match heat {
        Heat::None | Heat::Smouldering => [None; 2],
        Heat::Seething => [Some("super_rods_small"), Some("super_rods_large")],
        _ => [Some("rods_small"), Some("rods_large")],
    }
}

fn flame_model(heat: Heat, active: bool) -> Option<&'static str> {
    if !active {
        return None;
    }
    match heat {
        Heat::Fading => Some("flame_fading"),
        Heat::Kindled => Some("flame_kindled"),
        Heat::Seething => Some("flame_seething"),
        _ => None,
    }
}

fn flame_pose(pos: Pos, spec: Spec) -> ItemDisplay {
    ItemDisplay {
        position: [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        ],
        rotation: yaw(spec.facing, false),
        scale: 1.,
        context: 0,
        interpolation: 1,
    }
}

fn bob_angle(pos: Pos, tick: u64) -> f64 {
    // Java offsets the local render clock by an entity hash. A stable position
    // phase avoids synchronizing all native burners and survives reload.
    let phase =
        (i64::from(pos.x) * 31 + i64::from(pos.y) * 17 + i64::from(pos.z)).rem_euclid(13) as f64;
    (tick as f64 / 16. + phase).rem_euclid(std::f64::consts::TAU)
}

fn rod_pose(pos: Pos, active: bool, tick: u64, small: bool) -> ItemDisplay {
    let angle = bob_angle(pos, tick);
    let bob = (angle
        + if small {
            std::f64::consts::PI
        } else {
            std::f64::consts::FRAC_PI_2
        })
    .sin()
        / 64.;
    let height = if active { 0.175 } else { 0. } + if small { 0.125 } else { -3. / 16. };
    ItemDisplay {
        position: [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5 + bob + height,
            f64::from(pos.z) + 0.5,
        ],
        rotation: [0., 0., 0., 1.],
        scale: 1.,
        context: 0,
        interpolation: 1,
    }
}

#[derive(Default)]
struct Part {
    id: Option<i32>,
    model: &'static str,
    pose: Option<ItemDisplay>,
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
        entities: Entities,
        model: &'static str,
        pose: ItemDisplay,
    ) {
        if self
            .id
            .is_some_and(|id| entities.with_entity(world, id, |_| ()).is_none())
        {
            self.id = None;
        }
        if self.id.is_some() && self.model == model && self.pose == Some(pose) {
            return;
        }
        if let Some(id) = self.id
            && self.pose != Some(pose)
            && !displays.update(world, id, &pose)
        {
            self.id = None;
        }
        if self.id.is_none() || self.model != model {
            let full = format!("{PREFIX}{model}");
            let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {"minecraft:item_model": full}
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
        }
        self.model = model;
        self.pose = Some(pose);
    }
}

#[derive(Default)]
struct Visual([Part; 6]);
impl Visual {
    fn clear(&mut self, world: World<'_>, displays: Displays) {
        for part in &mut self.0 {
            part.clear(world, displays);
        }
    }
}

pub(super) fn tick(world: World<'_>, tick: u64, visible: &[(Pos, Spec, bool)]) {
    let (Some(&displays), Some(&entities)) = (DISPLAYS.get(), ENTITIES.get()) else {
        return;
    };
    let mut all = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let visuals = all.entry(world.id()).or_default();
    let mut seen = std::collections::HashSet::with_capacity(visible.len());
    for &(pos, spec, goggles) in visible {
        if spec.heat == Heat::None {
            continue;
        }
        seen.insert(pos);
        let active = spec.heat != Heat::Smouldering && valid_above(world, pos);
        let visual = visuals.entry(pos).or_default();
        let rods = rod_models(spec.heat);
        let parts = [
            Some(part_model(spec.heat, active)),
            Some("hat"),
            goggles.then_some(if spec.heat == Heat::Smouldering {
                "goggles_small"
            } else {
                "goggles"
            }),
            rods[0],
            rods[1],
            flame_model(spec.heat, active),
        ];
        for (index, model) in parts.into_iter().enumerate() {
            if let Some(model) = model {
                visual.0[index].show(
                    world,
                    displays,
                    entities,
                    model,
                    if index < 3 {
                        pose(pos, spec, active, tick, index)
                    } else if index < 5 {
                        rod_pose(pos, active, tick, index == 3)
                    } else {
                        flame_pose(pos, spec)
                    },
                );
            } else {
                visual.0[index].clear(world, displays);
            }
        }
    }
    visuals.retain(|pos, visual| {
        let keep = seen.contains(pos);
        if !keep {
            visual.clear(world, displays);
        }
        keep
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flame_is_only_present_beneath_a_valid_machine_when_heated() {
        assert_eq!(flame_model(Heat::None, true), None);
        assert_eq!(flame_model(Heat::Smouldering, true), None);
        for (heat, name) in [
            (Heat::Fading, "flame_fading"),
            (Heat::Kindled, "flame_kindled"),
            (Heat::Seething, "flame_seething"),
        ] {
            assert_eq!(flame_model(heat, false), None);
            assert_eq!(flame_model(heat, true), Some(name));
        }
        let p = Pos {
            x: 3,
            y: 100,
            z: -2,
        };
        let spec = Spec {
            heat: Heat::Kindled,
            facing: 2,
        };
        assert_eq!(flame_pose(p, spec).position, [3.5, 100.5, -1.5]);
        assert_eq!(flame_pose(p, spec).rotation, yaw(2, false));
    }
    #[test]
    fn released_discrete_head_selection_and_offsets() {
        assert_eq!(part_model(Heat::Smouldering, false), "inert");
        assert_eq!(part_model(Heat::Fading, true), "idle");
        assert_eq!(part_model(Heat::Kindled, false), "idle");
        assert_eq!(part_model(Heat::Kindled, true), "active");
        assert_eq!(part_model(Heat::Seething, false), "super");
        assert_eq!(part_model(Heat::Seething, true), "super_active");
        let pos = Pos { x: 0, y: 0, z: 0 };
        let spec = Spec {
            heat: Heat::Smouldering,
            facing: 0,
        };
        assert_eq!(pose(pos, spec, false, 0, 0).position, [0.5; 3]);
        assert_eq!(pose(pos, spec, false, 0, 1).scale, 0.75);
        assert_eq!(pose(pos, spec, false, 0, 2).position, [0.5, 1., 0.5]);
        let head = pose(pos, spec, false, 25, 0).position[1];
        assert!((head - 0.5625).abs() < 0.00001);
        assert!((pose(pos, spec, false, 25, 2).position[1] - head - 0.5).abs() < 1e-9);
    }

    #[test]
    fn rods_follow_heat_and_release_offsets() {
        assert_eq!(rod_models(Heat::Smouldering), [None; 2]);
        assert_eq!(
            rod_models(Heat::Fading),
            [Some("rods_small"), Some("rods_large")]
        );
        assert_eq!(
            rod_models(Heat::Seething),
            [Some("super_rods_small"), Some("super_rods_large")]
        );
        let p = Pos { x: 0, y: 0, z: 0 };
        assert!((rod_pose(p, false, 0, true).position[1] - 0.625).abs() < 1e-9);
        assert!(
            (rod_pose(p, false, 0, false).position[1] - (0.5 - 3. / 16. + 1. / 64.)).abs() < 1e-9
        );
        assert!(
            (rod_pose(p, true, 0, true).position[1]
                - rod_pose(p, false, 0, true).position[1]
                - 0.175)
                .abs()
                < 1e-9
        );
        assert_ne!(rod_pose(p, false, 0, true), rod_pose(p, false, 16, true));
    }
}
