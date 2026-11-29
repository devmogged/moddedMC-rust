//! Encased cogwheels keep their gear mesh and expose shafts independently.

use std::collections::HashMap;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{Block, BlockUpdate, Content, State, UPDATE_ALL, UPDATE_FROM_NEIGHBOR_SHAPES, World},
    effects::SOUND_BLOCKS,
    interaction::{UseOnBlock, UseResult},
    stacks::ItemDisplay,
};

use crate::{
    AXES, BRASS_CASING, CASING, EFFECTS, LARGE, SMALL, STONE, StateIds, WRENCH,
    belt_tunnel::read,
    contraption::{PaletteEntry, StructureTransform},
    directed_detector::clockwise,
    display_model::ModelDisplay,
    kinetics::{FACES, Kind, Kinetics, face_axis, offset, positive},
    motor_orientation, relay_orientation,
    steam_engine::{compose, spin},
    with_world,
};

const FAMILIES: [(&str, &str); 4] = [
    (
        "create:andesite_encased_cogwheel",
        "Andesite Encased Cogwheel",
    ),
    ("create:brass_encased_cogwheel", "Brass Encased Cogwheel"),
    (
        "create:andesite_encased_large_cogwheel",
        "Andesite Encased Large Cogwheel",
    ),
    (
        "create:brass_encased_large_cogwheel",
        "Brass Encased Large Cogwheel",
    ),
];

