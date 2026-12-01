//! Package retrieval/delivery instructions for the station scheduler.
//! The stock-client editor uses the shared text/dialog protocol; it does not
//! require the released modded client's schedule screen.
use super::targeting::Selection;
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
}

impl ItemData {
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        if let Ok(data) = fastnbt::from_bytes::<Self>(bytes) {
            if data.program.as_ref().is_none_or(Program::valid) {
                return Some(data);
            }
            return None;
        }
        fastnbt::from_bytes(bytes).ok().map(|station| Self {
            station: Some(station),
            ..Self::default()
        })
    }

    pub(super) fn for_program(program: Program) -> Option<Vec<u8>> {
        fastnbt::to_bytes(&Self {
            nonce: NONCE.fetch_add(1, Ordering::Relaxed),
            program: Some(program),
            station: None,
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
    for (label, op, typed) in [
        ("Retrieve packages", "retrieve", true),
        ("Deliver packages", "deliver", false),
        ("Retrieve then deliver", "both", true),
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
    let current = data.program.as_ref().map_or_else(
        || "Station schedule".to_owned(),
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
    let state = serde_json::json!({"title":"Mail Schedule","current":current,"rows":rows});
    buttons.push(MenuButton {
        label: String::new(),
        action: "moddedmc:pack_screen".into(),
        tooltip:
            serde_json::json!({"id":"create:logistics_config","state":state,"actions":actions})
                .to_string(),
    });
    player.show_menu(&Menu {
        title: "Mail Schedule".into(),
        body: format!("{current}. Optional retrieval address filter; blank matches all."),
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
        ("retrieve", None) => Program {
            retrieve: Some(String::new()),
            deliver: false,
        },
        ("deliver", None) => Program {
            retrieve: None,
            deliver: true,
        },
        ("both", None) => Program {
            retrieve: Some(String::new()),
            deliver: true,
        },
        ("retrieve_filter" | "both_filter", Some(filter)) if valid_filter(filter) => Program {
            retrieve: Some(filter.into()),
            deliver: op == "both_filter",
        },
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
    let changed = ItemData::for_program(program).is_some_and(|next| {
        STACKS.get().is_some_and(|stacks| {
            stacks.replace(player, super::schedule::ID, &session.expected, &next)
        })
    });
    player.action_bar(if changed {
        "Mail schedule saved"
    } else {
        "Train Schedule changed or is no longer accessible"
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_program_roundtrips_and_validates_filter() {
        let program = Program {
            retrieve: Some("Depot-*".into()),
            deliver: true,
        };
        let bytes = ItemData::for_program(program.clone()).unwrap();
        assert_eq!(ItemData::decode(&bytes).unwrap().program, Some(program));
        let invalid = Program {
            retrieve: Some("****".into()),
            deliver: false,
        };
        assert!(ItemData::decode(&ItemData::for_program(invalid).unwrap()).is_none());
        let station = Selection {
            dimension: "minecraft:overworld".into(),
            target: [1, 2, 3],
            front: true,
            curve: None,
        };
        assert_eq!(
            ItemData::decode(&fastnbt::to_bytes(&station).unwrap())
                .unwrap()
                .station,
            Some(station)
        );
    }
}
