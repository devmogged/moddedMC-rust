//! Train names follow Create 6.0.10 Train, TrainEditPacket and StationScreen.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::{Menu, MenuButton, Player, Pos, content::World};

use super::station;

const PREFIX: &str = "create:train_name/";
const MAX_NAME: usize = 35;
const UNNAMED: &str = "Unnamed Train";
static NONCE: AtomicU64 = AtomicU64::new(1);
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);

#[derive(Clone)]
struct Session {
    nonce: u64,
    actor: i32,
    expires: u64,
    dimension: String,
    position: Pos,
    incarnation: u64,
    train: i32,
    name: String,
}

pub(super) fn default_component() -> String {
    r#"{"translate":"create.train.unnamed"}"#.into()
}

pub(super) fn literal_component(name: &str) -> String {
    serde_json::json!({"text": name}).to_string()
}

pub(super) fn display_name(component: &str) -> String {
    serde_json::from_str::<serde_json::Value>(component)
        .ok()
        .and_then(|component| component.get("text")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| UNNAMED.into())
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.encode_utf16().count() <= MAX_NAME
        && !name.chars().any(char::is_control)
}

pub(crate) fn button(
    player: &Player<'_>,
    world: World<'_>,
    position: Pos,
    actor: i32,
    incarnation: u64,
    doors: &[MenuButton],
) -> Option<[MenuButton; 2]> {
    let (train, name) = station::train_name_at(world, position)?;
    let now = moddedmc_api::tick_count();
    let nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    sessions.retain(|_, session| session.expires > now);
    let session = Session {
        nonce,
        actor,
        expires: now.saturating_add(1200),
        dimension: world.dimension_id()?.into(),
        position,
        incarnation,
        train,
        name,
    };
    let screen = screen_button(&session, doors);
    sessions.insert(player.name().into(), session);
    Some([
        MenuButton {
            label: "Rename train".into(),
            tooltip: "Edit the present train's name".into(),
            action: format!("{PREFIX}{nonce}/open"),
        },
        screen,
    ])
}

fn screen_button(session: &Session, doors: &[MenuButton]) -> MenuButton {
    let open = format!("{PREFIX}{}/open", session.nonce);
    let save = format!("{PREFIX}{}/set", session.nonce);
    let current = display_name(&session.name);
    let mut actions = serde_json::Map::new();
    actions.insert(open.clone(), false.into());
    actions.insert(save.clone(), true.into());
    let mut rows = vec![serde_json::json!({
        "label":"Save train name","action":open,"typed":save,"free_text":true,"close":true
    })];
    for door in doors {
        actions.insert(door.action.clone(), false.into());
        rows.push(serde_json::json!({
            "label":format!("Doors: {}", door.label),"action":door.action,"close":true
        }));
    }
    MenuButton {
        label: String::new(),
        action: "moddedmc:pack_screen".into(),
        tooltip: serde_json::json!({
            "id": "create:train_name_config",
            "state": {
                "title": "Train Name",
                "current": current,
                "hint": "Enter: apply selected row",
                "keyboard_rows": true,
                "rows": rows
            },
            "actions": actions,
            "free_text_actions": [save]
        })
        .to_string(),
    }
}

fn show(player: &Player<'_>, session: &Session) {
    player.show_menu(&Menu {
        title: "Train Name".into(),
        body: format!("Current train: {}", display_name(&session.name)),
        buttons: vec![screen_button(session, &[])],
    });
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, operation)) = action
        .strip_prefix(PREFIX)
        .and_then(|action| action.split_once('/'))
        .and_then(|(nonce, operation)| Some((nonce.parse::<u64>().ok()?, operation)))
    else {
        return;
    };
    let name = operation.strip_prefix("set/");
    if operation != "open" && name.is_none_or(|name| !valid_name(name)) {
        return;
    }
    let session = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(session) = sessions.get(player.name()) else {
            return;
        };
        if session.nonce != nonce || session.expires <= moddedmc_api::tick_count() {
            return;
        }
        if name.is_some() {
            sessions.remove(player.name()).expect("checked session")
        } else {
            session.clone()
        }
    };
    let accepted = player
        .with_entity_context(|world, entity| {
            let position = session.position;
            let at = player.position();
            let distance = [
                at.x - f64::from(position.x) - 0.5,
                at.y + 1.62 - f64::from(position.y) - 0.5,
                at.z - f64::from(position.z) - 0.5,
            ];
            if entity.id() != session.actor
                || !entity.may_build()
                || world.dimension_id() != Some(session.dimension.as_str())
                || distance.into_iter().map(|n| n * n).sum::<f64>() > 36.0
                || world
                    .entity_snapshot(position)
                    .is_none_or(|data| data.incarnation != session.incarnation)
                || station::train_name_at(world, position)
                    != Some((session.train, session.name.clone()))
            {
                return false;
            }
            if let Some(name) = name {
                station::rename_train(world, position, session.train, &session.name, name)
            } else {
                show(player, &session);
                true
            }
        })
        .unwrap_or(false);
    if name.is_some() {
        player.action_bar(if accepted {
            "Train name saved"
        } else {
            "The train changed or is no longer accessible"
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_name_component_and_utf16_limit() {
        assert_eq!(display_name(&default_component()), "Unnamed Train");
        assert_eq!(
            display_name(&literal_component("Express / 北")),
            "Express / 北"
        );
        assert!(valid_name(&"a".repeat(35)));
        assert!(!valid_name(&"a".repeat(36)));
        assert!(valid_name(&"🚂".repeat(17)));
        assert!(!valid_name(&"🚂".repeat(18)));
        assert!(!valid_name("  "));
        assert!(!valid_name("a\nb"));
    }
}
