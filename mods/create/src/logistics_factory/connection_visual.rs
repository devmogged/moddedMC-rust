//! Create 6.0.10 FactoryPanelConnection and FactoryPanelRenderer path projection.
use super::{
    Compound, Connection, GaugeState, RequestFeedback, SLOTS, SupportState, boolean,
    ingredient_status_color, integer, list, near, snapshot, string, support_state,
};
use crate::{
    belt_tunnel::read,
    display_model::ModelDisplay,
    filtering::compound,
    steam_engine::{compose, rotate_vector, spin},
};
use fastnbt::Value;
use moddedmc_api::{Pos, content::World, stacks::ItemDisplay};

mod route;
use route::{Direction, route};

const PREFIX: &str = "create:moddedmc/parts/logistics/factory/connections/";

fn rotation(state: GaugeState) -> [f32; 4] {
    let (x, y) = state.angles();
    compose(
        spin(1, f32::from(y).to_radians()),
        compose(
            spin(0, f32::from(x).to_radians()),
            spin(1, std::f32::consts::PI),
        ),
    )
}

fn inverse([x, y, z, w]: [f32; 4]) -> [f32; 4] {
    [-x, -y, -z, w]
}

fn slot_offset(slot: usize) -> [f32; 3] {
    [
        if slot.is_multiple_of(2) { 0.5 } else { 0. },
        0.,
        if slot < 2 { 0.5 } else { 0. },
    ]
}

fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5)
}

fn point(pos: Pos, rotation: [f32; 4], local: [f32; 3]) -> [f64; 3] {
    let origin = center(pos);
    let relative = rotate_vector(rotation, local);
    std::array::from_fn(|i| origin[i] + f64::from(relative[i]))
}

fn path_diff(
    pos: Pos,
    state: GaugeState,
    slot: usize,
    source: Pos,
    source_slot: usize,
) -> Option<[i32; 2]> {
    if !near(pos, source) {
        return None;
    }
    let delta = [pos.x - source.x, pos.y - source.y, pos.z - source.z].map(|v| v as f32);
    let delta = rotate_vector(inverse(rotation(state)), delta);
    let a = slot_offset(slot);
    let b = slot_offset(source_slot);
    Some([0, 2].map(|i| ((delta[i] + a[i] - b[i]) * 2.).round() as i32))
}

