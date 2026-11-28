//! Create 6.0.10's three Brass Diodes and their persistent pulse state machines.
use std::collections::HashMap;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, State, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, RedstoneQuery, UseBlock},
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTENT, DIRECTIONS, EFFECTS, StateIds, WRENCH,
    belt_tunnel::{read, shift},
    processing_recipes::item_id,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Repeater,
    Extender,
    Timer,
}

impl Kind {
    const ALL: [Self; 3] = [Self::Repeater, Self::Extender, Self::Timer];

    fn name(self) -> &'static str {
        match self {
            Self::Repeater => "pulse_repeater",
            Self::Extender => "pulse_extender",
            Self::Timer => "pulse_timer",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Repeater => "create:pulse_repeater",
            Self::Extender => "create:pulse_extender",
            Self::Timer => "create:pulse_timer",
        }
    }
    fn display_name(self) -> &'static str {
        match self {
            Self::Repeater => "Pulse Repeater",
            Self::Extender => "Pulse Extender",
            Self::Timer => "Pulse Timer",
        }
    }
    fn interval(self) -> i32 {
        if self == Self::Timer { 20 } else { 2 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Diode {
    kind: Kind,
    facing: u8,
    inverted: bool,
    powered: bool,
    powering: bool,
}

impl Diode {
    pub(crate) fn inverted(self) -> bool {
        self.inverted
    }
    fn all(kind: Kind) -> impl Iterator<Item = Self> {
        (2..6).flat_map(move |facing| {
            (0..8).map(move |bits| Self {
                kind,
                facing,
                inverted: bits & 1 != 0,
                powered: bits & 2 != 0,
                powering: bits & 4 != 0,
            })
        })
    }
    fn properties(self) -> String {
        format!(
            "facing={},inverted={},powered={},powering={}",
            DIRECTIONS[usize::from(self.facing)],
            self.inverted,
            self.powered,
            self.powering
        )
    }
    fn id(self, content: Content) -> Option<u32> {
        content.state(&format!("{}[{}]", self.kind.id(), self.properties()))
    }
    fn output(self) -> bool {
        self.inverted ^ self.powering
    }
    fn model(self) -> String {
        let name = self.kind.name();
        match (self.powered, self.output()) {
            (false, false) => format!("create:block/diodes/{name}"),
            (true, false) => format!("create:block/{name}_powered"),
            (false, true) => format!("create:block/{name}_powering"),
            (true, true) => format!("create:block/{name}_powered_powering"),
        }
    }
    fn rotation(self) -> i16 {
        [180, 0, 90, 270][usize::from(self.facing - 2)]
    }
    fn input(self, world: World<'_>, pos: Pos) -> bool {
        let source = shift(pos, self.facing);
        if world.signal(source, self.facing) > 0 {
            return true;
        }
        CONTENT
            .get()
            .and_then(|content| content.describe_state(read(world, source)))
            .is_some_and(|description| {
                description
                    .strip_prefix("minecraft:redstone_wire[")
                    .is_some_and(|props| {
                        props.trim_end_matches(']').split(',').any(|prop| {
                            prop.strip_prefix("power=")
                                .is_some_and(|power| power != "0")
                        })
                    })
            })
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for kind in Kind::ALL {
        let rows: Vec<_> = Diode::all(kind)
            .map(|diode| {
                let physical = format!(
                    "minecraft:repeater[delay=1,facing={},locked=false,powered={}]",
                    DIRECTIONS[usize::from(diode.facing)],
                    diode.output()
                );
                (diode, diode.properties(), diode.model(), physical)
            })
            .collect();
        let states: Vec<_> = rows
            .iter()
            .map(|(diode, properties, model, physical)| State {
                properties,
                physical,
                model: "",
                rotating_model: model,
                x: 0,
                y: 0,
                orientation: crate::directed_detector::orientation(0, diode.rotation()),
                shape: &[],
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: kind.id(),
                display_name: kind.display_name(),
                entity: kind.id(),
                item_model: &format!("create:item/{}", kind.name()),
                states: &states,
            },
            Some(crate::placed_state),
        )?;
    }
    Ok(())
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for kind in Kind::ALL {
        for diode in Diode::all(kind) {
            states.add(content, kind.id(), &diode.properties(), None);
            if let Some(id) = diode.id(content) {
                states.brass_diodes.insert(id, diode);
            }
        }
    }
}

pub(crate) fn place(args: &Placement<'_>, diode: Diode) -> Option<u32> {
    if !args.world.face_sturdy(shift(args.position, 0), 1) {
        return None;
    }
    Diode {
        facing: crate::nearest_looking_direction(args.yaw, 0.0) ^ 1,
        inverted: false,
        powered: false,
        powering: false,
        ..diode
    }
    .id(*CONTENT.get()?)
}

pub(crate) fn signal(diode: Diode, query: &RedstoneQuery<'_>) -> u8 {
    if diode.output() && query.direction == diode.facing {
        15
    } else {
        0
    }
}

pub(crate) fn connects(diode: Diode, direction: u8) -> bool {
    direction == diode.facing || direction == diode.facing ^ 1
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Data {
    #[serde(rename = "State")]
    phase: i32,
    #[serde(rename = "ScrollValue")]
    interval: i32,
    // Preserve the pending inherited DiodeBlock scheduled transition across unload/restart.
    #[serde(rename = "moddedmc:PendingInputTicks")]
    pending: i32,
}

impl Data {
    fn new(kind: Kind) -> Self {
        Self {
            interval: kind.interval(),
            ..Self::default()
        }
    }
    fn load(world: World<'_>, pos: Pos, kind: Kind) -> Self {
        let mut data = world
            .entity(pos)
            .and_then(|bytes| fastnbt::from_bytes::<Self>(&bytes).ok())
            .unwrap_or_else(|| Self::new(kind));
        if data.interval == 0 {
            data.interval = kind.interval();
        }
        data.interval = data.interval.clamp(2, 72_000);
        data.phase = data.phase.clamp(0, data.interval + 2);
        data.pending = data.pending.clamp(0, 2);
        data
    }
    fn save(self, world: World<'_>, pos: Pos) -> bool {
        fastnbt::to_bytes(&self).is_ok_and(|bytes| world.set_entity(pos, &bytes))
    }
    fn schedule(&mut self, diode: Diode, input: bool, delay: i32) {
        if self.pending == 0 && diode.powered != input {
            self.pending = delay;
        }
    }
    fn input_tick(&mut self, diode: &mut Diode, input: bool) {
        if self.pending == 0 {
            return;
        }
        self.pending -= 1;
        if self.pending != 0 {
            return;
        }
        if diode.powered {
            if !input {
                diode.powered = false;
            }
        } else {
            diode.powered = true;
            if !input {
                self.pending = 2;
            }
        }
    }
    fn tick(&mut self, diode: &mut Diode) {
        match diode.kind {
            Kind::Repeater => {
                if self.phase <= 0 && !diode.powered {
                    return;
                }
                if self.phase > self.interval + 1 {
                    if !diode.powered && !diode.powering {
                        self.phase = 0;
                    }
                    return;
                }
                self.phase += 1;
                if self.phase == self.interval - 1 && !diode.powering {
                    diode.powering = true;
                }
                if self.phase == self.interval + 1 && diode.powering {
                    diode.powering = false;
                }
            }
            Kind::Extender => {
                if self.phase <= 0 && !diode.powered {
                    return;
                }
                if self.phase <= 0 || diode.powered {
                    diode.powering = true;
                    self.phase = self.interval;
                } else if self.phase == 1 {
                    diode.powering = false;
                    self.phase = 0;
                } else {
                    self.phase -= 1;
                }
            }
            Kind::Timer => {
                if diode.powered || self.phase >= self.interval - 1 {
                    self.phase = 0;
                } else {
                    self.phase += 1;
                }
                diode.powering = !diode.powered
                    && if self.interval == 2 {
                        self.phase == 0
                    } else {
                        self.phase <= 1
                    };
            }
        }
    }
}

fn write(world: World<'_>, pos: Pos, old: Diode, new: Diode) -> bool {
    let Some(id) = CONTENT.get().and_then(|&content| new.id(content)) else {
        return false;
    };
    if world.write(&[BlockUpdate {
        position: pos,
        state: id,
        flags: content::UPDATE_ALL,
    }]) != 1
    {
        return false;
    }
    if old.output() != new.output() || old.facing != new.facing {
        world.update_neighbors(shift(pos, old.facing ^ 1));
        if old.facing != new.facing {
            world.update_neighbors(shift(pos, new.facing ^ 1));
        }
    }
    true
}

pub(crate) fn event(
    world: World<'_>,
    states: &StateIds,
    data: &mut HashMap<Pos, Data>,
    event: &ContentEvent,
) {
    let pos = event.position;
    if event.reason == content::UNLOADED {
        data.remove(&pos);
        return;
    }
    let Some(&diode) = states.brass_diodes.get(&read(world, pos)) else {
        data.remove(&pos);
        if let Some(old) = states.brass_diodes.get(&event.previous) {
            world.update_neighbors(shift(pos, old.facing ^ 1));
        }
        return;
    };
    let under = shift(pos, 0);
    if event.reason == content::NEIGHBOR_CHANGED
        && read(world, under) != content::UNLOADED_STATE
        && !world.face_sturdy(under, 1)
    {
        world.destroy(pos, true);
        data.remove(&pos);
        return;
    }
    let new_block = states
        .brass_diodes
        .get(&event.previous)
        .is_none_or(|old| old.kind != diode.kind);
    let current = data
        .entry(pos)
        .or_insert_with(|| Data::load(world, pos, diode.kind));
    let old = *current;
    current.schedule(
        diode,
        diode.input(world, pos),
        if new_block && event.reason == content::STATE_CHANGED {
            1
        } else {
            2
        },
    );
    if *current != old || new_block {
        current.save(world, pos);
    }
}

pub(crate) fn tick(world: World<'_>, states: &StateIds, data: &mut HashMap<Pos, Data>) {
    data.retain(|&pos, current| {
        let Some(&diode) = states.brass_diodes.get(&read(world, pos)) else {
            return false;
        };
        let mut next = diode;
        let old = *current;
        if current.pending > 0 {
            current.input_tick(&mut next, diode.input(world, pos));
        }
        current.tick(&mut next);
        if next != diode && !write(world, pos, diode, next) {
            *current = old;
            return true;
        }
        if *current != old && !current.save(world, pos) {
            *current = old;
        }
        true
    });
}

pub(crate) fn use_block(context: &UseBlock<'_>, diode: Diode) -> Option<BlockUseResult> {
    if context.sneaking || !context.player.is_some_and(|player| player.may_build()) {
        return None;
    }
    let item = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<fastnbt::Value>(&bytes).ok());
    if item.as_ref().and_then(item_id) == Some(WRENCH) {
        return None;
    }
    let next = Diode {
        inverted: !diode.inverted,
        ..diode
    };
    if !write(context.world, context.position, diode, next) {
        return Some(BlockUseResult::Fail);
    }
    if let Some(effects) = EFFECTS.get() {
        let pos = context.position;
        effects.play_sound(
            context.world,
            [pos.x, pos.y, pos.z].map(|axis| f64::from(axis) + 0.5),
            "minecraft:block.lever.click",
            SOUND_BLOCKS,
            0.3,
            if next.inverted { 0.6 } else { 0.5 },
        );
    }
    Some(BlockUseResult::Success)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn diode(kind: Kind) -> Diode {
        Diode {
            kind,
            facing: 2,
            inverted: false,
            powered: false,
            powering: false,
        }
    }
    #[test]
    fn exact_state_inventory() {
        for kind in Kind::ALL {
            let states: std::collections::HashSet<_> =
                Diode::all(kind).map(Diode::properties).collect();
            assert_eq!(states.len(), 32);
        }
    }
    #[test]
    fn repeater_emits_two_ticks_and_requires_release() {
        let mut block = diode(Kind::Repeater);
        let mut data = Data {
            interval: 4,
            ..Data::new(block.kind)
        };
        block.powered = true;
        let trace: Vec<_> = (0..10)
            .map(|_| {
                data.tick(&mut block);
                block.output()
            })
            .collect();
        assert_eq!(
            trace,
            [
                false, false, true, true, false, false, false, false, false, false
            ]
        );
        block.powered = false;
        data.tick(&mut block);
        assert_eq!(data.phase, 0);
        block.powered = true;
        data.tick(&mut block);
        assert_eq!(data.phase, 1);
    }
    #[test]
    fn extender_counts_from_last_powered_tick() {
        let mut block = diode(Kind::Extender);
        let mut data = Data {
            interval: 4,
            ..Data::new(block.kind)
        };
        block.powered = true;
        for _ in 0..8 {
            data.tick(&mut block);
            assert!(block.output());
            assert_eq!(data.phase, 4);
        }
        block.powered = false;
        let trace: Vec<_> = (0..4)
            .map(|_| {
                data.tick(&mut block);
                block.output()
            })
            .collect();
        assert_eq!(trace, [true, true, true, false]);
    }
    #[test]
    fn timer_period_and_inhibition() {
        let mut block = diode(Kind::Timer);
        let mut data = Data {
            interval: 4,
            ..Data::new(block.kind)
        };
        let trace: Vec<_> = (0..8)
            .map(|_| {
                data.tick(&mut block);
                block.output()
            })
            .collect();
        assert_eq!(trace, [true, false, false, true, true, false, false, true]);
        block.powered = true;
        data.tick(&mut block);
        assert!(!block.output());
        assert_eq!(data.phase, 0);
        block.inverted = true;
        assert!(block.output());
    }
    #[test]
    fn short_input_still_generates_inherited_two_tick_power_pulse_after_restart() {
        let mut block = diode(Kind::Repeater);
        let mut data = Data::new(block.kind);
        data.schedule(block, true, 2);
        data.input_tick(&mut block, true);
        let encoded = fastnbt::to_bytes(&data).unwrap();
        let mut data: Data = fastnbt::from_bytes(&encoded).unwrap();
        data.input_tick(&mut block, false);
        assert!(block.powered);
        data.input_tick(&mut block, false);
        assert!(block.powered);
        data.input_tick(&mut block, false);
        assert!(!block.powered);
    }
}
