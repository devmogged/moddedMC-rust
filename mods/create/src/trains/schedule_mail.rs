//! Package retrieval/delivery instructions for the station scheduler.
//! The stock-client editor uses the shared text/dialog protocol; it does not
//! require the released modded client's schedule screen.
use super::{
    schedule_cargo::Threshold,
    schedule_conditions::{self, Settings},
    schedule_groups::Waits,
    schedule_instructions::Instruction,
    targeting::Selection,
};
use crate::release_factories::{
    INSTRUCTION_DESTINATION, INSTRUCTION_PACKAGE_DELIVERY, INSTRUCTION_PACKAGE_RETRIEVAL,
    INSTRUCTION_RENAME, INSTRUCTION_THROTTLE,
};
use moddedmc_api::{
    InterfaceUnavailable, Menu, MenuButton, Player,
    interaction::{self, ItemUse, ItemUsePhase, ItemUseResult, PlayerStackData},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicI64, Ordering},
    },
};

// Keep route validation and the held item's serialized data bounded.
const MAX_DESTINATIONS: usize = 64;
const MAX_SCHEDULE_FILTER_BYTES: usize = 8192;
const PREFIX: &str = "create:mail_schedule/";
static STACKS: OnceLock<PlayerStackData> = OnceLock::new();
static NONCE: AtomicI64 = AtomicI64::new(1);
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Program {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) retrieve: Option<String>,
    pub(super) deliver: bool,
}

impl Program {
    fn valid(&self) -> bool {
        (self.retrieve.is_some() || self.deliver)
            && self.retrieve.as_deref().is_none_or(valid_filter)
    }
}

fn valid_filter(filter: &str) -> bool {
    filter.len() <= 25
        && filter.bytes().filter(|b| *b == b'*').count() <= 3
        && filter
            .bytes()
            .all(|b| b.is_ascii() && !b.is_ascii_control() && b != b'/')
}

/// Create's destination text uses Catnip glob matching and at most three
/// asterisks. Bound the native editor payload, not the matched station name.
pub(super) fn valid_station_filter(pattern: &str) -> bool {
    !pattern.is_empty()
        && pattern.len() <= 128
        && pattern.bytes().filter(|&b| b == b'*').count() <= 3
        && !pattern.chars().any(char::is_control)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct StopWait {
    pub(super) stop: usize,
    pub(super) condition: Waits<Settings>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct ItemData {
    nonce: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) program: Option<Program>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) station: Option<Selection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) station_filter: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) following_filters: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) following: Vec<Selection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) cycle_choice: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) saved_progress: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) instructions: Vec<Instruction>,
    #[serde(default)]
    pub(super) append: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) condition: Option<Waits<Settings>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) stop_waits: Vec<StopWait>,
}

