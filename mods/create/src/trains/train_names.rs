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
    train: Option<(i32, String)>,
    station_name: String,
    assembling: bool,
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
) -> Option<Vec<MenuButton>> {
    let station_name = station::name_at(world, position)?;
    let train = station::train_name_at(world, position);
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
        station_name,
        assembling: station::assembly_mode(world, position)?,
    };
    let mut buttons = vec![MenuButton {
        label: "Rename station".into(),
        tooltip: "Edit this station's destination name".into(),
        action: format!("{PREFIX}{nonce}/open_station"),
    }];
    for edit in session.edits() {
        buttons.push(MenuButton {
            label: edit.label(session.train.is_some()).into(),
            tooltip: String::new(),
            action: format!("{PREFIX}{nonce}/{}", edit.key()),
        });
    }
    if session.train.is_some() {
        buttons.push(MenuButton {
            label: "Rename train".into(),
            tooltip: "Edit the present train's name".into(),
            action: format!("{PREFIX}{nonce}/open"),
        });
        buttons.push(screen_button(&session, doors, false));
    }
    sessions.insert(player.name().into(), session);
    Some(buttons)
}

impl Session {
    fn edits(&self) -> &'static [station::AssemblyEdit] {
        use station::AssemblyEdit::{Enter, Finish, Leave};
        if self.assembling {
            if self.train.is_some() {
                &[Leave]
            } else {
                &[Finish, Leave]
            }
        } else {
            &[Enter]
        }
    }
}

fn screen_button(session: &Session, doors: &[MenuButton], station: bool) -> MenuButton {
    let (title, label, current, open, save) = if station {
        (
            "Station Name",
            "Save station name",
            session.station_name.clone(),
            format!("{PREFIX}{}/open_station", session.nonce),
            format!("{PREFIX}{}/set_station", session.nonce),
        )
    } else {
        (
            "Train Name",
            "Save train name",
            session
                .train
                .as_ref()
                .map_or_else(|| UNNAMED.into(), |(_, name)| display_name(name)),
            format!("{PREFIX}{}/open", session.nonce),
            format!("{PREFIX}{}/set", session.nonce),
        )
    };
    let mut actions = serde_json::Map::new();
    actions.insert(open.clone(), false.into());
    actions.insert(save.clone(), true.into());
    let mut rows = vec![serde_json::json!({
        "label":label,"action":open,"typed":save,"free_text":true,"close":true
    })];
    if !doors.is_empty() {
        for edit in session.edits() {
            let action = format!("{PREFIX}{}/{}", session.nonce, edit.key());
            actions.insert(action.clone(), false.into());
            rows.push(serde_json::json!({"label":edit.label(session.train.is_some()),"action":action,"close":true}));
        }
    }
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
                "title": title,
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

fn show(player: &Player<'_>, session: &Session, station: bool) {
    let (title, body) = if station {
        (
            "Station Name",
            format!("Current station: {}", session.station_name),
        )
    } else {
        let Some((_, name)) = &session.train else {
            return;
        };
        (
            "Train Name",
            format!("Current train: {}", display_name(name)),
        )
    };
    let mut buttons = vec![screen_button(session, &[], station)];
    if station {
        buttons.push(MenuButton {
            label: "Save station name".into(),
            tooltip: "Enter a name to save".into(),
            action: format!("{PREFIX}{}/set_station", session.nonce),
        });
    }
    player.show_menu(&Menu {
        title: title.into(),
        body,
        buttons,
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
    let for_station = operation == "open_station" || operation.starts_with("set_station/");
    let name = operation.strip_prefix(if for_station { "set_station/" } else { "set/" });
    let edit = [
        station::AssemblyEdit::Enter,
        station::AssemblyEdit::Finish,
        station::AssemblyEdit::Leave,
    ]
    .into_iter()
    .find(|e| operation == e.key());
    if edit.is_none()
        && !matches!(operation, "open" | "open_station")
        && name.is_none_or(|name| !valid_name(name))
    {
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
        if edit.is_some_and(|op| !session.edits().contains(&op)) {
            return;
        }
        if name.is_some() || edit.is_some() {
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
            {
                return false;
            }
            if let Some(edit) = edit {
                match station::edit_assembly(
                    world,
                    position,
                    entity,
                    edit,
                    session.train.as_ref().map(|(id, _)| *id),
                ) {
                    // Consume acknowledges a queued gesture, not a finished assembly.
                    Ok(moddedmc_api::interaction::BlockUseResult::Success
                        | moddedmc_api::interaction::BlockUseResult::Consume) => return true,
                    Ok(_) => return false,
                    Err(reason) => {
                        player.action_bar(reason);
                        return false;
                    }
                }
            }
            if for_station {
                if station::name_at(world, position).as_deref()
                    != Some(session.station_name.as_str())
                {
                    return false;
                }
                if let Some(name) = name {
                    station::rename_station(world, position, &session.station_name, name)
                } else {
                    show(player, &session, true);
                    true
                }
            } else {
                let Some((id, expected)) = &session.train else {
                    return false;
                };
                if station::train_name_at(world, position) != Some((*id, expected.clone())) {
                    return false;
                }
                if let Some(name) = name {
                    station::rename_train(world, position, *id, expected, name)
                } else {
                    show(player, &session, false);
                    true
                }
            }
        })
        .unwrap_or(false);
    if name.is_some() {
        player.action_bar(if for_station {
            if accepted {
                "Station name saved"
            } else {
                "The station changed or is no longer accessible"
            }
        } else if accepted {
            "Train name saved"
        } else {
            "The train changed or is no longer accessible"
        });
    }
}