fn blocked(world: World<'_>, p: [f64; 3]) -> bool {
    let [x, y, z] = p.map(|v| v.floor() as i32);
    let pos = Pos { x, y, z };
    const EPS: f64 = 1. / 128.;
    // The released panel collision query uses its installed quarters, while
    // our registered native fallback is the entire slab. Test the same
    // released per-slot boxes for route selection without changing collision.
    if let Some((_, state, fields)) = snapshot(world, pos) {
        let origin = center(pos);
        let local = rotate_vector(
            inverse(rotation(state)),
            std::array::from_fn(|i| (p[i] - origin[i]) as f32),
        );
        return (-0.5 - EPS as f32..=-0.375 + EPS as f32).contains(&local[1])
            && SLOTS.iter().enumerate().any(|(slot, name)| {
                fields.get(*name).and_then(compound).is_some() && {
                    let offset = slot_offset(slot);
                    [0, 2]
                        .into_iter()
                        .all(|i| (local[i] - (offset[i] - 0.25)).abs() < 0.25 + EPS as f32)
                }
            });
    }
    let local = [
        p[0] - f64::from(x),
        p[1] - f64::from(y),
        p[2] - f64::from(z),
    ];
    world.collision_shape(pos).is_some_and(|boxes| {
        boxes
            .iter()
            .any(|b| (0..3).all(|i| local[i] + EPS > b.min[i] && local[i] - EPS < b.max[i]))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Status {
    amount: i32,
    satisfied: bool,
    promised: bool,
    missing_address: bool,
    powered: bool,
    waiting: bool,
    color: u32,
}

impl Status {
    fn scrolls(self, support: bool, dotted: bool) -> bool {
        !support
            && !dotted
            && !self.missing_address
            && !self.waiting
            && !self.satisfied
            && !self.powered
    }

    fn read(panel: &Compound, restocker: bool) -> Self {
        Self {
            amount: integer(panel, "FilterAmount", 0),
            satisfied: boolean(panel, "Satisfied"),
            promised: boolean(panel, "PromisedSatisfied"),
            missing_address: integer(panel, "FilterAmount", 0) != 0
                && string(panel, "RecipeAddress").trim().is_empty()
                && (restocker
                    || !list::<Connection>(panel, "TargetedBy")
                        .unwrap_or_default()
                        .is_empty()),
            powered: boolean(panel, "RedstonePowered"),
            waiting: boolean(panel, "Waiting"),
            color: ingredient_status_color(panel, restocker),
        }
    }
}

#[derive(Clone, Copy)]
struct Style {
    color: u32,
    height: f32,
    reversed: bool,
    dotted: bool,
}

impl Style {
    fn new(status: Status, support: Option<SupportState>) -> Self {
        match support {
            Some(SupportState::Display(_)) => Self {
                color: 0x3C9852,
                height: 0.,
                reversed: true,
                dotted: true,
            },
            Some(SupportState::Redstone(link)) => {
                let reversed = !link.receiver;
                let color = if reversed && status.amount == 0 {
                    0x888898
                } else if (reversed && status.satisfied) || (!reversed && status.powered) {
                    0xEF0000
                } else {
                    0x580101
                };
                Self {
                    color,
                    height: 0.5,
                    reversed,
                    dotted: false,
                }
            }
            None => Self {
                color: status.color,
                height: 1.
                    + if status.promised {
                        1.
                    } else if status.satisfied {
                        0.
                    } else {
                        2.
                    },
                reversed: false,
                dotted: false,
            },
        }
    }

    fn pulse(&mut self, status: Status, glow: f32, success: bool) {
        if status.powered || status.waiting || status.satisfied || glow <= 0. {
            return;
        }
        let p = 1. - (1. - glow) * (1. - glow);
        let target = if success { 0xEAF2EC } else { 0xE5654B };
        self.color = mix_color(self.color, target, p);
        if !status.promised {
            self.height += if success { p } else { 2. * p };
        }
    }
}

fn mix_color(from: u32, to: u32, p: f32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let a = ((from >> shift) & 255) as f32;
        let b = ((to >> shift) & 255) as f32;
        color | (((a + (b - a) * p) as u32) << shift)
    })
}

struct Path {
    source: Pos,
    source_slot: usize,
    bend: i32,
    support: bool,
    success: bool,
    directions: Vec<Direction>,
}

#[derive(Default)]
pub(super) struct PanelConnections {
    targets: Option<Value>,
    links: Option<Value>,
    mounting: Option<(u8, u8)>,
    status: Option<Status>,
    paths: Vec<Path>,
    displays: Vec<ModelDisplay>,
    glow: f32,
}

impl PanelConnections {
    pub(super) fn clear(&mut self, world: World<'_>) {
        for display in &mut self.displays {
            display.clear(world);
        }
        *self = Self::default();
    }

    pub(super) fn update(
        &mut self,
        world: World<'_>,
        pos: Pos,
        state: GaugeState,
        slot: usize,
        panel: &Compound,
        (restocker, refresh, feedback): (bool, bool, &RequestFeedback),
    ) {
        let targets = panel.get("TargetedBy");
        let links = panel.get("TargetedByLinks");
        // Most installed panels have no connections. Avoid decoding their
        // NBT or building transforms on the per-tick visual path.
        let nonempty = |value: Option<&Value>| matches!(value, Some(Value::List(entries)) if !entries.is_empty());
        if !nonempty(targets) && !nonempty(links) {
            if !self.paths.is_empty() || !self.displays.is_empty() {
                self.clear(world);
            }
            return;
        }
        let mounting = (state.face, state.facing);
        let changed_mounting = self.mounting != Some(mounting);
        let changed_paths =
            changed_mounting || targets != self.targets.as_ref() || links != self.links.as_ref();
        let status = Status::read(panel, restocker);
        let previous_glow = self.glow;
        let target = if status.powered || status.satisfied {
            1.
        } else {
            0.
        };
        self.glow = if feedback.is_empty() {
            let next = previous_glow + (target - previous_glow) * 0.175;
            if (next - target).abs() < 0.001 {
                target
            } else {
                next
            }
        } else {
            1.
        };
        let pulse_changed = !feedback.is_empty()
            || (!status.powered
                && !status.waiting
                && !status.satisfied
                && previous_glow != self.glow);
        if !changed_paths && self.status == Some(status) && !refresh && !pulse_changed {
            return;
        }
        let rotation = rotation(state);
        let offset = slot_offset(slot);
        if changed_paths {
            let old = if changed_mounting {
                Vec::new()
            } else {
                std::mem::take(&mut self.paths)
            };
            let mut old: Vec<_> = old.into_iter().map(Some).collect();
            self.paths = [("TargetedBy", false, 9), ("TargetedByLinks", true, 64)]
                .into_iter()
                .flat_map(|(name, support, limit)| {
                    list::<Connection>(panel, name)
                        .unwrap_or_default()
                        .into_iter()
                        .take(limit)
                        .map(move |c| (c, support))
                })
                .filter_map(|(connection, support)| {
                    let (source, source_slot) = connection.position.location()?;
                    let bend = connection.arrow_bending;
                    if let Some(previous) = old
                        .iter_mut()
                        .find(|p| {
                            p.as_ref().is_some_and(|p| {
                                p.source == source
                                    && p.source_slot == source_slot
                                    && p.bend == bend
                                    && p.support == support
                            })
                        })
                        .and_then(Option::take)
                    {
                        return Some(previous);
                    }
                    let diff = path_diff(pos, state, slot, source, source_slot)?;
                    let directions = route(diff, bend, |[x, z]| {
                        blocked(
                            world,
                            point(
                                pos,
                                rotation,
                                [
                                    offset[0] - 0.25 + x as f32 * 0.5,
                                    1.5 / 16. - 0.5,
                                    offset[2] - 0.25 + z as f32 * 0.5,
                                ],
                            ),
                        )
                    });
                    Some(Path {
                        source,
                        source_slot,
                        bend,
                        support,
                        success: true,
                        directions,
                    })
                })
                .collect();
            self.targets = targets.cloned();
            self.links = links.cloned();
            self.mounting = Some(mounting);
        }
        for path in &mut self.paths {
            if !path.support
                && let Some((_, success)) = feedback
                    .iter()
                    .find(|(source, _)| *source == (path.source, path.source_slot))
            {
                path.success = *success;
            }
        }
        let mut index = 0;
        for path in &self.paths {
            let mut style = Style::new(
                status,
                if path.support {
                    support_state(read(world, path.source))
                } else {
                    None
                },
            );
            if !path.support {
                style.pulse(status, self.glow, path.success);
            }
            let mut travelled = [0, 0];
            for (i, &direction) in path.directions.iter().enumerate() {
                let step = direction.step();
                if !style.reversed {
                    travelled = [travelled[0] + step[0], travelled[1] + step[1]];
                }
                let arrow = if style.reversed {
                    i == path.directions.len() - 1
                } else {
                    i == 0
                };
                let model_direction = if style.reversed {
                    direction
                } else {
                    direction.opposite()
                };
                let kind = if style.dotted {
                    "dotted"
                } else if arrow {
                    "arrow"
                } else {
                    "line"
                };
                let name = match model_direction {
                    Direction::North => "north",
                    Direction::South => "south",
                    Direction::East => "east",
                    Direction::West => "west",
                };
                let animated = status.scrolls(path.support, style.dotted);
                let suffix = if animated { "_animated" } else { "" };
                let model = format!("{PREFIX}{kind}_{name}{suffix}");
                let key = format!("{model}:{:06x}", style.color);
                let height = (style.height + if step[0] != 0 { 0.125 } else { 0. }) / 512.;
                let transform = ItemDisplay {
                    position: point(
                        pos,
                        rotation,
                        [
                            offset[0] + 0.25 + travelled[0] as f32 * 0.5,
                            height,
                            offset[2] + 0.25 + travelled[1] as f32 * 0.5,
                        ],
                    ),
                    rotation: compose(rotation, spin(1, std::f32::consts::PI)),
                    scale: 1.,
                    context: 0,
                    interpolation: 0,
                };
                if self.displays.len() == index {
                    self.displays.push(ModelDisplay::default());
                }
                // The tint is part of the cache key so a status change also
                // updates the stack of an existing display.
                let stack = fastnbt::nbt!({"id": "minecraft:paper", "count": 1i32, "components": {"minecraft:item_model": &model, "minecraft:custom_model_data": {"colors": [style.color as i32]}, "minecraft:custom_data": {"moddedmc:display_light_exterior": 1i8}}});
                if let Ok(bytes) = fastnbt::to_bytes(&stack) {
                    self.displays[index].show_stack(world, &key, &bytes, &transform);
                }
                index += 1;
                if style.reversed {
                    travelled = [travelled[0] + step[0], travelled[1] + step[1]];
                }
            }
        }
        for mut display in self.displays.drain(index..) {
            display.clear(world);
        }
        self.status = Some(status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_scroll_matches_release_status_and_connection_modes() {
        let status = Status {
            amount: 1,
            satisfied: false,
            promised: false,
            missing_address: false,
            powered: false,
            waiting: false,
            color: 0x3D6EBD,
        };
        assert!(status.scrolls(false, false));
        assert!(!status.scrolls(true, false));
        assert!(!status.scrolls(false, true));
        assert!(
            !Status {
                missing_address: true,
                ..status
            }
            .scrolls(false, false)
        );
        assert!(
            !Status {
                waiting: true,
                ..status
            }
            .scrolls(false, false)
        );
        assert!(
            !Status {
                satisfied: true,
                ..status
            }
            .scrolls(false, false)
        );
        assert!(
            !Status {
                powered: true,
                ..status
            }
            .scrolls(false, false)
        );
    }

    #[test]
    fn request_pulse_matches_release_colors_and_height() {
        let mut status = Status {
            amount: 1,
            satisfied: false,
            promised: false,
            missing_address: false,
            powered: false,
            waiting: false,
            color: 0x3D6EBD,
        };
        let mut success = Style::new(status, None);
        success.pulse(status, 1., true);
        assert_eq!(success.color, 0xEAF2EC);
        assert_eq!(success.height, 4.);
        let mut failure = Style::new(status, None);
        failure.pulse(status, 1., false);
        assert_eq!(failure.color, 0xE5654B);
        assert_eq!(failure.height, 5.);
        let mut decay = Style::new(status, None);
        decay.pulse(status, 0.5, true);
        assert_eq!(decay.color, mix_color(status.color, 0xEAF2EC, 0.75));
        assert_eq!(decay.height, 3.75);
        status.promised = true;
        let mut promised = Style::new(status, None);
        promised.pulse(status, 1., false);
        assert_eq!(promised.height, 2.);
        assert_eq!(promised.color, 0xE5654B);
        status.waiting = true;
        let mut waiting = Style::new(status, None);
        waiting.pulse(status, 1., true);
        assert_eq!(waiting.color, status.color);
        status.waiting = false;
        status.satisfied = true;
        let mut satisfied = Style::new(status, None);
        satisfied.pulse(status, 1., false);
        assert_eq!(satisfied.color, status.color);
        status.satisfied = false;
        status.powered = true;
        let mut powered = Style::new(status, None);
        powered.pulse(status, 1., false);
        assert_eq!(powered.color, status.color);
    }

    #[test]
    fn local_half_grid_round_trips_all_mounts_and_slots() {
        let target = Pos {
            x: 10,
            y: 20,
            z: 30,
        };
        for state in GaugeState::variants() {
            let delta = rotate_vector(rotation(state), [2., 0., -3.]);
            let source = Pos {
                x: target.x - delta[0].round() as i32,
                y: target.y - delta[1].round() as i32,
                z: target.z - delta[2].round() as i32,
            };
            for a in 0..4 {
                for b in 0..4 {
                    let ao = slot_offset(a);
                    let bo = slot_offset(b);
                    assert_eq!(
                        path_diff(target, state, a, source, b),
                        Some([
                            4 + ((ao[0] - bo[0]) * 2.) as i32,
                            -6 + ((ao[2] - bo[2]) * 2.) as i32
                        ])
                    );
                }
            }
        }
    }
}
