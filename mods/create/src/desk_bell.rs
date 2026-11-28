//! Create 6.0.10's directional, waterloggable Desk Bell.
use std::collections::HashMap;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, RedstoneQuery, UseBlock},
};

use crate::{
    CONTENT, DIRECTIONS, EFFECTS, StateIds,
    belt_tunnel::{read, shift},
};

pub(crate) const ID: &str = "create:desk_bell";
const PULSE: u8 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bell {
    facing: u8,
    powered: bool,
    wet: bool,
}

impl Bell {
    fn all() -> impl Iterator<Item = Self> {
        [1, 0, 2, 3, 4, 5].into_iter().flat_map(|facing| {
            (0..4).map(move |bits| Self {
                facing,
                powered: bits & 1 != 0,
                wet: bits & 2 != 0,
            })
        })
    }
    fn properties(self) -> String {
        format!(
            "facing={},powered={},waterlogged={}",
            DIRECTIONS[usize::from(self.facing)],
            self.powered,
            self.wet
        )
    }
    fn id(self, content: Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.properties()))
    }
    fn model(self) -> &'static str {
        if self.powered {
            "create:block/desk_bell/block_powered"
        } else {
            "create:block/desk_bell/block"
        }
    }
    fn rotations(self) -> (i16, i16) {
        match self.facing {
            0 => (180, 0),
            1 => (0, 0),
            2 => (90, 0),
            3 => (90, 180),
            4 => (90, 270),
            _ => (90, 90),
        }
    }
    fn shape(self) -> [ShapeBox; 2] {
        [(3, 3), (4, 9)].map(|(inset, height)| {
            let low = inset;
            let high = 16 - inset;
            let (min, max) = match self.facing {
                0 => ([low, 16 - height, low], [high, 16, high]),
                1 => ([low, 0, low], [high, height, high]),
                2 => ([low, low, 16 - height], [high, high, 16]),
                3 => ([low, low, 0], [high, high, height]),
                4 => ([16 - height, low, low], [16, high, high]),
                _ => ([0, low, low], [height, high, high]),
            };
            ShapeBox { min, max }
        })
    }
    fn strong(self, side: u8) -> bool {
        self.facing == side
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = Bell::all()
        .map(|bell| {
            (
                bell,
                bell.properties(),
                format!("minecraft:iron_chain[axis=y,waterlogged={}]", bell.wet),
                bell.shape(),
            )
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(bell, props, physical, shape)| {
            let (x, y) = bell.rotations();
            State {
                properties: props,
                physical,
                model: "",
                rotating_model: bell.model(),
                x: 0,
                y: 0,
                orientation: crate::directed_detector::orientation(x, y),
                shape,
            }
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Desk Bell",
            entity: ID,
            item_model: "create:item/desk_bell",
            states: &states,
        },
        Some(crate::placed_state),
    )
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for bell in Bell::all() {
        states.add(content, ID, &bell.properties(), None);
        if let Some(id) = bell.id(content) {
            states.desk_bells.insert(id, bell);
        }
    }
}

pub(crate) fn place(args: Placement<'_>) -> Option<u32> {
    if args.face >= 6 {
        return None;
    }
    Bell {
        facing: args.face ^ 1,
        powered: false,
        wet: args.world.fluid_id(args.position).as_deref() == Some("minecraft:water"),
    }
    .id(*CONTENT.get()?)
}

pub(crate) fn signal(bell: Bell, query: &RedstoneQuery<'_>) -> u8 {
    if bell.powered && (!query.direct || bell.strong(query.direction)) {
        15
    } else {
        0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Pulse {
    #[serde(rename = "moddedmc:RemainingTicks")]
    remaining: u8,
}

impl Pulse {
    fn new() -> Self {
        Self { remaining: PULSE }
    }
    fn step(&mut self) -> bool {
        self.remaining = self.remaining.saturating_sub(1);
        self.remaining == 0
    }
    fn save(self, world: World<'_>, pos: Pos) -> bool {
        fastnbt::to_bytes(&self).is_ok_and(|bytes| world.set_entity(pos, &bytes))
    }
    fn load(world: World<'_>, pos: Pos) -> Self {
        let mut pulse = world
            .entity(pos)
            .and_then(|bytes| fastnbt::from_bytes::<Self>(&bytes).ok())
            .unwrap_or_else(Self::new);
        pulse.remaining = pulse.remaining.min(PULSE);
        pulse
    }
}

#[derive(Default)]
pub(crate) struct Active {
    pulses: HashMap<Pos, Pulse>,
}

fn notify(world: World<'_>, pos: Pos, bell: Bell) {
    world.update_neighbors(pos);
    world.update_neighbors(shift(pos, bell.facing ^ 1));
}

fn set_power(world: World<'_>, pos: Pos, bell: Bell, powered: bool) -> bool {
    if bell.powered == powered {
        return true;
    }
    let Some(state) = CONTENT
        .get()
        .and_then(|&content| Bell { powered, ..bell }.id(content))
    else {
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
    notify(world, pos, bell);
    true
}

pub(crate) fn event(
    world: World<'_>,
    states: &StateIds,
    active: &mut Active,
    event: &ContentEvent,
) {
    let pos = event.position;
    if event.reason == content::UNLOADED {
        active.pulses.remove(&pos);
        return;
    }
    if let Some(bell) = states.desk_bells.get(&read(world, pos)) {
        if bell.powered {
            active
                .pulses
                .entry(pos)
                .or_insert_with(|| Pulse::load(world, pos));
        } else {
            active.pulses.remove(&pos);
        }
    } else {
        active.pulses.remove(&pos);
        if let Some(&old) = states.desk_bells.get(&event.previous)
            && old.powered
        {
            notify(world, pos, old);
        }
    }
}

pub(crate) fn tick(world: World<'_>, states: &StateIds, active: &mut Active) {
    active.pulses.retain(|&pos, pulse| {
        let Some(&bell) = states.desk_bells.get(&read(world, pos)) else {
            return false;
        };
        if !bell.powered {
            return false;
        }
        let before = *pulse;
        if pulse.step() {
            if set_power(world, pos, bell, false) {
                pulse.save(world, pos);
                return false;
            }
            *pulse = before;
            return true;
        }
        if !pulse.save(world, pos) {
            *pulse = before;
        }
        true
    });
}

pub(crate) fn use_block(context: &UseBlock<'_>, bell: Bell, active: &mut Active) -> BlockUseResult {
    if context.with_item {
        return BlockUseResult::TryEmptyHand;
    }
    let world = context.world;
    let pos = context.position;
    let pulse = Pulse::new();
    if !pulse.save(world, pos) || !set_power(world, pos, bell, true) {
        return BlockUseResult::Fail;
    }
    active.pulses.insert(pos, pulse);
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
            "create:desk_bell",
            SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
    BlockUseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_states_and_mounting_bounds() {
        let states: std::collections::HashSet<_> = Bell::all().map(Bell::properties).collect();
        assert_eq!(states.len(), 24);
        for bell in Bell::all() {
            let face_axis = match bell.facing {
                0 | 1 => 1,
                2 | 3 => 2,
                _ => 0,
            };
            let negative = bell.facing % 2 == 0;
            for shape in bell.shape() {
                if negative {
                    assert_eq!(shape.max[face_axis], 16);
                } else {
                    assert_eq!(shape.min[face_axis], 0);
                }
                assert!(
                    shape
                        .min
                        .iter()
                        .zip(shape.max)
                        .all(|(min, max)| *min >= 0 && max <= 16 && *min < max)
                );
            }
            assert_eq!((0..6).filter(|&side| bell.strong(side)).count(), 1);
        }
    }

    #[test]
    fn exact_twenty_tick_pulse_and_retrigger() {
        let mut pulse = Pulse::new();
        for _ in 0..10 {
            assert!(!pulse.step());
        }
        pulse = Pulse::new();
        for _ in 0..19 {
            assert!(!pulse.step());
        }
        assert!(pulse.step());
    }

    #[test]
    fn pending_pulse_survives_save() {
        let mut pulse = Pulse::new();
        for _ in 0..8 {
            assert!(!pulse.step());
        }
        let encoded = fastnbt::to_bytes(&pulse).unwrap();
        let mut restored: Pulse = fastnbt::from_bytes(&encoded).unwrap();
        assert_eq!(restored.remaining, 12);
        for _ in 0..11 {
            assert!(!restored.step());
        }
        assert!(restored.step());
    }
}