impl ItemData {
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        if let Ok(data) = fastnbt::from_bytes::<Self>(bytes) {
            if data.program.as_ref().is_none_or(Program::valid)
                && data.following.len() < MAX_DESTINATIONS
                && Instruction::check(
                    &data.instructions,
                    data.following.len()
                        + data.following_filters.len()
                        + usize::from(data.station.is_some() || data.station_filter.is_some()),
                )
                && (data.following.is_empty() || data.station.is_some())
                && (data.cycle_choice.is_none()
                    || data.station.is_some()
                    || data.station_filter.is_some()
                    || (data.program.is_none() && data.saved_progress.is_none()))
                && (data.saved_progress.is_none()
                    || data.station.is_some()
                    || data.station_filter.is_some())
                && (data.following_filters.is_empty() || data.station_filter.is_some())
                && data.following_filters.len() < MAX_DESTINATIONS
                && data
                    .following_filters
                    .iter()
                    .all(|filter| valid_station_filter(filter))
                && data.station_filter.as_deref().is_none_or(|filter| {
                    valid_station_filter(filter)
                        && data.station.is_none()
                        && data.program.is_none()
                        && !data.append
                })
                && (data.program.is_none()
                    || (data.station.is_none() && !data.append && data.stop_waits.is_empty()))
                && data.stop_waits_shape_valid()
            {
                return Some(data);
            }
            return None;
        }
        fastnbt::from_bytes(bytes).ok().map(|station| Self {
            station: Some(station),
            ..Self::default()
        })
    }

    fn current_stop(&self) -> Option<usize> {
        (!self.append && (self.station.is_some() || self.station_filter.is_some()))
            .then_some(self.following.len() + self.following_filters.len() + 1)
    }

    /// The existing title action applies to the latest authored destination,
    /// including a named filter. Keep throttle's physical-station policy.
    fn instruction_stop(&self, op: &str) -> Option<usize> {
        match op {
            "rename" => self.current_stop(),
            "throttle" if self.station.is_some() && !self.append => Some(self.following.len() + 1),
            _ => None,
        }
    }

    fn edit_instruction(&mut self, op: &str, value: &str) -> bool {
        self.instruction_stop(op)
            .is_some_and(|stop| Instruction::edit(&mut self.instructions, stop, op, value))
    }

    fn progress(&self) -> Option<usize> {
        self.saved_progress
            .zip(self.current_stop())
            .map(|(index, count)| index.min(count - 1))
    }

    /// The stock dialog uses the latest destination by default, or an
    /// explicit one-based "2: powered" prefix to edit an earlier stop.
    fn stop_wait_input<'a>(&self, text: &'a str) -> Option<(usize, &'a str)> {
        let last = self.current_stop()?;
        let (stop, expression) = if let Some((prefix, expression)) = text.split_once(':')
            && !prefix.is_empty()
            && prefix.bytes().all(|byte| byte.is_ascii_digit())
        {
            (prefix.parse::<usize>().ok()?, expression.trim())
        } else {
            (last, text.trim())
        };
        ((1..=last).contains(&stop) && !expression.is_empty()).then_some((stop, expression))
    }

    fn stop_waits_shape_valid(&self) -> bool {
        let count = self.following.len()
            + self.following_filters.len()
            + usize::from(self.station.is_some() || self.station_filter.is_some());
        self.sample_bytes() <= MAX_SCHEDULE_FILTER_BYTES
            && self.stop_waits.len() <= count
            && self.stop_waits.iter().enumerate().all(|(i, entry)| {
                entry.stop > 0
                    && entry.stop <= count
                    && !Instruction::waypoint(&self.instructions, entry.stop)
                    && !self.stop_waits[..i]
                        .iter()
                        .any(|previous| previous.stop == entry.stop)
            })
    }

    fn sample_bytes(&self) -> usize {
        self.condition.as_ref().map_or(0, Waits::sample_bytes)
            + self
                .stop_waits
                .iter()
                .map(|entry| entry.condition.sample_bytes())
                .sum::<usize>()
            + self
                .instructions
                .iter()
                .map(Instruction::sample_bytes)
                .sum::<usize>()
    }

    fn sample_address(text: &str) -> Option<([usize; 3], bool)> {
        if text.len() > 24 {
            return None;
        }
        let text = text.trim();
        let (address, clear) = text
            .strip_suffix(" clear")
            .map_or((text, false), |address| (address, true));
        let mut fields = address.split(':');
        let mut next = || -> Option<usize> {
            let number = fields.next()?;
            if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            number.parse::<usize>().ok()?.checked_sub(1)
        };
        let indexes = [next()?, next()?, next()?];
        fields.next().is_none().then_some((indexes, clear))
    }

    pub(super) fn select(&mut self, destination: Selection) -> bool {
        if self.append
            && let Some(first) = &self.station
        {
            let previous = self.following.last().unwrap_or(first);
            if *previous == destination
                || previous.dimension != destination.dimension
                || self.following.len() + 1 >= MAX_DESTINATIONS
            {
                return false;
            }
            self.following.push(destination);
        } else {
            self.station = Some(destination);
            self.following.clear();
            self.saved_progress = None;
            self.instructions.clear();
            self.stop_waits.clear();
        }
        self.append = false;
        self.program = None;
        self.station_filter = None;
        self.following_filters.clear();
        true
    }

    pub(super) fn reclaimed(
        program: Option<Program>,
        destinations: &[Selection],
        named: Option<(String, Vec<String>)>,
        instructions: &[Instruction],
        condition: Option<Waits<Settings>>,
        stop_waits: &[StopWait],
        (cycle_choice, saved_progress): (Option<bool>, Option<usize>),
    ) -> Option<Vec<u8>> {
        if program.is_none()
            && named.is_none()
            && instructions.is_empty()
            && condition.is_none()
            && stop_waits.is_empty()
            && cycle_choice.is_none()
            && saved_progress.is_none()
            && let [station] = destinations
        {
            return fastnbt::to_bytes(station).ok();
        }
        let (station_filter, following_filters) = named
            .map_or((None, Vec::new()), |(first, following)| {
                (Some(first), following)
            });
        fastnbt::to_bytes(&Self {
            nonce: NONCE.fetch_add(1, Ordering::Relaxed),
            program,
            station: destinations.first().cloned(),
            station_filter,
            following_filters,
            following: destinations.get(1..).unwrap_or_default().to_vec(),
            cycle_choice,
            saved_progress,
            append: false,
            instructions: instructions.to_vec(),
            condition,
            stop_waits: stop_waits.to_vec(),
        })
        .ok()
    }
}

struct Session {
    nonce: i64,
    expires: u64,
    expected: Vec<u8>,
    offhand: Option<Vec<i8>>,
}

fn offhand_sample(player: &Player<'_>) -> Option<Vec<i8>> {
    player
        .with_entity_context(|_, entity| Threshold::snapshot(entity.player_inventory_stack(40)?))?
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = STACKS.set(interaction::require_player_stack_data()?);
    Ok(())
}

pub(crate) fn use_item(context: &mut ItemUse<'_>) -> ItemUseResult {
    if !context.main_hand || context.phase != ItemUsePhase::Start {
        return ItemUseResult::Pass;
    }
    let Some(entity) = context.player.filter(|entity| entity.may_build()) else {
        return ItemUseResult::Handled;
    };
    let Some(player) = entity.as_player() else {
        return ItemUseResult::Handled;
    };
    if context.stack.count() != 1 {
        context.action_bar("Hold one Train Schedule to edit it");
        return ItemUseResult::Handled;
    }
    let payload = context.stack.data();
    let mut data = if let Some(payload) = payload.as_deref() {
        let Some(data) = ItemData::decode(payload) else {
            context.action_bar("The Train Schedule could not be read");
            return ItemUseResult::Handled;
        };
        data
    } else {
        // The release's fresh Schedule starts cyclic. Old serialized items
        // without an explicit choice still use their original behavior.
        ItemData {
            cycle_choice: Some(true),
            ..ItemData::default()
        }
    };
    data.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let Ok(expected) = fastnbt::to_bytes(&data) else {
        return ItemUseResult::Handled;
    };
    if !context.stack.set_data(&expected) {
        return ItemUseResult::Handled;
    }
    let offhand = entity
        .player_inventory_stack(40)
        .and_then(Threshold::snapshot);
    let has_offhand = offhand.is_some();
    let now = moddedmc_api::tick_count();
    let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    sessions.retain(|_, session| session.expires > now);
    sessions.insert(
        player.name().into(),
        Session {
            nonce: data.nonce,
            expires: now.saturating_add(1200),
            expected,
            offhand,
        },
    );
    drop(sessions);
    show(&player, &data, has_offhand);
    ItemUseResult::Handled
}

