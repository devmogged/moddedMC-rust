//! Create 6.0.10's three Brass Diodes and their persistent pulse state machines.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Menu, MenuButton, Player, Pos, RegistrationError, Registry,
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
    fn settings(self) -> (i32, i32) {
        if self.interval > 1200 {
            (2, self.interval / 1200)
        } else if self.interval > 60 {
            (1, self.interval / 20)
        } else {
            (0, self.interval)
        }
    }
    fn set_interval(&mut self, interval: i32) {
        if self.interval != interval {
            self.interval = interval;
            self.phase = self.phase.clamp(0, interval);
        }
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

fn timing_interval(row: i32, value: i32) -> Option<i32> {
    if !(1..=60).contains(&value) {
        return None;
    }
    let multiplier = match row {
        0 => 1,
        1 => 20,
        2 => 1200,
        _ => return None,
    };
    Some((value * multiplier).max(2))
}

pub(crate) fn clipboard_timing(world: World<'_>, pos: Pos, diode: Diode) -> Value {
    let (row, value) = crate::with_world(world, |kinetics| {
        kinetics
            .brass_diodes
            .get(&pos)
            .copied()
            .unwrap_or_else(|| Data::load(world, pos, diode.kind))
            .settings()
    });
    fastnbt::nbt!({"Row": row, "Value": value})
}

const TIMING_PREFIX: &str = "create:diode_timing/";
const UNITS: [&str; 3] = ["Ticks", "Seconds", "Minutes"];
struct TimingSession {
    nonce: u64,
    dimension: String,
    pos: Pos,
    incarnation: u64,
    kind: Kind,
    old_interval: i32,
    row: Option<i32>,
    expires: u64,
}
static TIMING_SESSIONS: LazyLock<Mutex<HashMap<String, TimingSession>>> =
    LazyLock::new(Mutex::default);
static TIMING_NONCE: AtomicU64 = AtomicU64::new(1);

fn remember(player: &Player<'_>, session: TimingSession) {
    let mut sessions = TIMING_SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    sessions.retain(|_, session| session.expires > moddedmc_api::tick_count());
    sessions.insert(player.name().into(), session);
}

fn show_timing_units(player: &Player<'_>, session: TimingSession) {
    let nonce = session.nonce;
    let body = format!(
        "Current interval: {} ticks. Select a unit.",
        session.old_interval
    );
    remember(player, session);
    player.show_menu(&Menu {
        title: "Redstone Interval".into(),
        body,
        buttons: UNITS
            .iter()
            .enumerate()
            .map(|(row, unit)| MenuButton {
                label: (*unit).into(),
                tooltip: "Choose a value from 1 to 60".into(),
                action: format!("{TIMING_PREFIX}{nonce}/unit/{row}"),
            })
            .collect(),
    });
}

fn show_timing_values(player: &Player<'_>, mut session: TimingSession, row: i32) {
    session.nonce = TIMING_NONCE.fetch_add(1, Ordering::Relaxed);
    session.row = Some(row);
    let nonce = session.nonce;
    remember(player, session);
    player.show_menu(&Menu {
        title: format!("Redstone Interval - {}", UNITS[row as usize]),
        body: "Select the interval. The minimum is two ticks.".into(),
        buttons: (if row == 0 { 2 } else { 1 }..=60)
            .map(|value| MenuButton {
                label: value.to_string(),
                tooltip: format!("{} ticks", timing_interval(row, value).unwrap()),
                action: format!("{TIMING_PREFIX}{nonce}/value/{value}"),
            })
            .collect(),
    });
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, op, value)) = action.strip_prefix(TIMING_PREFIX).and_then(|rest| {
        let (nonce, rest) = rest.split_once('/')?;
        let (op, value) = rest.split_once('/')?;
        Some((nonce.parse::<u64>().ok()?, op, value.parse::<i32>().ok()?))
    }) else {
        return;
    };
    let session = {
        let mut sessions = TIMING_SESSIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !sessions.get(player.name()).is_some_and(|s| {
            s.nonce == nonce
                && s.expires > moddedmc_api::tick_count()
                && match (op, s.row) {
                    ("unit", None) => (0..=2).contains(&value),
                    ("value", Some(row)) => timing_interval(row, value).is_some(),
                    _ => false,
                }
        }) {
            return;
        }
        sessions.remove(player.name()).unwrap()
    };
    player.with_entity_context(|world, entity| {
        if !entity.may_build() || world.dimension_id() != Some(session.dimension.as_str()) {
            return;
        }
        let p = player.position();
        if (p.x - f64::from(session.pos.x) - 0.5).powi(2)
            + (p.y - f64::from(session.pos.y) - 0.5).powi(2)
            + (p.z - f64::from(session.pos.z) - 0.5).powi(2)
            > 64.0
        {
            return;
        }
        let changed = crate::with_world(world, |kinetics| {
            let Some(snapshot) = world.entity_snapshot(session.pos).filter(|snapshot| {
                snapshot.incarnation == session.incarnation
                    && crate::states()
                        .and_then(|states| states.brass_diodes.get(&snapshot.state))
                        .is_some_and(|diode| diode.kind == session.kind)
            }) else {
                return false;
            };
            let Some(data) = kinetics.brass_diodes.get_mut(&session.pos) else {
                return false;
            };
            if data.interval != session.old_interval {
                return false;
            }
            let Some(row) = session.row else {
                return true;
            };
            let Some(interval) = timing_interval(row, value) else {
                return false;
            };
            let mut next = *data;
            next.set_interval(interval);
            // The compare operation requires the full saved block entity,
            // including its identity/coordinates, not just our runtime fields.
            let Ok(mut saved) = fastnbt::from_bytes::<crate::filtering::Compound>(&snapshot.nbt)
            else {
                return false;
            };
            saved.insert("ScrollValue".into(), Value::Int(next.interval));
            saved.insert("State".into(), Value::Int(next.phase));
            saved.insert(
                "moddedmc:PendingInputTicks".into(),
                Value::Int(next.pending),
            );
            if !fastnbt::to_bytes(&saved)
                .is_ok_and(|bytes| world.compare_entity(session.pos, &snapshot, &bytes))
            {
                return false;
            }
            *data = next;
            true
        });
        if changed && op == "unit" {
            show_timing_values(player, session, value);
        } else if changed {
            player.action_bar("Redstone interval saved");
        }
    });
}

