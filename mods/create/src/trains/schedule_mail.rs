//! Package retrieval/delivery instructions for the station scheduler.
//! The stock-client editor uses the shared text/dialog protocol; it does not
//! require the released modded client's schedule screen.
use super::{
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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct ItemData {
    nonce: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) program: Option<Program>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) station: Option<Selection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) following: Vec<Selection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) instructions: Vec<Instruction>,
    #[serde(default)]
    pub(super) append: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) condition: Option<Waits<Settings>>,
}

impl ItemData {
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        if let Ok(data) = fastnbt::from_bytes::<Self>(bytes) {
            if data.program.as_ref().is_none_or(Program::valid)
                && data.following.len() < MAX_DESTINATIONS
                && Instruction::check(
                    &data.instructions,
                    data.following.len() + usize::from(data.station.is_some()),
                )
                && (data.following.is_empty() || data.station.is_some())
                && (data.program.is_none() || (data.station.is_none() && !data.append))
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
            self.instructions.clear();
        }
        self.append = false;
        self.program = None;
        true
    }

    pub(super) fn reclaimed(
        program: Option<Program>,
        destinations: &[Selection],
        instructions: &[Instruction],
        condition: Option<Waits<Settings>>,
    ) -> Option<Vec<u8>> {
        if program.is_none()
            && instructions.is_empty()
            && condition.is_none()
            && let [station] = destinations
        {
            return fastnbt::to_bytes(station).ok();
        }
        fastnbt::to_bytes(&Self {
            nonce: NONCE.fetch_add(1, Ordering::Relaxed),
            program,
            station: destinations.first().cloned(),
            following: destinations.get(1..).unwrap_or_default().to_vec(),
            append: false,
            instructions: instructions.to_vec(),
            condition,
        })
        .ok()
    }
}

struct Session {
    nonce: i64,
    expires: u64,
    expected: Vec<u8>,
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
    let mut data = context
        .stack
        .data()
        .as_deref()
        .and_then(ItemData::decode)
        .unwrap_or_default();
    data.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let Ok(expected) = fastnbt::to_bytes(&data) else {
        return ItemUseResult::Handled;
    };
    if !context.stack.set_data(&expected) {
        return ItemUseResult::Handled;
    }
    let now = moddedmc_api::tick_count();
    let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    sessions.retain(|_, session| session.expires > now);
    sessions.insert(
        player.name().into(),
        Session {
            nonce: data.nonce,
            expires: now.saturating_add(1200),
            expected,
        },
    );
    drop(sessions);
    show(&player, &data);
    ItemUseResult::Handled
}

fn show(player: &Player<'_>, data: &ItemData) {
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
                    format!("{label}: {}", step.value)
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
    for (index, (_, def)) in definitions.iter().enumerate() {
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
        if op != "groups" && (data.station.is_none() || data.append) {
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
        ("condition" | "condition_value" | "groups", Some(_))
        | ("clear_condition" | "append", None)
        | ("rename" | "throttle", _) => None,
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
        data.station = None;
        data.following.clear();
        data.instructions.clear();
        data.append = false;
        "Mail schedule saved"
    } else if matches!(op, "rename" | "throttle") {
        if data.station.is_none()
            || data.append
            || !Instruction::edit(
                &mut data.instructions,
                data.following.len() + 1,
                op,
                text.unwrap_or_default(),
            )
        {
            player.action_bar("Invalid schedule instruction");
            return;
        }
        "Schedule instruction saved"
    } else if op == "append" {
        if data.following.len() + 1 >= MAX_DESTINATIONS {
            player.action_bar("Train Schedule is full");
            return;
        }
        data.program = None;
        data.append = true;
        "Use the schedule on a station to add a destination"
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
        let (index, value) = if op == "condition_value" {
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
        let settings = Settings {
            id,
            value: value.unwrap_or(&def.defaults).into(),
        };
        if !settings.valid() {
            player.action_bar("Invalid schedule condition settings");
            return;
        }
        data.condition = Some(Waits::Single(settings));
        "Schedule condition saved"
    };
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