fn show_redstone(
    data: &ItemData,
    action: impl Fn(&str) -> String,
    rows: &mut Vec<serde_json::Value>,
    buttons: &mut Vec<MenuButton>,
    actions: &mut HashMap<String, bool>,
    free_text_actions: &mut Vec<String>,
) {
    let Some(stop) = data
        .current_stop()
        .filter(|_| super::schedule_instructions::redstone_enabled())
    else {
        return;
    };
    for (op, label, hint) in [
        (
            "redstone_power",
            super::schedule_instructions::REDSTONE_LABEL,
            "Power Level: 1–15 (or stop:power, e.g. 2:7)",
        ),
        (
            "redstone_sample",
            "Set Redstone Link frequency",
            "Copy offhand to stop:slot (2:1); add ' clear' to remove",
        ),
    ] {
        let key = action(op);
        actions.insert(key.clone(), true);
        free_text_actions.push(key.clone());
        rows.push(serde_json::json!({
            "label":format!("{label} ({hint}) – {}", Instruction::signal_label(&data.instructions, stop)),
            "icon":"create:redstone_link", "free_text":true,
            "action":key,"typed":key,"close":true
        }));
        buttons.push(MenuButton {
            label: label.into(),
            tooltip: hint.into(),
            action: key,
        });
    }
    let key = action("redstone_remove");
    actions.insert(key.clone(), true);
    free_text_actions.push(key.clone());
    rows.push(serde_json::json!({
        "label":"Remove Redstone Link instruction","icon":"create:redstone_link",
        "free_text":true,"action":key,"typed":key,"close":true
    }));
    buttons.push(MenuButton {
        label: "Remove Redstone Link instruction".into(),
        tooltip: "Enter its one-based destination".into(),
        action: key,
    });
}

