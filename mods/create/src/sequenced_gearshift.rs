//! Create 6.0.10's Sequenced Gearshift instructions and redstone cycle.

use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::{
    Menu, MenuButton, Player, RegistrationError, Registry,
    abi::Pos,
    content::{Block, Content, State, World},
    interaction::{BlockUseResult, UseBlock},
    stacks::ItemDisplay,
};
use serde::{Deserialize, Serialize};

use crate::{
    AXES, STONE, StateIds,
    contraption::PaletteEntry,
    display_model::ModelDisplay,
    kinetics::{Kind, Kinetics, face_axis},
    nearest_looking_direction,
    steam_engine::spin,
};

const MAX_INSTRUCTIONS: usize = 5;
pub(crate) const ID: &str = "create:sequenced_gearshift";

const MODELS: [&str; 6] = [
    "create:block/sequenced_gearshift/idle",
    "create:block/sequenced_gearshift/seq_1",
    "create:block/sequenced_gearshift/seq_2",
    "create:block/sequenced_gearshift/seq_3",
    "create:block/sequenced_gearshift/seq_4",
    "create:block/sequenced_gearshift/seq_5",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gearshift {
    pub(crate) horizontal: u8,
    pub(crate) vertical: bool,
    pub(crate) state: u8,
}

impl Gearshift {
    pub(crate) const fn axis(self) -> u8 {
        if self.vertical { 1 } else { self.horizontal }
    }

    fn all() -> impl Iterator<Item = Self> {
        (0..=5).flat_map(|state| {
            [false, true].into_iter().flat_map(move |vertical| {
                [2, 0].map(|horizontal| Self {
                    horizontal,
                    vertical,
                    state,
                })
            })
        })
    }

    pub(crate) fn properties(self) -> String {
        format!(
            "axis={},state={},vertical={}",
            AXES[usize::from(self.horizontal)],
            self.state,
            self.vertical
        )
    }

    pub(crate) fn selector(self) -> String {
        format!("{ID}[{}]", self.properties())
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let properties: Vec<_> = Gearshift::all().map(Gearshift::properties).collect();
    let states: Vec<_> = Gearshift::all()
        .zip(&properties)
        .map(|(gear, properties)| State {
            properties,
            physical: STONE,
            model: MODELS[usize::from(gear.state)],
            rotating_model: "",
            x: if gear.vertical { 90 } else { 0 },
            y: if gear.horizontal == 0 { 90 } else { 0 },
            orientation: crate::relay_orientation(gear.axis()),
            shape: &[],
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Sequenced Gearshift",
            entity: ID,
            item_model: "create:item/sequenced_gearshift",
            states: &states,
        },
        Some(crate::placed_state),
    )?;
    for gear in Gearshift::all() {
        content.set_comparator_output(registry, &gear.selector(), gear.state)?;
    }
    Ok(())
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for gear in Gearshift::all() {
        states.add(
            content,
            ID,
            &gear.properties(),
            Some(Kind::SequencedGearshift(gear)),
        );
    }
}

pub(crate) fn placement(axis: u8, yaw: f32) -> Gearshift {
    let horizontal = if axis == 1 {
        face_axis(nearest_looking_direction(yaw, 0.0))
    } else {
        axis
    };
    Gearshift {
        horizontal,
        vertical: axis == 1,
        state: 0,
    }
}

pub(crate) fn from_palette(entry: &PaletteEntry) -> Option<Gearshift> {
    if entry.name != ID {
        return None;
    }
    match crate::states()?.kind(entry.state()?)? {
        Kind::SequencedGearshift(gear) => Some(gear),
        _ => None,
    }
}

fn faces(axis: u8) -> [u8; 2] {
    let positive = [5, 1, 3][usize::from(axis)];
    [positive, positive ^ 1]
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ShaftHalves([ModelDisplay; 2]);

impl ShaftHalves {
    pub(crate) fn show_mounted(
        &mut self,
        world: World<'_>,
        gear: Gearshift,
        shown: ItemDisplay,
        transform: impl Fn(ItemDisplay) -> ItemDisplay,
    ) {
        for (half, face) in self.0.iter_mut().zip(faces(gear.axis())) {
            half.show_shaft_half(world, face, [0.0, 0.0, 0.0, 1.0], shown, &transform);
        }
    }

    pub(crate) fn clear(&mut self, world: World<'_>) {
        for half in &mut self.0 {
            half.clear(world);
        }
    }
}

#[derive(Default)]
struct Visual {
    halves: ShaftHalves,
    last: [Option<(u8, f32)>; 2],
}

#[derive(Default)]
pub(crate) struct Visuals(HashMap<Pos, Visual>);

impl Visuals {
    pub(crate) fn event(
        &mut self,
        world: World<'_>,
        pos: Pos,
        after: Option<Kind>,
        unloaded: bool,
    ) {
        if !unloaded && matches!(after, Some(Kind::SequencedGearshift(_))) {
            self.0.entry(pos).or_default();
        } else if let Some(mut visual) = self.0.remove(&pos) {
            visual.halves.clear(world);
        }
    }

    pub(crate) fn tick(&mut self, world: World<'_>, time: u64, kinetics: &Kinetics) {
        for (&pos, visual) in &mut self.0 {
            let Some(be) = kinetics.get(pos) else {
                continue;
            };
            let Kind::SequencedGearshift(gear) = be.kind else {
                continue;
            };
            let axis = usize::from(gear.axis());
            for ((half, last), face) in visual
                .halves
                .0
                .iter_mut()
                .zip(&mut visual.last)
                .zip(faces(gear.axis()))
            {
                let rpm = be.get_speed() * Kinetics::axis_modifier(pos, be, face);
                let delta = rpm * std::f32::consts::TAU / 1200.0;
                let interval = (1.5 / delta.abs()).clamp(1.0, 5.0) as u64;
                if *last == Some((face, rpm)) && (rpm == 0.0 || !time.is_multiple_of(interval)) {
                    continue;
                }
                *last = Some((face, rpm));
                let phase = ((time.saturating_add(interval) as f64 * f64::from(delta))
                    % std::f64::consts::TAU) as f32;
                half.show_shaft_half(
                    world,
                    face,
                    spin(axis, phase),
                    ItemDisplay {
                        position: [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 0.5),
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        scale: 1.0,
                        context: 0,
                        interpolation: interval as i32,
                    },
                    |shown| shown,
                );
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Command {
    TurnAngle,
    TurnDistance,
    Delay,
    Await,
    End,
}

impl Command {
    const ALL: [Self; 5] = [
        Self::TurnAngle,
        Self::TurnDistance,
        Self::Delay,
        Self::Await,
        Self::End,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::TurnAngle => "Turn by angle",
            Self::TurnDistance => "Move by distance",
            Self::Delay => "Delay",
            Self::Await => "Await redstone pulse",
            Self::End => "End",
        }
    }

    fn value_settings(self) -> Option<(i32, i32, i32, &'static str)> {
        match self {
            Self::TurnAngle => Some((360, 45, 90, "degrees")),
            Self::TurnDistance => Some((128, 5, 5, "blocks")),
            Self::Delay => Some((600, 20, 10, "ticks")),
            Self::Await | Self::End => None,
        }
    }

    fn progress(self, speed: f32) -> f32 {
        match self {
            Self::TurnAngle => speed * 360.0 / 60.0 / 20.0,
            Self::TurnDistance => speed / 512.0,
            Self::Delay => 1.0,
            Self::Await | Self::End => 0.0,
        }
    }

    fn spins(self) -> bool {
        matches!(self, Self::TurnAngle | Self::TurnDistance)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Modifier {
    ForwardFast,
    #[default]
    Forward,
    Back,
    BackFast,
}

impl Modifier {
    const ALL: [Self; 4] = [Self::ForwardFast, Self::Forward, Self::Back, Self::BackFast];

    fn label(self) -> &'static str {
        match self {
            Self::ForwardFast => "Forward ×2",
            Self::Forward => "Forward",
            Self::Back => "Reverse",
            Self::BackFast => "Reverse ×2",
        }
    }

    fn speed(self) -> f32 {
        match self {
            Self::ForwardFast => 2.0,
            Self::Forward => 1.0,
            Self::Back => -1.0,
            Self::BackFast => -2.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Instruction {
    #[serde(rename = "Type")]
    command: Command,
    modifier: Modifier,
    value: i32,
}

impl Instruction {
    fn new(command: Command, value: i32) -> Self {
        Self {
            command,
            modifier: Modifier::Forward,
            value,
        }
    }

    fn duration(self, progress: f32, speed: f32) -> i32 {
        let remaining = f64::from(self.value as f32 - progress);
        if self.command.spins() {
            let rate = self.command.progress((speed * self.modifier.speed()).abs());
            // The actuator stops at its exact limit before the sequencer advances.
            ((remaining / f64::from(rate)).ceil() as i32).wrapping_add(2)
        } else {
            match self.command {
                Command::Delay => remaining as i32,
                Command::Await => -1,
                _ => 0,
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Context {
    mode: Command,
    value: f64,
}

impl Context {
    pub(crate) fn turn_angle(speed: i32, angle: i32) -> Self {
        Self {
            mode: Command::TurnAngle,
            value: f64::from(angle) / f64::from(speed),
        }
    }

    fn effective(self, speed: f32) -> f64 {
        (self.value * f64::from(speed)).abs()
    }

    pub(crate) fn angle(self, speed: f32) -> Option<f64> {
        (self.mode == Command::TurnAngle).then(|| self.effective(speed))
    }

    pub(crate) fn distance(self, speed: f32) -> Option<f64> {
        (self.mode == Command::TurnDistance).then(|| self.effective(speed))
    }
}

pub(crate) fn limit_step(limit: Option<f64>, step: f32) -> f32 {
    limit
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map_or(step, |limit| f64::from(step).clamp(-limit, limit) as f32)
}

pub(crate) fn spend_step(limit: &mut Option<f64>, step: f32) {
    if let Some(limit) = limit {
        *limit = (*limit - f64::from(step.abs())).max(0.0);
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub(crate) struct Program {
    instructions: Vec<Instruction>,
    instruction_index: i32,
    instruction_duration: i32,
    instruction_progress: f32,
    timer: i32,
    prev_powered: bool,
    #[serde(skip)]
    previous_speed: Option<f32>,
    #[serde(skip)]
    pending: Option<Vec<Instruction>>,
}

impl Default for Program {
    fn default() -> Self {
        Self {
            instructions: vec![
                Instruction::new(Command::TurnAngle, 90),
                Instruction::new(Command::End, 1),
            ],
            instruction_index: -1,
            instruction_duration: -1,
            instruction_progress: 0.0,
            timer: 0,
            prev_powered: false,
            previous_speed: None,
            pending: None,
        }
    }
}

impl Program {
    pub(crate) fn validate(&mut self) {
        if self.instructions.is_empty() {
            self.instructions = Self::default().instructions;
        }
        self.instructions.truncate(MAX_INSTRUCTIONS);
        if self.instruction_index < -1
            || (self.instruction_index >= 0 && self.active().is_none())
            || !self.instruction_progress.is_finite()
            || self.timer < 0
        {
            self.run(-1, 0.0);
        }
    }

    fn active(&self) -> Option<Instruction> {
        self.instructions
            .get(usize::try_from(self.instruction_index).ok()?)
            .copied()
    }

    pub(crate) fn output_multiplier(&self) -> f32 {
        self.active()
            .filter(|step| step.command.spins())
            .map_or(0.0, |step| step.modifier.speed())
    }

    pub(crate) fn stamp(&self) -> (i32, i32, i32, bool) {
        (
            self.instruction_index,
            self.instruction_duration,
            self.timer,
            self.prev_powered,
        )
    }

    pub(crate) fn active_index(&self) -> i32 {
        self.instruction_index
    }

    pub(crate) fn has_edit(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn context(&self, speed: f32) -> Option<Context> {
        let step = self.active().filter(|step| step.command.spins())?;
        let speed = f64::from(speed * step.modifier.speed());
        Some(Context {
            mode: step.command,
            value: if speed == 0.0 {
                0.0
            } else {
                f64::from(step.value) / speed
            },
        })
    }

    fn run(&mut self, index: i32, speed: f32) {
        self.instruction_index = index;
        let step = self.active().filter(|step| step.command != Command::End);
        if step.is_none() {
            self.instruction_index = -1;
        }
        self.instruction_duration = step.map_or(-1, |step| step.duration(0.0, speed));
        self.instruction_progress = 0.0;
        self.timer = 0;
    }

    /// Return the displayed instruction, keeping the last state while powered.
    pub(crate) fn tick(&mut self, powered: bool, state: u8, effective: f32, speed: f32) -> u8 {
        if let Some(instructions) = self.pending.take() {
            self.instructions = instructions;
            self.run(-1, speed);
            self.prev_powered = powered;
            return if powered { state } else { 0 };
        }
        if let (Some(previous), Some(step)) = (self.previous_speed, self.active())
            && previous.abs() != speed.abs()
        {
            if effective == 0.0 {
                self.run(-1, speed);
            } else {
                self.instruction_duration = step.duration(self.instruction_progress, speed);
                self.timer = 0;
            }
        }
        self.previous_speed = Some(speed);

        let mut started = false;
        if powered
            && !self.prev_powered
            && self
                .active()
                .is_some_and(|step| step.command == Command::Await)
        {
            self.run(self.instruction_index + 1, speed);
            started = true;
        }
        self.prev_powered = powered;
        if self.active().is_none() && powered && state == 0 && effective != 0.0 {
            self.run(0, speed);
            started = true;
        }
        if !started
            && let Some(step) = self.active()
            && self.instruction_duration >= 0
        {
            if self.timer < self.instruction_duration {
                self.timer += 1;
                self.instruction_progress += step.command.progress(speed);
            } else {
                self.run(self.instruction_index + 1, speed);
            }
        }
        if self.instruction_index < 0 {
            if powered { state } else { 0 }
        } else {
            (self.instruction_index + 1) as u8
        }
    }
}

const MENU_PREFIX: &str = "create:sequenced_gearshift/";
static SESSIONS: LazyLock<Mutex<HashMap<String, Editor>>> = LazyLock::new(Mutex::default);
static NONCE: AtomicU64 = AtomicU64::new(1);

struct Editor {
    dimension: String,
    pos: Pos,
    incarnation: u64,
    nonce: u64,
    expires: u64,
    original: Vec<Instruction>,
    instructions: Vec<Instruction>,
    row: Option<usize>,
}

fn show(player: &Player<'_>, mut editor: Editor) {
    editor.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let mut buttons = Vec::new();
    let mut button = |label: String, action: &str| {
        buttons.push(MenuButton {
            label,
            tooltip: String::new(),
            action: format!("{MENU_PREFIX}{}/{action}", editor.nonce),
        });
    };
    let body = if let Some(row) = editor.row {
        let step = editor.instructions[row];
        for (index, command) in Command::ALL.into_iter().enumerate() {
            button(command.label().into(), &format!("command/{index}"));
        }
        if let Some((max, jump, _, unit)) = step.command.value_settings() {
            for delta in [-jump, -1, 1, jump] {
                let value = (step.value + delta).clamp(1, max);
                if value != step.value {
                    button(format!("{delta:+} {unit}"), &format!("value/{value}"));
                }
            }
        }
        if step.command.spins() {
            for (index, modifier) in Modifier::ALL.into_iter().enumerate() {
                button(modifier.label().into(), &format!("speed/{index}"));
            }
        }
        button("Back".into(), "back");
        format!("Step {} · {}", row + 1, describe(step))
    } else {
        for (row, &step) in editor.instructions.iter().enumerate() {
            button(
                format!("{}. {}", row + 1, describe(step)),
                &format!("row/{row}"),
            );
        }
        button("Save".into(), "save");
        button("Cancel".into(), "cancel");
        "Select a step to edit your sequence.".into()
    };
    {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|_, editor| editor.expires > moddedmc_api::tick_count());
        sessions.insert(player.name().into(), editor);
    }
    player.show_menu(&Menu {
        title: "Sequenced Gearshift".into(),
        body,
        buttons,
    });
}

fn describe(step: Instruction) -> String {
    let mut label = step.command.label().to_owned();
    if let Some((_, _, _, unit)) = step.command.value_settings() {
        label.push_str(&format!(" · {} {unit}", step.value));
    }
    if step.command.spins() {
        label.push_str(&format!(" · {}", step.modifier.label()));
    }
    label
}

pub(crate) fn use_block(context: &UseBlock<'_>, gear: Gearshift) -> Option<BlockUseResult> {
    if let Some(item) = context
        .stack
        .read()
        .and_then(|item| fastnbt::from_bytes(&item).ok())
    {
        let item = crate::processing_recipes::item_id(&item).unwrap_or("");
        if item == "create:wrench"
            || (face_axis(context.face) == gear.axis()
                && crate::CONTENT
                    .get()
                    .and_then(|content| content.state(item))
                    .and_then(|state| crate::states()?.kind(state))
                    .is_some())
        {
            return None;
        }
    }
    let player = context
        .player
        .filter(|entity| entity.may_build())?
        .as_player()?;
    let snapshot = context.world.entity_snapshot(context.position)?;
    let instructions = crate::with_world(context.world, |kinetics| {
        kinetics
            .get(context.position)?
            .gearshift
            .as_ref()
            .map(|program| program.instructions.clone())
    })?;
    show(
        &player,
        Editor {
            dimension: context.world.dimension_id()?.into(),
            pos: context.position,
            incarnation: snapshot.incarnation,
            nonce: 0,
            expires: moddedmc_api::tick_count() + 1200,
            original: instructions.clone(),
            instructions,
            row: None,
        },
    );
    Some(BlockUseResult::Success)
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, action)) = action
        .strip_prefix(MENU_PREFIX)
        .and_then(|rest| rest.split_once('/'))
    else {
        return;
    };
    let mut editor = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if !sessions.get(player.name()).is_some_and(|editor| {
            nonce.parse::<u64>().ok() == Some(editor.nonce)
                && editor.expires > moddedmc_api::tick_count()
        }) {
            return;
        }
        let Some(editor) = sessions.remove(player.name()) else {
            return;
        };
        editor
    };
    let result = player.with_entity_context(|world, entity| {
        let pos = editor.pos;
        let p = player.position();
        if !entity.may_build()
            || world.dimension_id() != Some(editor.dimension.as_str())
            || (p.x - f64::from(pos.x) - 0.5).powi(2)
                + (p.y - f64::from(pos.y) - 0.5).powi(2)
                + (p.z - f64::from(pos.z) - 0.5).powi(2)
                > 64.0
            || world
                .entity_snapshot(pos)
                .is_none_or(|snapshot| snapshot.incarnation != editor.incarnation)
        {
            return None;
        }
        crate::with_world(world, |kinetics| {
            let be = kinetics.get_mut(pos)?;
            let program = be.gearshift.as_mut()?;
            if program.instructions != editor.original || program.pending.is_some() {
                return None;
            }
            if action == "save" && editor.row.is_none() {
                program.pending = Some(std::mem::take(&mut editor.instructions));
                Some(false)
            } else {
                editor.edit(action)
            }
        })
    });
    match result.flatten() {
        Some(true) => show(player, editor),
        Some(false) => player.action_bar("Sequence saved"),
        None => {}
    }
}

impl Editor {
    fn edit(&mut self, action: &str) -> Option<bool> {
        if action == "back" {
            self.row = None;
            return Some(true);
        }
        let (action, value) = action.split_once('/')?;
        let value = value.parse::<usize>().ok()?;
        if action == "row" && self.row.is_none() {
            self.instructions.get(value)?;
            self.row = Some(value);
            return Some(true);
        }
        let row = self.row?;
        let step = self.instructions.get_mut(row)?;
        match action {
            "command" => {
                let command = *Command::ALL.get(value)?;
                if command != step.command {
                    step.command = command;
                    step.value = command
                        .value_settings()
                        .map_or(1, |(_, _, default, _)| default);
                    if command == Command::End {
                        self.instructions.truncate(row + 1);
                    } else if row + 1 == self.instructions.len() && row + 1 < MAX_INSTRUCTIONS {
                        self.instructions.push(Instruction::new(Command::End, 1));
                    }
                }
            }
            "value" => {
                let value = i32::try_from(value).ok()?;
                let (max, ..) = step.command.value_settings()?;
                if !(1..=max).contains(&value) {
                    return None;
                }
                step.value = value;
            }
            "speed" if step.command.spins() => step.modifier = *Modifier::ALL.get(value)?,
            _ => return None,
        }
        Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_keeps_delay_progress_and_wait_requires_a_fresh_edge() {
        let mut program = Program {
            instructions: vec![
                Instruction::new(Command::Delay, 4),
                Instruction::new(Command::Await, 1),
                Instruction {
                    command: Command::TurnDistance,
                    modifier: Modifier::BackFast,
                    value: 3,
                },
                Instruction::new(Command::End, 1),
            ],
            ..Program::default()
        };
        assert_eq!(program.tick(true, 0, 64.0, 64.0), 1);
        assert_eq!(program.tick(true, 1, 64.0, 64.0), 1);
        assert_eq!(program.tick(true, 1, 64.0, 64.0), 1);
        let saved = fastnbt::to_bytes(&program).unwrap();
        let mut program: Program = fastnbt::from_bytes(&saved).unwrap();
        assert_eq!(program.tick(true, 1, 64.0, 64.0), 1);
        assert_eq!(program.tick(true, 1, 64.0, 64.0), 1);
        assert_eq!(program.tick(true, 1, 64.0, 64.0), 2);
        assert_eq!(program.tick(true, 2, 64.0, 64.0), 2);
        assert_eq!(program.tick(false, 2, 64.0, 64.0), 2);
        assert_eq!(program.tick(true, 2, 64.0, 64.0), 3);
        assert_eq!(program.output_multiplier(), -2.0);
        assert_eq!(
            program.context(64.0).and_then(|ctx| ctx.distance(-64.0)),
            Some(1.5)
        );
    }
}
