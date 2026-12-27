//! Create 6.0.10 latch inputs and Rose Quartz Lamp selection clusters.
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::collections::VecDeque;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, BlockUpdate, Content, ContentEvent, Placement, State, World,
    },
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, RedstoneQuery, UseBlock, UseOnBlock, UseResult},
};

use crate::{
    CONTENT, DIRECTIONS, EFFECTS, StateIds, WRENCH,
    belt_tunnel::{read, shift},
    directed_detector::orientation,
    kinetics::face_axis,
    processing_recipes::item_id,
};

const LAMP_CLUSTER_RADIUS: u32 = 16;
const MAX_SIGNAL: u8 = 15;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Latch,
    Toggle,
    Lamp,
}

impl Kind {
    const ALL: [Self; 3] = [Self::Latch, Self::Toggle, Self::Lamp];

    const fn id(self) -> &'static str {
        match self {
            Self::Latch => "create:powered_latch",
            Self::Toggle => "create:powered_toggle_latch",
            Self::Lamp => "create:rose_quartz_lamp",
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Latch => "Powered Latch",
            Self::Toggle => "Powered Toggle Latch",
            Self::Lamp => "Rose Quartz Lamp",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Control {
    kind: Kind,
    facing: u8,
    powered: bool,
    powering: bool,
    extra: bool,
}

impl Control {
    fn all(kind: Kind) -> impl Iterator<Item = Self> {
        let faces = if kind == Kind::Lamp { 0..1 } else { 2..6 };
        let flags = if kind == Kind::Toggle { 0..4 } else { 0..8 };
        let (initial_powered, initial_powering, initial_extra) = if kind == Kind::Lamp {
            (
                crate::release_block_defaults::ROSE_QUARTZ_LAMP_POWERED,
                crate::release_block_defaults::ROSE_QUARTZ_LAMP_POWERING,
                crate::release_block_defaults::ROSE_QUARTZ_LAMP_ACTIVATE,
            )
        } else {
            (false, false, false)
        };
        faces.flat_map(move |facing| {
            flags.clone().map(move |bits| Self {
                kind,
                facing,
                powered: (bits & 1 != 0) ^ initial_powered,
                powering: (bits & 2 != 0) ^ initial_powering,
                extra: (bits & 4 != 0) ^ initial_extra,
            })
        })
    }

    fn properties(self) -> String {
        let facing = DIRECTIONS[usize::from(self.facing)];
        let Self {
            powered,
            powering,
            extra,
            ..
        } = self;
        match self.kind {
            Kind::Latch => format!(
                "facing={facing},powered={powered},powered_side={extra},powering={powering}"
            ),
            Kind::Toggle => format!("facing={facing},powered={powered},powering={powering}"),
            Kind::Lamp => format!("activate={extra},powered={powered},powering={powering}"),
        }
    }

    fn state(self, content: Content) -> Option<u32> {
        content.state(&format!("{}[{}]", self.kind.id(), self.properties()))
    }

    fn model(self) -> &'static str {
        match (self.kind, self.powered, self.powering) {
            (Kind::Latch, _, false) => "create:block/powered_latch",
            (Kind::Latch, _, true) => "create:block/powered_latch_powered",
            (Kind::Toggle, false, false) => "create:block/diodes/latch_off",
            (Kind::Toggle, false, true) => "create:block/diodes/latch_on",
            (Kind::Toggle, true, false) => "create:block/powered_toggle_latch_off_powered",
            (Kind::Toggle, true, true) => "create:block/powered_toggle_latch_on_powered",
            (Kind::Lamp, _, false) => "create:block/rose_quartz_lamp",
            (Kind::Lamp, _, true) => "create:block/rose_quartz_lamp_powered",
        }
    }

    fn inputs(self, world: World<'_>, pos: Pos) -> (bool, bool) {
        if self.kind == Kind::Lamp {
            return (world.has_neighbor_signal(pos), false);
        }
        let powered = input(world, pos, self.facing);
        let side = self.kind == Kind::Latch
            && (2..6)
                .any(|face| face_axis(face) != face_axis(self.facing) && input(world, pos, face));
        (powered, side)
    }
}

fn input(world: World<'_>, pos: Pos, direction: u8) -> bool {
    let neighbor = shift(pos, direction);
    world.signal(neighbor, direction) > 0
        || CONTENT
            .get()
            .and_then(|content| content.describe_state(read(world, neighbor)))
            .and_then(|state| {
                state
                    .strip_prefix("minecraft:redstone_wire[")
                    .map(str::to_owned)
            })
            .is_some_and(|properties| {
                properties
                    .trim_end_matches(']')
                    .split(',')
                    .any(|p| p.strip_prefix("power=").is_some_and(|power| power != "0"))
            })
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for kind in Kind::ALL {
        let rows: Vec<_> = Control::all(kind)
            .map(|control| {
                let physical = if kind == Kind::Lamp {
                    format!("minecraft:redstone_lamp[lit={}]", control.powering)
                } else {
                    format!(
                        "minecraft:repeater[delay=1,facing={},locked=false,powered={}]",
                        DIRECTIONS[usize::from(control.facing)],
                        control.powering
                    )
                };
                (control, control.properties(), physical)
            })
            .collect();
        let states: Vec<_> = rows
            .iter()
            .map(|(control, properties, physical)| {
                let (model, overlay, display_orientation) = if kind == Kind::Lamp {
                    (control.model(), "", [0.0, 0.0, 0.0, 1.0])
                } else {
                    (
                        "",
                        control.model(),
                        orientation(0, [180, 0, 90, 270][usize::from(control.facing - 2)]),
                    )
                };
                State {
                    properties,
                    physical,
                    model,
                    rotating_model: overlay,
                    x: 0,
                    y: 0,
                    orientation: display_orientation,
                    shape: &[],
                }
            })
            .collect();
        let path = &kind.id()["create:".len()..];
        content.add_block(
            registry,
            &Block {
                id: kind.id(),
                display_name: kind.name(),
                entity: "",
                item_model: &format!("create:item/{path}"),
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        if kind == Kind::Lamp {
            content.set_block_material(
                registry,
                kind.id(),
                &BlockMaterial {
                    template: "minecraft:redstone_lamp",
                    hardness: None,
                    map_color: Some("terracotta_pink"),
                },
            )?;
        }
    }
    Ok(())
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for kind in Kind::ALL {
        for control in Control::all(kind) {
            states.add(content, kind.id(), &control.properties(), None);
            if let Some(id) = control.state(content) {
                states.redstone_memory.insert(id, control);
            }
        }
    }
}

pub(crate) fn place(args: &Placement<'_>, mut control: Control) -> Option<u32> {
    if control.kind == Kind::Lamp {
        control.powered = args.world.has_neighbor_signal(args.position);
    } else {
        if !supported(args.world, args.position) {
            return None;
        }
        control.facing = crate::nearest_looking_direction(args.yaw, 0.0) ^ 1;
    }
    control.state(*CONTENT.get()?)
}

fn supported(world: World<'_>, pos: Pos) -> bool {
    let below = shift(pos, 0);
    world.face_sturdy(below, 1)
        || CONTENT
            .get()
            .and_then(|content| content.describe_state(read(world, below)))
            .is_some_and(|id| id.starts_with("minecraft:hopper["))
}

fn write(world: World<'_>, pos: Pos, old: Control, next: Control) -> bool {
    let Some(state) = CONTENT.get().and_then(|&content| next.state(content)) else {
        return false;
    };
    if world.write(&[BlockUpdate {
        position: pos,
        state,
        flags: content::UPDATE_ALL,
    }]) != 1
    {
        return false;
    }
    if old.powering != next.powering && old.kind != Kind::Lamp {
        world.update_neighbors(shift(pos, old.facing ^ 1));
    }
    true
}

pub(crate) fn event(
    world: World<'_>,
    states: &StateIds,
    pending: &mut HashMap<Pos, u64>,
    event: &ContentEvent,
    time: u64,
) {
    let pos = event.position;
    let old = states.redstone_memory.get(&event.previous);
    let current = states.redstone_memory.get(&read(world, pos));
    if event.reason == content::UNLOADED || current.is_none() {
        pending.remove(&pos);
        if event.reason != content::UNLOADED
            && let Some(old) = old
            && old.kind != Kind::Lamp
        {
            world.update_neighbors(shift(pos, old.facing ^ 1));
        }
        return;
    }
    let Some(&control) = current else {
        return;
    };
    let (powered, side) = control.inputs(world, pos);
    if control.kind != Kind::Lamp {
        if event.reason == content::NEIGHBOR_CHANGED && !supported(world, pos) {
            world.destroy(pos, true);
            pending.remove(&pos);
        } else if control.powered != powered || control.extra != side {
            pending.entry(pos).or_insert(time + 1);
        }
        return;
    }
    if event.reason == content::LOADED && control.extra {
        pending.entry(pos).or_insert(time + 1);
    }
    if powered == control.powered {
        return;
    }
    if !powered {
        write(
            world,
            pos,
            control,
            Control {
                powered: false,
                ..control
            },
        );
        return;
    }
    clear_lamp_cluster(world, states, pending, pos, time);
    if write(
        world,
        pos,
        control,
        Control {
            powered: true,
            powering: true,
            extra: true,
            ..control
        },
    ) {
        pending.entry(pos).or_insert(time + 1);
    }
}

fn clear_lamp_cluster(
    world: World<'_>,
    states: &StateIds,
    pending: &mut HashMap<Pos, u64>,
    origin: Pos,
    time: u64,
) {
    for_each_lamp_in_cluster(world, states, origin, |pos, lamp| {
        if lamp.powering {
            write(
                world,
                pos,
                lamp,
                Control {
                    powering: false,
                    ..lamp
                },
            );
        }
        pending.entry(pos).or_insert(time + 1);
    });
}

fn for_each_lamp_in_cluster(
    world: World<'_>,
    states: &StateIds,
    origin: Pos,
    mut visit: impl FnMut(Pos, Control),
) {
    let mut seen = HashSet::from_iter([origin]);
    let mut queue = VecDeque::from([origin]);
    while let Some(pos) = queue.pop_front() {
        for face in 0..6 {
            let next = shift(pos, face);
            let distance =
                next.x.abs_diff(origin.x) + next.y.abs_diff(origin.y) + next.z.abs_diff(origin.z);
            if distance > LAMP_CLUSTER_RADIUS || !seen.insert(next) {
                continue;
            }
            let Some(&lamp) = states
                .redstone_memory
                .get(&read(world, next))
                .filter(|lamp| lamp.kind == Kind::Lamp)
            else {
                continue;
            };
            visit(next, lamp);
            queue.push_back(next);
        }
    }
}

pub(crate) fn tick(
    world: World<'_>,
    states: &StateIds,
    pending: &mut HashMap<Pos, u64>,
    time: u64,
) {
    pending.retain(|&pos, tick| {
        if *tick > time {
            return true;
        }
        let Some(&control) = states.redstone_memory.get(&read(world, pos)) else {
            return false;
        };
        if control.kind == Kind::Lamp {
            let next = Control {
                powering: control.extra,
                extra: false,
                ..control
            };
            if next != control {
                write(world, pos, control, next);
            }
            world.update_neighbors(pos);
            return false;
        }
        let (powered, side) = control.inputs(world, pos);
        let mut next = control;
        if control.kind == Kind::Toggle {
            next.powered = !control.powered || powered;
            if !control.powered {
                next.powering = !control.powering;
            }
        } else {
            if powered != control.powered {
                next.powered = powered;
                if powered || control.extra {
                    next.powering = powered;
                }
            }
            if side != control.extra {
                next.extra = side;
                if side || control.powered {
                    next.powering = !side;
                }
            }
        }
        if next != control && !write(world, pos, control, next) {
            return true;
        }
        if next.kind == Kind::Toggle && next.powered != powered {
            *tick = time + 1;
            return true;
        }
        false
    });
}

pub(crate) fn signal(control: Control, query: &RedstoneQuery<'_>, states: &StateIds) -> u8 {
    if control.kind != Kind::Lamp {
        return if control.powering && query.direction == control.facing {
            MAX_SIGNAL
        } else {
            0
        };
    }
    if query.direct || query.direction >= 6 {
        return 0;
    }
    let toward_target = read(query.world, shift(query.position, query.direction ^ 1));
    if states
        .redstone_memory
        .get(&toward_target)
        .is_some_and(|target| target.kind == Kind::Lamp)
    {
        return 0;
    }
    let comparator = CONTENT
        .get()
        .and_then(|content| content.describe_state(toward_target))
        .is_some_and(|target| target.starts_with("minecraft:comparator["));
    if comparator {
        let mut pos = query.position;
        for strength in (1..=MAX_SIGNAL).rev() {
            let Some(lamp) = states
                .redstone_memory
                .get(&read(query.world, pos))
                .filter(|lamp| lamp.kind == Kind::Lamp)
            else {
                return 0;
            };
            if lamp.powering {
                return strength;
            }
            pos = shift(pos, query.direction);
        }
        return 0;
    }
    if control.powering { MAX_SIGNAL } else { 0 }
}

pub(crate) fn connects(control: Control, direction: u8) -> bool {
    match control.kind {
        Kind::Latch => (2..6).contains(&direction),
        Kind::Toggle => direction == control.facing || direction == control.facing ^ 1,
        Kind::Lamp => direction < 6,
    }
}

pub(crate) fn use_block(context: &UseBlock<'_>, control: Control) -> BlockUseResult {
    if control.kind == Kind::Lamp
        || context.sneaking
        || !context.player.is_some_and(|player| player.may_build())
    {
        return BlockUseResult::Pass;
    }
    let held = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok());
    if held.as_ref().and_then(item_id) == Some(WRENCH)
        || (control.kind == Kind::Latch && control.powered != control.extra)
    {
        return BlockUseResult::Pass;
    }
    let next = Control {
        powering: !control.powering,
        ..control
    };
    if !write(context.world, context.position, control, next) {
        return BlockUseResult::Fail;
    }
    if let Some(effects) = EFFECTS.get() {
        let pos = context.position;
        effects.play_sound(
            context.world,
            [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
            "minecraft:block.lever.click",
            SOUND_BLOCKS,
            0.3,
            if next.powering { 0.6 } else { 0.5 },
        );
    }
    BlockUseResult::Success
}

pub(crate) fn wrench(context: &UseOnBlock<'_>, states: &StateIds) -> Option<UseResult> {
    if context.item != WRENCH
        || context.sneaking
        || !context.player.is_some_and(|player| player.may_build())
    {
        return None;
    }
    let &control = states
        .redstone_memory
        .get(&read(context.world, context.position))?;
    if control.kind != Kind::Lamp {
        return None;
    }
    let next = Control {
        powering: !control.powering,
        ..control
    };
    if !write(context.world, context.position, control, next) {
        return Some(UseResult::Fail);
    }
    crate::wrench_rotate::play_rotate_sound(context);
    for_each_lamp_in_cluster(context.world, states, context.position, |pos, _| {
        context.world.update_neighbors(pos);
    });
    Some(UseResult::Success)
}

#[cfg(test)]
mod released_default_tests {
    use super::*;

    #[test]
    fn released_lamp_defaults_preserve_all_memory_state_order() {
        for (kind, faces, flags) in [
            (Kind::Lamp, 0_u8..1, 0_u8..8),
            (Kind::Latch, 2..6, 0..8),
            (Kind::Toggle, 2..6, 0..4),
        ] {
            let expected: Vec<_> = faces
                .flat_map(|facing| {
                    flags.clone().map(move |bits| Control {
                        kind,
                        facing,
                        powered: bits & 1 != 0,
                        powering: bits & 2 != 0,
                        extra: bits & 4 != 0,
                    })
                })
                .map(Control::properties)
                .collect();
            assert_eq!(
                Control::all(kind)
                    .map(Control::properties)
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }
}