fn show(player: &Player<'_>, data: &ItemData, has_offhand: bool) {
    let action = |op: &str| format!("{PREFIX}{}/{op}", data.nonce);
    let mut rows = Vec::new();
    let mut buttons = Vec::new();
    let mut actions = HashMap::new();
    let mut free_text_actions = Vec::new();
    for (label, op, typed) in [
        (INSTRUCTION_PACKAGE_RETRIEVAL.1, "retrieve", true),
        (INSTRUCTION_PACKAGE_DELIVERY.1, "deliver", false),
        ("Retrieve then deliver", "both", true),
        (INSTRUCTION_DESTINATION.1, "append", false),
    ] {
        let plain = action(op);
        actions.insert(plain.clone(), false);
        let mut row = serde_json::json!({"label":label,"action":plain,"close":true});
        if typed {
            let text = action(&format!("{op}_filter"));
            actions.insert(text.clone(), true);
            row["typed"] = serde_json::Value::String(text);
        }
        rows.push(row);
        buttons.push(MenuButton {
            label: label.into(),
            tooltip: String::new(),
            action: plain,
        });
    }
    let destination_action = action("station_filter");
    actions.insert(destination_action.clone(), true);
    free_text_actions.push(destination_action.clone());
    rows.push(serde_json::json!({
        "label":"Destination name (for example Ore *)",
        "icon":"create:track_station",
        "free_text":true,
        "action":destination_action,
        "typed":destination_action,
        "close":true
    }));
    buttons.push(MenuButton {
        label: "Destination name".into(),
        tooltip: "Enter a station name or Catnip glob".into(),
        action: destination_action,
    });
    let mut current = data.program.as_ref().map_or_else(
        || match &data.station {
            Some(_) => format!(
                "Station schedule ({} destinations)",
                data.following.len() + 1
            ),
            None => "Station schedule".to_owned(),
        },
        |program| match (&program.retrieve, program.deliver) {
            (Some(filter), true) => format!(
                "Retrieve {} then deliver",
                if filter.is_empty() { "all" } else { filter }
            ),
            (Some(filter), false) => format!(
                "Retrieve {}",
                if filter.is_empty() { "all" } else { filter }
            ),
            _ => "Deliver packages".into(),
        },
    );
    if let Some(filter) = &data.station_filter {
        current = format!("Destination: {filter}");
        if !data.following_filters.is_empty() {
            current = format!(
                "Destinations: {filter} → {}",
                data.following_filters.join(" → ")
            );
        }
    }
    let definitions = schedule_conditions::definitions();
    if let Some(condition) = &data.condition {
        current = match condition {
            Waits::Single(step) => {
                let label = definitions
                    .iter()
                    .find(|(id, _)| id == &step.id)
                    .map_or(step.id.as_str(), |(_, def)| def.label.as_str());
                if step.value.is_empty() {
                    label.to_owned()
                } else {
                    let sample = if step.sample.is_some() {
                        " (saved offhand sample)"
                    } else {
                        ""
                    };
                    format!("{label}: {}{sample}", step.value)
                }
            }
            Waits::Group { .. } => condition.text(),
        };
        let clear = action("clear_condition");
        actions.insert(clear.clone(), false);
        rows.push(serde_json::json!({"label":"Clear wait condition","action":clear,"close":true}));
        buttons.push(MenuButton {
            label: "Clear wait condition".into(),
            tooltip: String::new(),
            action: clear,
        });
    }
    for (index, (id, def)) in definitions.iter().enumerate() {
        let plain = action(&format!("condition/{index}"));
        if !def.accepts_text() {
            actions.insert(plain.clone(), false);
            rows.push(serde_json::json!({"label": def.label, "icon": def.icon, "action": plain, "close": true}));
            buttons.push(MenuButton {
                label: def.label.clone(),
                tooltip: String::new(),
                action: plain,
            });
            continue;
        }
        let typed = action(&format!("condition_value/{index}"));
        actions.insert(plain.clone(), false);
        actions.insert(typed.clone(), true);
        free_text_actions.push(typed.clone());
        rows.push(serde_json::json!({
            "label": format!("{} ({})", def.label, def.defaults), "icon": def.icon,
            "free_text": true,
            "action": plain, "typed": typed, "close": true
        }));
        buttons.push(MenuButton {
            label: def.label.clone(),
            tooltip: format!("Default: {}", def.defaults),
            action: plain,
        });
        if has_offhand && Threshold::accepts_sample(id) {
            let sample = action(&format!("condition_sample/{index}"));
            let typed = action(&format!("condition_sample_value/{index}"));
            let label = format!("{} from offhand", def.label);
            actions.insert(sample.clone(), false);
            actions.insert(typed.clone(), true);
            free_text_actions.push(typed.clone());
            rows.push(serde_json::json!({
                "label": label, "icon": def.icon, "free_text": true,
                "action": sample, "typed": typed, "close": true
            }));
            buttons.push(MenuButton {
                label,
                tooltip: format!(
                    "Copy the offhand filter without consuming it. Default: {}",
                    def.defaults
                ),
                action: sample,
            });
        }
    }
    if let Some(stop) = data.current_stop() {
        let edit = action("stop_groups");
        let label = format!("Wait at destination {stop}");
        actions.insert(edit.clone(), true);
        free_text_actions.push(edit.clone());
        rows.push(serde_json::json!({
            "label": label, "icon": "create:schedule", "free_text": true,
            "action": edit, "typed": edit, "close": true
        }));
        buttons.push(MenuButton {
            label,
            tooltip: "Example: 1: powered & delay 5s. Use 1: - to clear stop 1.".into(),
            action: edit,
        });
        if let Some(entry) = data.stop_waits.iter().find(|entry| entry.stop == stop) {
            let clear = action("clear_stop_wait");
            let label = format!("Clear destination {stop} wait");
            actions.insert(clear.clone(), false);
            rows.push(serde_json::json!({"label":label,"action":clear,"close":true}));
            buttons.push(MenuButton {
                label,
                tooltip: entry.condition.text(),
                action: clear,
            });
        }
    }
    if data.station_filter.is_some() && data.following_filters.len() + 1 < MAX_DESTINATIONS {
        let key = action("append_filter");
        actions.insert(key.clone(), true);
        free_text_actions.push(key.clone());
        rows.push(serde_json::json!({
            "label":"Add named destination", "icon":"create:track_station", "free_text":true,
            "action":key, "typed":key, "close":true
        }));
        buttons.push(MenuButton {
            label: "Add named destination".into(),
            action: key,
            tooltip: "Enter another station name or Catnip glob".into(),
        });
    }
    if data.station_filter.is_some() {
        for (op, label, hint) in [
            (
                "edit_filter",
                "Edit named destination",
                "Enter a stop and name (2: Depot *)",
            ),
            (
                "remove_filter",
                "Remove named destination",
                "Enter its one-based stop number",
            ),
        ] {
            let key = action(op);
            actions.insert(key.clone(), true);
            free_text_actions.push(key.clone());
            rows.push(serde_json::json!({
                "label":label, "icon":"create:track_station", "free_text":true,
                "action":key, "typed":key, "close":true
            }));
            buttons.push(MenuButton {
                label: label.into(),
                action: key,
                tooltip: hint.into(),
            });
        }
    }
    if (data.station.is_some() || data.station_filter.is_some()) && !data.append {
        let mode = match data.cycle_choice {
            Some(true) => "Repeat authored stops",
            Some(false) => "Run once",
            None => "Automatic (existing schedules)",
        };
        for (op, label) in [
            ("repeat", "Repeat authored stops"),
            ("one_shot", "Run itinerary once"),
        ] {
            let key = action(op);
            actions.insert(key.clone(), false);
            rows.push(serde_json::json!({
                "label": format!("{label} (current: {mode})"), "icon":"create:schedule",
                "action": key, "close": true
            }));
            buttons.push(MenuButton {
                label: label.into(),
                tooltip: format!("Current: {mode}"),
                action: key,
            });
        }
    }
    if let Some(progress) = data.progress().filter(|progress| *progress > 0) {
        let key = action("reset_progress");
        let label = format!(
            "Reset schedule progress (stop {})",
            progress.saturating_add(1)
        );
        actions.insert(key.clone(), false);
        rows.push(serde_json::json!({
            "label":label, "icon":"create:schedule", "action":key, "close":true
        }));
        buttons.push(MenuButton {
            label,
            action: key,
            tooltip: "Start again from the first authored destination".into(),
        });
    }
    if data.current_stop().is_some() && !data.stop_waits.is_empty() {
        let key = action("stop_sample");
        let label = "Set destination cargo filter";
        actions.insert(key.clone(), true);
        free_text_actions.push(key.clone());
        rows.push(serde_json::json!({
            "label": label, "icon": "create:filter", "free_text": true,
            "action": key, "typed": key, "close": true
        }));
        buttons.push(MenuButton {
            label: label.into(),
            tooltip: "Copy offhand to stop:alternative:condition (1:1:1). Add ' clear' to remove the sample.".into(),
            action: key,
        });
    }
    for (op, label, hint) in [
        ("groups", "Wait groups", "powered & delay 5s | delay 1min"),
        (
            "rename",
            INSTRUCTION_RENAME.1,
            "Title for this leg, blank to reset",
        ),
        (
            "throttle",
            INSTRUCTION_THROTTLE.1,
            "5 to 100% in steps of 5",
        ),
    ] {
        if op != "groups" && data.instruction_stop(op).is_none() {
            continue;
        }
        let key = action(op);
        actions.insert(key.clone(), true);
        free_text_actions.push(key.clone());
        rows.push(serde_json::json!({
            "label":format!("{label} ({hint})"), "icon":"create:schedule", "free_text":true,
            "action":key, "typed":key, "close":true
        }));
        buttons.push(MenuButton {
            label: label.into(),
            tooltip: hint.into(),
            action: key,
        });
    }
    show_redstone(
        data,
        action,
        &mut rows,
        &mut buttons,
        &mut actions,
        &mut free_text_actions,
    );
    if let Some(stop) = data
        .current_stop()
        .filter(|_| super::schedule_instructions::waypoint_enabled())
    {
        for (op, label) in [
            (
                "waypoint_mark",
                super::schedule_instructions::WAYPOINT_LABEL,
            ),
            ("waypoint_clear", "Restore ordinary station destination"),
        ] {
            let key = action(op);
            actions.insert(key.clone(), true);
            free_text_actions.push(key.clone());
            rows.push(serde_json::json!({
                "label":format!("{label} (stop {stop}{})", if Instruction::waypoint(&data.instructions, stop) { ", waypoint" } else { "" }),
                "icon":"create:track_station","free_text":true,
                "action":key,"typed":key,"close":true
            }));
            buttons.push(MenuButton {
                label: label.into(),
                tooltip: "Enter a one-based destination, or leave blank for the last".into(),
                action: key,
            });
        }
    }
    let conditions = !definitions.is_empty() || data.condition.is_some();
    if conditions {
        // Conditions are the first visible choices; ordinary mail actions remain available.
        rows.rotate_left(4);
    }
    let title = if conditions {
        "Train Schedule"
    } else {
        "Mail Schedule"
    };
    let screen = if conditions {
        "create:schedule_config"
    } else {
        "create:logistics_config"
    };
    let state = serde_json::json!({"title":title,"current":current,"rows":rows,"keyboard_rows":conditions,
        "hint":"Up/Down: select   Enter: apply"});
    buttons.push(MenuButton {
        label: String::new(),
        action: "moddedmc:pack_screen".into(),
        tooltip: serde_json::json!({"id":screen,"state":state,"actions":actions,"free_text_actions":free_text_actions}).to_string(),
    });
    player.show_menu(&Menu {
        title: title.into(),
        body: format!("{current}. Enter optional settings, or leave blank for defaults."),
        buttons,
    });
}