const POSITIVE_FACE: [u8; 3] = [5, 1, 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cogwheel {
    pub(crate) family: u8,
    pub(crate) axis: u8,
    shafts: u8,
}

impl Cogwheel {
    pub(crate) const fn large(self) -> bool {
        self.family >= 2
    }

    pub(crate) const fn has_shaft(self, face: u8) -> bool {
        face_axis(face) == self.axis && self.shafts & Self::shaft_bit(face) != 0
    }

    const fn shaft_bit(face: u8) -> u8 {
        if positive(face) { 2 } else { 1 }
    }

    fn properties(self) -> String {
        format!(
            "axis={},bottom_shaft={},top_shaft={}",
            AXES[usize::from(self.axis)],
            self.shafts & 1 != 0,
            self.shafts & 2 != 0
        )
    }

    fn state(self, states: &StateIds) -> Option<u32> {
        states.lookup(&format!(
            "{}[{}]",
            FAMILIES[usize::from(self.family)].0,
            self.properties()
        ))
    }

    fn orient(mut self, face: u8) -> Self {
        if !positive(face) {
            self.shafts = (self.shafts >> 1) | ((self.shafts & 1) << 1);
        }
        self.axis = face_axis(face);
        self
    }
}

fn variants(family: u8) -> impl Iterator<Item = Cogwheel> {
    [1, 0, 2].into_iter().flat_map(move |axis| {
        (0..4).map(move |shafts| Cogwheel {
            family,
            axis,
            shafts,
        })
    })
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (family, (id, display_name)) in FAMILIES.into_iter().enumerate() {
        let suffix = ["", "_bottom", "_top", "_top_bottom"];
        let path = &id["create:".len()..];
        let variants: Vec<_> = variants(family as u8)
            .map(|cog| {
                (
                    cog,
                    cog.properties(),
                    format!("create:block/{path}{}", suffix[usize::from(cog.shafts)]),
                )
            })
            .collect();
        let states: Vec<_> = variants
            .iter()
            .map(|(cog, properties, model)| {
                let (x, y) = [(90, 90), (0, 0), (90, 180)][usize::from(cog.axis)];
                State {
                    properties,
                    physical: STONE,
                    model,
                    rotating_model: "",
                    x,
                    y,
                    orientation: relay_orientation(cog.axis),
                    shape: &[],
                }
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id,
                display_name,
                entity: id,
                item_model: &format!("create:item/{path}"),
                states: &states,
            },
            Some(crate::placed_state),
        )?;
    }
    Ok(())
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for (family, (id, _)) in FAMILIES.into_iter().enumerate() {
        for cog in variants(family as u8) {
            states.add(
                content,
                id,
                &cog.properties(),
                Some(Kind::EncasedCogwheel(cog)),
            );
        }
    }
}

pub(crate) fn placed(
    mut cog: Cogwheel,
    states: &StateIds,
    ids: &[u32; 7],
    support: u8,
    axis: u8,
) -> Option<u32> {
    cog.axis = states
        .kind(ids[usize::from(support)])
        .filter(|kind| kind.small_cog())
        .map_or(axis, Kind::axis);
    cog.shafts = 0;
    valid_position(states, ids, cog.large(), cog.axis).then(|| cog.state(states))?
}

pub(crate) fn valid_position(states: &StateIds, neighbors: &[u32], large: bool, axis: u8) -> bool {
    neighbors
        .iter()
        .take(6)
        .enumerate()
        .all(|(face, &neighbor)| {
            let face = face as u8;
            let side = face_axis(face);
            side == axis
                || states.kind(neighbor).is_none_or(|other| {
                    let aligned = matches!(
                        other,
                        Kind::Small(_) | Kind::Large(_) | Kind::EncasedCogwheel(_)
                    ) && other.axis() == side;
                    aligned || !(other.large_cog() || large && other.small_cog())
                })
        })
}

pub(crate) fn transform(
    entry: &PaletteEntry,
    transform: StructureTransform,
) -> Option<PaletteEntry> {
    let cog = from_palette(entry)?;
    let cog = cog.orient(transform.rotate_face(POSITIVE_FACE[usize::from(cog.axis)]));
    Some(PaletteEntry::parse(&format!(
        "{}[{}]",
        entry.name,
        cog.properties()
    )))
}

pub(crate) fn from_palette(entry: &PaletteEntry) -> Option<Cogwheel> {
    if !is_encased_cogwheel(&entry.name) {
        return None;
    }
    let Kind::EncasedCogwheel(cog) = crate::states()?.kind(entry.state()?)? else {
        return None;
    };
    Some(cog)
}

pub(crate) fn is_encased_cogwheel(id: &str) -> bool {
    FAMILIES.iter().any(|(block, _)| *block == id)
}

pub(crate) fn use_on_block(context: &UseOnBlock<'_>, states: &StateIds) -> Option<UseResult> {
    if !matches!(context.item, WRENCH | CASING | BRASS_CASING)
        || !context.player.is_some_and(|player| player.may_build())
    {
        return None;
    }
    let world = context.world;
    let pos = context.position;
    let kind = states.kind(read(world, pos))?;
    let state = match (context.item, kind, context.sneaking) {
        (CASING | BRASS_CASING, Kind::Small(axis) | Kind::Large(axis), false) => {
            let mut cog = Cogwheel {
                family: u8::from(context.item == BRASS_CASING) + 2 * u8::from(kind.large_cog()),
                axis,
                shafts: 0,
            };
            let face = POSITIVE_FACE[usize::from(axis)];
            for face in [face, face ^ 1] {
                let neighbor = offset(pos, FACES[usize::from(face)]);
                let kind = states
                    .kind(read(world, neighbor))
                    .or_else(|| with_world(world, |kinetics| kinetics.kind(neighbor)));
                if kind.is_some_and(|kind| kind.has_shaft_towards(face ^ 1)) {
                    cog.shafts |= Cogwheel::shaft_bit(face);
                }
            }
            cog.state(states)
        }
        (WRENCH, Kind::EncasedCogwheel(cog), true) => {
            let block = if cog.large() { LARGE } else { SMALL };
            states.lookup(&format!(
                "{block}[axis={},waterlogged=false]",
                AXES[usize::from(cog.axis)]
            ))
        }
        (WRENCH, Kind::EncasedCogwheel(mut cog), false) => {
            if face_axis(context.face) == cog.axis {
                cog.shafts ^= Cogwheel::shaft_bit(context.face);
            } else {
                let face = clockwise(
                    POSITIVE_FACE[usize::from(cog.axis)],
                    face_axis(context.face),
                );
                cog = cog.orient(face);
                let mut neighbors = [0; 6];
                if !world.read(&FACES.map(|step| offset(pos, step)), &mut neighbors)
                    || !valid_position(states, &neighbors, cog.large(), cog.axis)
                {
                    return Some(UseResult::Pass);
                }
            }
            cog.state(states)
        }
        _ => return None,
    };

    if !state.is_some_and(|state| {
        world.write(&[BlockUpdate {
            position: pos,
            state,
            flags: UPDATE_ALL | UPDATE_FROM_NEIGHBOR_SHAPES,
        }]) == 1
    }) {
        return Some(UseResult::Fail);
    }
    if context.item == WRENCH && !context.sneaking {
        crate::wrench_rotate::play_rotate_sound(context);
    } else if let Some(effects) = EFFECTS.get() {
        let (sound, pitch) = match (context.item, context.sneaking) {
            (WRENCH, true) => ("minecraft:block.stone.break", 0.8),
            _ => ("minecraft:block.stone.place", 0.8),
        };
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|coordinate| f64::from(coordinate) + 0.5),
            sound,
            SOUND_BLOCKS,
            1.0,
            pitch,
        );
    }
    Some(UseResult::Success)
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Parts([ModelDisplay; 3]);