fn open_timing(context: &UseBlock<'_>, diode: Diode) -> Option<BlockUseResult> {
    let player = context
        .player
        .filter(|player| player.may_build())?
        .as_player()?;
    let snapshot = context.world.entity_snapshot(context.position)?;
    let interval = crate::with_world(context.world, |kinetics| {
        kinetics
            .brass_diodes
            .get(&context.position)
            .map(|data| data.interval)
    })?;
    show_timing_units(
        &player,
        TimingSession {
            nonce: TIMING_NONCE.fetch_add(1, Ordering::Relaxed),
            dimension: context.world.dimension_id()?.into(),
            pos: context.position,
            incarnation: snapshot.incarnation,
            kind: diode.kind,
            old_interval: interval,
            row: None,
            expires: moddedmc_api::tick_count().saturating_add(1200),
        },
    );
    Some(BlockUseResult::Success)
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
    if !context.player.is_some_and(|player| player.may_build()) {
        return None;
    }
    // The companion has no long-press value-settings board yet. Preserve normal
    // short-use inversion; expose the same interval values via empty-hand sneak-use.
    if context.sneaking {
        return if context.main_hand && context.face == 1 && context.stack.count() == 0 {
            if context.with_item {
                Some(BlockUseResult::TryEmptyHand)
            } else {
                open_timing(context, diode)
            }
        } else {
            None
        };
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
    fn timing_rows_and_release_clamping() {
        assert_eq!(timing_interval(0, 1), Some(2));
        assert_eq!(timing_interval(0, 60), Some(60));
        assert_eq!(timing_interval(1, 60), Some(1200));
        assert_eq!(timing_interval(2, 60), Some(72000));
        assert_eq!(timing_interval(2, 61), None);
        assert_eq!(timing_interval(3, 10), None);
        let mut data = Data {
            interval: 72000,
            phase: 3500,
            pending: 1,
        };
        assert_eq!(data.settings(), (2, 60));
        data.set_interval(1200);
        assert_eq!(data.settings(), (1, 60));
        assert_eq!(data.phase, 1200);
        data.set_interval(60);
        assert_eq!(data.settings(), (0, 60));
        assert_eq!(data.phase, 60);
        assert_eq!(data.pending, 1);
        data.phase = 62;
        data.set_interval(60);
        assert_eq!(data.phase, 62);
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