fn edit_redstone(
    player: &Player<'_>,
    data: &mut ItemData,
    session: &Session,
    last: usize,
    op: &str,
    text: &str,
) -> bool {
    if !super::schedule_instructions::redstone_enabled() || text.len() > 32 {
        return false;
    }
    let text = text.trim();
    if op == "redstone_power" {
        let (stop, power) = match text.split_once(':') {
            Some((stop, power)) => {
                let Ok(stop) = stop.trim().parse::<usize>() else {
                    return false;
                };
                (stop, power)
            }
            None => (last, text),
        };
        return (1..=last).contains(&stop)
            && Instruction::edit_power(&mut data.instructions, stop, power);
    }
    if op == "redstone_remove" {
        return text.parse::<usize>().ok().is_some_and(|stop| {
            (1..=last).contains(&stop) && Instruction::remove_signal(&mut data.instructions, stop)
        });
    }
    let (address, clear) = text
        .strip_suffix(" clear")
        .map_or((text, false), |a| (a, true));
    let Some((stop, slot)) = address.split_once(':') else {
        return false;
    };
    let (Ok(stop), Ok(slot)) = (stop.trim().parse::<usize>(), slot.trim().parse::<u8>()) else {
        return false;
    };
    if !(1..=last).contains(&stop) || !(1..=2).contains(&slot) {
        return false;
    }
    let sample = if clear {
        None
    } else if session.offhand.is_some() && offhand_sample(player) == session.offhand {
        session.offhand.clone()
    } else {
        return false;
    };
    Instruction::edit_frequency(&mut data.instructions, stop, slot == 1, sample)
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some(action) = action.strip_prefix(PREFIX) else {
        return;
    };
    let mut parts = action.splitn(3, '/');
    let (Some(nonce), Some(op)) = (
        parts.next().and_then(|part| part.parse::<i64>().ok()),
        parts.next(),
    ) else {
        return;
    };
    let text = parts.next();
    let program = match (op, text) {
        ("retrieve", None) => Some(Program {
            retrieve: Some(String::new()),
            deliver: false,
        }),
        ("deliver", None) => Some(Program {
            retrieve: None,
            deliver: true,
        }),
        ("both", None) => Some(Program {
            retrieve: Some(String::new()),
            deliver: true,
        }),
        ("retrieve_filter" | "both_filter", Some(filter)) if valid_filter(filter) => {
            Some(Program {
                retrieve: Some(filter.into()),
                deliver: op == "both_filter",
            })
        }
        (
            "condition"
            | "condition_value"
            | "condition_sample"
            | "condition_sample_value"
            | "groups"
            | "stop_groups"
            | "stop_sample"
            | "station_filter"
            | "append_filter"
            | "edit_filter"
            | "remove_filter"
            | "redstone_sample"
            | "redstone_remove",
            Some(_),
        )
        | (
            "clear_condition" | "clear_stop_wait" | "append" | "repeat" | "one_shot"
            | "reset_progress",
            None,
        )
        | ("rename" | "throttle" | "redstone_power" | "waypoint_mark" | "waypoint_clear", _) => {
            None
        }
        _ => return,
    };
    let session = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if sessions.get(player.name()).is_none_or(|session| {
            session.nonce != nonce || session.expires <= moddedmc_api::tick_count()
        }) {
            return;
        }
        sessions.remove(player.name()).expect("checked session")
    };
    let Some(mut data) = ItemData::decode(&session.expected) else {
        return;
    };
    let message = if let Some(program) = program {
        data.program = Some(program);
        data.station_filter = None;
        data.station = None;
        data.following.clear();
        data.following_filters.clear();
        data.cycle_choice = None;
        data.saved_progress = None;
        data.instructions.clear();
        data.stop_waits.clear();
        data.append = false;
        "Mail schedule saved"
    } else if op == "append_filter" {
        let Some(filter) = text.filter(|filter| valid_station_filter(filter)) else {
            player.action_bar("Invalid station name pattern");
            return;
        };
        if data.station_filter.is_none() || data.following_filters.len() + 1 >= MAX_DESTINATIONS {
            player.action_bar(
                "Select a named destination first, or remove a stop from the full schedule",
            );
            return;
        }
        data.following_filters.push(filter.to_owned());
        if data.cycle_choice.is_none() {
            data.cycle_choice = Some(true);
        }
        "Named destination added"
    } else if op == "edit_filter" {
        let Some((index, filter)) = text
            .and_then(|value| value.split_once(':'))
            .and_then(|(index, filter)| Some((index.trim().parse::<usize>().ok()?, filter.trim())))
            .filter(|(index, filter)| *index > 0 && valid_station_filter(filter))
        else {
            player.action_bar("Enter a stop number and valid station name pattern");
            return;
        };
        let target = if index == 1 {
            data.station_filter.as_mut()
        } else {
            data.following_filters.get_mut(index - 2)
        };
        let Some(target) = target else {
            player.action_bar("Choose a named destination on this schedule");
            return;
        };
        *target = filter.to_owned();
        "Named destination updated"
    } else if op == "remove_filter" {
        let Some(index) = text
            .and_then(|value| value.trim().parse::<usize>().ok())
            .filter(|index| (1..=data.following_filters.len() + 1).contains(index))
            .filter(|_| data.station_filter.is_some())
        else {
            player.action_bar("Choose a named destination on this schedule");
            return;
        };
        if index == 1 {
            data.station_filter =
                (!data.following_filters.is_empty()).then(|| data.following_filters.remove(0));
        } else {
            data.following_filters.remove(index - 2);
        }
        Instruction::remove_stop(&mut data.instructions, index);
        data.stop_waits.retain(|entry| entry.stop != index);
        for entry in &mut data.stop_waits {
            if entry.stop > index {
                entry.stop -= 1;
            }
        }
        if let Some(progress) = &mut data.saved_progress
            && index <= *progress
        {
            *progress -= 1;
        }
        if data.station_filter.is_none() {
            data.cycle_choice = None;
            data.saved_progress = None;
        } else {
            data.saved_progress = data.progress();
        }
        "Named destination removed"
    } else if op == "station_filter" {
        let Some(filter) = text.filter(|filter| valid_station_filter(filter)) else {
            player.action_bar("Invalid station name pattern");
            return;
        };
        if data.station_filter.replace(filter.to_owned()).is_none() {
            data.stop_waits.clear();
            data.instructions.clear();
            data.saved_progress = None;
        }
        data.program = None;
        data.station = None;
        data.following.clear();
        data.append = false;
        "Destination name saved"
    } else if matches!(op, "waypoint_mark" | "waypoint_clear") {
        let Some(last) = data.current_stop() else {
            player.action_bar("Finish selecting the destination first");
            return;
        };
        let value = text.unwrap_or_default().trim();
        let stop = if value.is_empty() {
            Some(last)
        } else {
            value
                .parse::<usize>()
                .ok()
                .filter(|stop| (1..=last).contains(stop))
        };
        let Some(stop) = stop else {
            player.action_bar("Choose a destination on this schedule");
            return;
        };
        if !Instruction::set_waypoint(&mut data.instructions, stop, op == "waypoint_mark") {
            player.action_bar("Waypoint instruction unavailable");
            return;
        }
        if op == "waypoint_mark" {
            data.stop_waits.retain(|entry| entry.stop != stop);
            "Waypoint saved"
        } else {
            "Ordinary destination restored"
        }
    } else if matches!(op, "redstone_power" | "redstone_sample" | "redstone_remove") {
        let Some(last) = data.current_stop() else {
            player.action_bar("Finish selecting the destination first");
            return;
        };
        if !edit_redstone(
            player,
            &mut data,
            &session,
            last,
            op,
            text.unwrap_or_default(),
        ) {
            player.action_bar("Invalid Redstone Link instruction or offhand sample");
            return;
        }
        "Redstone Link instruction saved"
    } else if matches!(op, "rename" | "throttle") {
        if !data.edit_instruction(op, text.unwrap_or_default()) {
            player.action_bar("Invalid schedule instruction");
            return;
        }
        "Schedule instruction saved"
    } else if op == "reset_progress" {
        if data.progress().is_none_or(|progress| progress == 0) {
            player.action_bar("Schedule is already at the first destination");
            return;
        }
        data.saved_progress = Some(0);
        "Schedule progress reset"
    } else if matches!(op, "repeat" | "one_shot") {
        if (data.station.is_none() && data.station_filter.is_none()) || data.append {
            player.action_bar("Finish selecting the destination first");
            return;
        }
        data.cycle_choice = Some(op == "repeat");
        if op == "repeat" {
            "Schedule will repeat authored stops"
        } else {
            "Schedule will run once"
        }
    } else if op == "append" {
        if data.following.len() + 1 >= MAX_DESTINATIONS {
            player.action_bar("Train Schedule is full");
            return;
        }
        data.program = None;
        data.append = true;
        if data.station_filter.take().is_some() {
            data.following_filters.clear();
            data.instructions.clear();
            data.cycle_choice = None;
            data.saved_progress = None;
            data.stop_waits.clear();
        }
        "Use the schedule on a station to add a destination"
    } else if op == "stop_sample" {
        let Some(([stop, column, row], clear)) = text.and_then(ItemData::sample_address) else {
            player.action_bar("Enter a stop, alternative and condition (for example 1:1:1)");
            return;
        };
        if data.current_stop().is_none() {
            player.action_bar("Finish selecting the destination first");
            return;
        }
        let sample = if clear {
            None
        } else if session.offhand.is_some() && offhand_sample(player) == session.offhand {
            session.offhand
        } else {
            player.action_bar("The offhand filter changed or is not available");
            return;
        };
        let Some(entry) = data
            .stop_waits
            .iter_mut()
            .find(|entry| entry.stop == stop + 1)
        else {
            player.action_bar("This destination has no editable wait group");
            return;
        };
        if !entry.condition.edit_cargo_sample(column, row, sample) || !data.stop_waits_shape_valid()
        {
            player.action_bar("Choose a cargo condition and a valid filter");
            return;
        }
        if clear {
            "Destination cargo filter cleared"
        } else {
            "Destination cargo filter saved"
        }
    } else if matches!(op, "stop_groups" | "clear_stop_wait") {
        let (stop, next) = if op == "stop_groups" {
            let Some((stop, expression)) = text.and_then(|text| data.stop_wait_input(text)) else {
                player.action_bar("Choose a destination on this schedule");
                return;
            };
            let condition = if expression == "-" {
                None
            } else {
                let Some(condition) = Waits::parse(expression) else {
                    player.action_bar("Invalid destination wait group");
                    return;
                };
                Some(StopWait { stop, condition })
            };
            (stop, condition)
        } else {
            let Some(stop) = data.current_stop() else {
                return;
            };
            (stop, None)
        };
        data.stop_waits.retain(|entry| entry.stop != stop);
        if let Some(next) = next {
            if Instruction::waypoint(&data.instructions, stop) {
                player.action_bar("Waypoints do not support wait conditions");
                return;
            }
            data.stop_waits.push(next);
            data.stop_waits.sort_unstable_by_key(|entry| entry.stop);
            "Destination wait saved"
        } else {
            "Destination wait cleared"
        }
    } else if op == "clear_condition" {
        data.condition = None;
        "Schedule condition cleared"
    } else if op == "groups" {
        let Some(waits) = text.and_then(Waits::parse) else {
            player.action_bar("Invalid schedule wait group");
            return;
        };
        data.condition = Some(waits);
        "Schedule wait group saved"
    } else {
        let Some(text) = text else {
            return;
        };
        let (index, value) = if matches!(op, "condition_value" | "condition_sample_value") {
            let Some((index, value)) = text.split_once('/') else {
                return;
            };
            (index, Some(value))
        } else {
            (text, None)
        };
        let Some(index) = index.parse::<usize>().ok() else {
            return;
        };
        let Some((id, def)) = schedule_conditions::definitions().into_iter().nth(index) else {
            return;
        };
        let sample = if matches!(op, "condition_sample" | "condition_sample_value") {
            if !Threshold::accepts_sample(&id)
                || session.offhand.is_none()
                || offhand_sample(player) != session.offhand
            {
                player.action_bar("The offhand filter changed or is not available");
                return;
            }
            session.offhand
        } else {
            None
        };
        let settings = Settings {
            id,
            value: value
                .filter(|value| !value.trim().is_empty() || sample.is_none())
                .unwrap_or(&def.defaults)
                .into(),
            sample,
        };
        if !settings.valid() {
            player.action_bar("Invalid schedule condition settings");
            return;
        }
        data.condition = Some(Waits::Single(settings));
        "Schedule condition saved"
    };
    if !data.stop_waits_shape_valid()
        || !Instruction::check(
            &data.instructions,
            data.following.len()
                + data.following_filters.len()
                + usize::from(data.station.is_some() || data.station_filter.is_some()),
        )
    {
        player.action_bar("The total saved schedule filter data is invalid or too large");
        return;
    }
    data.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let changed = fastnbt::to_bytes(&data).ok().is_some_and(|next| {
        STACKS.get().is_some_and(|stacks| {
            stacks.replace(player, super::schedule::ID, &session.expected, &next)
        })
    });
    player.action_bar(if changed {
        message
    } else {
        "Train Schedule changed or is no longer accessible"
    });
}