impl Parts {
    pub(crate) fn clear(&mut self, world: World<'_>) {
        for part in &mut self.0 {
            part.clear(world);
        }
    }

    pub(crate) fn show(
        &mut self,
        world: World<'_>,
        cog: Cogwheel,
        shown: ItemDisplay,
        phase: f32,
        transform: impl Fn(ItemDisplay) -> ItemDisplay,
    ) {
        let coordinates = shown.position.map(|coordinate| coordinate.floor() as i32);
        let even = coordinates
            .into_iter()
            .enumerate()
            .filter(|&(axis, _)| axis != usize::from(cog.axis))
            .fold(0, |parity, (_, coordinate)| parity ^ coordinate)
            & 1
            == 0;
        let gear_offset = if even {
            22.5
        } else if cog.large() {
            11.25
        } else {
            0.0
        };
        let shaft_offset = if even { 22.5 } else { 0.0 };
        let angle = |offset: f32| spin(usize::from(cog.axis), phase + offset.to_radians());
        let model = if cog.large() {
            "create:moddedmc/parts/encased_cogwheel/large"
        } else {
            "create:moddedmc/parts/encased_cogwheel/small"
        };
        self.0[0].show(
            world,
            model,
            &transform(ItemDisplay {
                rotation: compose(angle(gear_offset), relay_orientation(cog.axis)),
                ..shown
            }),
        );
        let face = POSITIVE_FACE[usize::from(cog.axis)];
        for (display, face) in self.0[1..].iter_mut().zip([face, face ^ 1]) {
            if cog.has_shaft(face) {
                display.show(
                    world,
                    "create:moddedmc/parts/encased_cogwheel/shaft",
                    &transform(ItemDisplay {
                        rotation: compose(angle(shaft_offset), motor_orientation(face)),
                        ..shown
                    }),
                );
            } else {
                display.clear(world);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Visuals(HashMap<Pos, (Parts, Option<(Cogwheel, f32)>)>);

impl Visuals {
    pub(crate) fn event(
        &mut self,
        world: World<'_>,
        pos: Pos,
        before: Option<Kind>,
        after: Option<Kind>,
    ) {
        if matches!(after, Some(Kind::EncasedCogwheel(_))) {
            self.0.entry(pos).or_default();
        } else if matches!(before, Some(Kind::EncasedCogwheel(_)))
            && let Some((mut parts, _)) = self.0.remove(&pos)
        {
            parts.clear(world);
        }
    }

    pub(crate) fn tick(&mut self, world: World<'_>, time: u64, kinetics: &Kinetics) {
        for (&pos, (parts, previous)) in &mut self.0 {
            let Some(be) = kinetics.get(pos) else {
                continue;
            };
            let Kind::EncasedCogwheel(cog) = be.kind else {
                continue;
            };
            let rpm = be.get_speed();
            let delta = rpm * std::f32::consts::TAU / 1200.0;
            let interval = (1.5 / delta.abs()).clamp(1.0, 5.0) as u64;
            let pose = Some((cog, rpm));
            if pose == *previous && (rpm == 0.0 || !time.is_multiple_of(interval)) {
                continue;
            }
            *previous = pose;
            let phase = ((time.saturating_add(interval) as f64 * f64::from(delta))
                % std::f64::consts::TAU) as f32;
            parts.show(
                world,
                cog,
                ItemDisplay {
                    position: [pos.x, pos.y, pos.z].map(|value| f64::from(value) + 0.5),
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: 1.0,
                    context: 0,
                    interpolation: interval as i32,
                },
                phase,
                |shown| shown,
            );
        }
    }
}