#[cfg(test)]
mod name_destination_tests {
    use super::{ItemData, valid_station_filter};

    #[test]
    fn name_filter_is_preserved_on_reclaim_and_exclusive_with_other_programs() {
        let bytes = ItemData::reclaimed(
            None,
            &[],
            Some(("Ore *".into(), Vec::new())),
            &[],
            None,
            &[],
            (None, None),
        )
        .unwrap();
        let mut data = ItemData::decode(&bytes).unwrap();
        assert_eq!(data.station_filter.as_deref(), Some("Ore *"));
        data.append = true;
        assert!(ItemData::decode(&fastnbt::to_bytes(&data).unwrap()).is_none());
        assert!(!valid_station_filter(""));
        assert!(!valid_station_filter("****"));
        assert!(!valid_station_filter("Ore\nWest"));
        assert!(crate::logistics_address::wildcard("Ore *", "Ore West"));
        assert!(!crate::logistics_address::wildcard("Ore *", "Central"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_filter_addresses_are_bounded_and_one_based() {
        assert_eq!(ItemData::sample_address("2:1:3"), Some(([1, 0, 2], false)));
        assert_eq!(
            ItemData::sample_address("2:1:3 clear"),
            Some(([1, 0, 2], true))
        );
        for invalid in [
            "0:1:1",
            "1:1:0",
            "1:2",
            "1:2:3:4",
            "1:+2:3",
            "99999999999999999999999:1:1",
        ] {
            assert!(ItemData::sample_address(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn destination_wait_input_can_target_earlier_stops_without_redirecting_invalid_indices() {
        let station = |x| Selection {
            dimension: "minecraft:overworld".into(),
            target: [x, 70, 0],
            front: true,
            curve: None,
        };
        let mut data = ItemData {
            station: Some(station(20)),
            following: vec![station(30)],
            ..ItemData::default()
        };
        assert_eq!(data.stop_wait_input("powered"), Some((2, "powered")));
        assert_eq!(data.stop_wait_input("1: powered"), Some((1, "powered")));
        assert_eq!(data.stop_wait_input("1: -"), Some((1, "-")));
        assert_eq!(
            data.stop_wait_input("create:powered"),
            Some((2, "create:powered"))
        );
        assert!(data.stop_wait_input("0: powered").is_none());
        assert!(data.stop_wait_input("3: powered").is_none());
        assert!(data.stop_wait_input("1: ").is_none());
        data.append = true;
        assert!(data.stop_wait_input("1: powered").is_none());
    }

    #[test]
    fn named_title_editor_preserves_two_authored_legs_and_blank_reset() -> Result<(), String> {
        use super::super::schedule_instructions::Immediate;

        let mut data = ItemData {
            station_filter: Some("Ore *".into()),
            ..ItemData::default()
        };
        assert_eq!(data.instruction_stop("rename"), Some(1));
        assert_eq!(data.instruction_stop("throttle"), None);
        assert!(data.edit_instruction("rename", " Local Service "));
        assert!(!data.edit_instruction("throttle", "50%"));

        data.following_filters.push("Depot North".into());
        assert_eq!(data.instruction_stop("rename"), Some(2));
        assert!(data.edit_instruction("rename", "Express"));
        data.append = true;
        assert_eq!(data.instruction_stop("rename"), None);
        assert!(!data.edit_instruction("rename", "Ignored"));
        data.append = false;
        assert!(!data.edit_instruction("rename", "Invalid\nTitle"));
        assert!(!data.edit_instruction("rename", &"x".repeat(129)));

        let bytes = fastnbt::to_bytes(&data).map_err(|error| error.to_string())?;
        let mut restored = ItemData::decode(&bytes).ok_or("missing named schedule")?;
        assert!(restored.station.is_none());
        assert_eq!(restored.station_filter.as_deref(), Some("Ore *"));
        assert_eq!(restored.following_filters, vec!["Depot North".to_owned()]);
        assert_eq!(
            Instruction::upcoming_title(&restored.instructions, 1, ""),
            "Local Service"
        );
        assert_eq!(
            Instruction::upcoming_title(&restored.instructions, 2, "Local Service"),
            "Express"
        );
        let (mut title, mut throttle) = (String::new(), 1.0);
        for (stop, expected) in [(1, "Local Service"), (2, "Express")] {
            let mut cursor = 0;
            assert!(matches!(
                Instruction::run(
                    &restored.instructions,
                    stop,
                    &mut cursor,
                    &mut title,
                    &mut throttle,
                    |_, _| false,
                ),
                Immediate::Applied
            ));
            assert_eq!(cursor, 1);
            assert_eq!(title, expected);
        }
        assert_eq!(throttle, 1.0);
        assert!(restored.edit_instruction("rename", ""));
        let bytes = fastnbt::to_bytes(&restored).map_err(|error| error.to_string())?;
        let restored = ItemData::decode(&bytes).ok_or("missing reset title schedule")?;
        assert_eq!(
            Instruction::upcoming_title(&restored.instructions, 1, ""),
            "Local Service"
        );
        assert_eq!(
            Instruction::upcoming_title(&restored.instructions, 2, "Local Service"),
            ""
        );
        let mut cursor = 0;
        assert!(matches!(
            Instruction::run(
                &restored.instructions,
                2,
                &mut cursor,
                &mut title,
                &mut throttle,
                |_, _| false,
            ),
            Immediate::Applied
        ));
        assert!(title.is_empty());
        Ok(())
    }

    #[test]
    fn title_editor_keeps_physical_throttle_and_unselected_or_append_refusals() {
        let station = |x| Selection {
            dimension: "minecraft:overworld".into(),
            target: [x, 70, 0],
            front: true,
            curve: None,
        };
        for mut data in [
            ItemData::default(),
            ItemData {
                program: Some(Program {
                    retrieve: Some("Depot".into()),
                    deliver: false,
                }),
                ..ItemData::default()
            },
        ] {
            assert_eq!(data.instruction_stop("rename"), None);
            assert_eq!(data.instruction_stop("throttle"), None);
            assert!(!data.edit_instruction("rename", "Ignored"));
            assert!(!data.edit_instruction("throttle", "50%"));
            assert!(data.instructions.is_empty());
        }
        let mut data = ItemData {
            station: Some(station(20)),
            ..ItemData::default()
        };
        assert_eq!(data.instruction_stop("rename"), Some(1));
        assert!(data.edit_instruction("rename", "First"));
        data.append = true;
        assert!(!data.edit_instruction("rename", "Ignored"));
        assert!(!data.edit_instruction("throttle", "50%"));
        data.following.push(station(30));
        data.append = false;
        assert_eq!(data.instruction_stop("rename"), Some(2));
        assert_eq!(data.instruction_stop("throttle"), Some(2));
        assert!(data.edit_instruction("rename", "Second"));
        assert!(data.edit_instruction("throttle", "50%"));
        assert_eq!(
            Instruction::upcoming_title(&data.instructions, 1, ""),
            "First"
        );
        assert_eq!(
            Instruction::upcoming_title(&data.instructions, 2, ""),
            "Second"
        );
        let (mut title, mut throttle, mut cursor) = (String::new(), 1.0, 0);
        for _ in 0..2 {
            assert!(matches!(
                Instruction::run(
                    &data.instructions,
                    2,
                    &mut cursor,
                    &mut title,
                    &mut throttle,
                    |_, _| false,
                ),
                super::super::schedule_instructions::Immediate::Applied
            ));
        }
        assert_eq!(title, "Second");
        assert_eq!(throttle, 0.5);
    }
}
