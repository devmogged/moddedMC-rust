//! Standalone pack screens reuse the menu callback ABI without inventory slots.
use crate::{HOST, lock};
use pumpkin_core::{
    entity::player::{JavaPlayer, Player},
    plugin::{
        BoxFuture, EventPriority, EventRwHandler,
        player::{player_custom_payload::PlayerCustomPayloadEvent, player_leave::PlayerLeaveEvent},
    },
    server::Server,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

const CHANNEL: &str = "moddedmc:pack_screen";
pub const MARKER: &str = "moddedmc:pack_screen";
const VERSION: u8 = 1;
const MAX_OPEN: usize = 256 * 1024;
static NEXT: AtomicU64 = AtomicU64::new(1);
static CLIENTS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
static OPEN: LazyLock<Mutex<HashMap<i32, Session>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
thread_local! {
    static REPLY_TO: std::cell::RefCell<Option<(i32, String)>> = const { std::cell::RefCell::new(None) };
}

#[derive(Deserialize, Serialize)]
struct Definition {
    id: String,
    state: Value,
    actions: HashMap<String, bool>,
    #[serde(default)]
    free_text_actions: HashSet<String>,
    #[serde(default)]
    close_action: Option<String>,
}
struct Session {
    token: String,
    actions: HashMap<String, bool>,
    free_text_actions: HashSet<String>,
    close_action: Option<String>,
}
#[derive(Deserialize)]
struct Click {
    token: String,
    action: String,
    #[serde(default)]
    text: String,
}
#[derive(Deserialize)]
struct Close {
    token: String,
}
fn valid_id(id: &str) -> bool {
    id.len() <= 160
        && id.split_once(':').is_some_and(|(namespace, path)| {
            !namespace.is_empty()
                && !path.is_empty()
                && namespace
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
                && path.split('/').all(|part| {
                    !part.is_empty()
                        && part != "."
                        && part != ".."
                        && part.bytes().all(|b| {
                            b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b)
                        })
                })
        })
}
pub fn invalidate(player: &Player) {
    lock(&OPEN).remove(&player.entity_id());
}
pub fn show(player: &Player, json: &str) -> bool {
    invalidate(player);
    let id = player.entity_id();
    if json.len() > MAX_OPEN || !lock(&CLIENTS).contains(&id) {
        return false;
    }
    let Ok(definition) = serde_json::from_str::<Definition>(json) else {
        return false;
    };
    if !valid_id(&definition.id)
        || !definition.state.is_object()
        || definition.actions.len() > 512
        || definition.actions.keys().any(|action| !valid_id(action))
        || definition
            .close_action
            .as_ref()
            .is_some_and(|action| !valid_id(action))
        || definition
            .free_text_actions
            .iter()
            .any(|action| definition.actions.get(action) != Some(&true))
    {
        return false;
    }
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let Some(player) = world.get_player_by_id(id) else {
        return false;
    };
    let token = NEXT.fetch_add(1, Ordering::Relaxed).to_string();
    let reply_to = REPLY_TO.with(|reply| {
        reply
            .borrow()
            .as_ref()
            .filter(|(player_id, _)| *player_id == id)
            .map(|(_, token)| token.clone())
    });
    let Ok(body) = serde_json::to_vec(&serde_json::json!({
        "id": definition.id, "state": definition.state, "token": token, "replyTo": reply_to
    })) else {
        return false;
    };
    if body.len() > MAX_OPEN {
        return false;
    }
    lock(&OPEN).insert(
        id,
        Session {
            token,
            actions: definition.actions,
            free_text_actions: definition.free_text_actions,
            close_action: definition.close_action,
        },
    );
    let mut packet = vec![VERSION, 1];
    packet.extend_from_slice(&body);
    server.spawn_task(async move {
        JavaPlayer(&player)
            .send_custom_payload(CHANNEL, &packet)
            .await;
    });
    true
}

fn resolve(session: &Session, click: &Click) -> Option<String> {
    if click.token != session.token {
        return None;
    }
    let input = *session.actions.get(&click.action)?;
    if input {
        if session.free_text_actions.contains(&click.action) {
            if click.text.is_empty()
                || click.text.encode_utf16().count() > 128
                || click.text.chars().any(char::is_control)
            {
                return None;
            }
            return Some(format!("{}/{}", click.action, click.text));
        }
        // A bounded, slash-free argument; mod callbacks must still validate its meaning.
        if click.text.is_empty()
            || click.text.len() > 64
            || !click
                .text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.- ".contains(&b))
        {
            return None;
        }
        Some(format!("{}/{}", click.action, click.text))
    } else if click.text.is_empty() {
        Some(click.action.clone())
    } else {
        None
    }
}
fn close_session(sessions: &mut HashMap<i32, Session>, id: i32, token: &str) -> Option<String> {
    if sessions
        .get(&id)
        .is_none_or(|session| session.token != token)
    {
        return None;
    }
    sessions.remove(&id)?.close_action
}
pub fn attach(server: &Server) {
    server
        .plugin_manager
        .register_blocking::<PlayerCustomPayloadEvent, _>(
            Arc::new(Payload),
            EventPriority::Normal,
            None,
        );
    server
        .plugin_manager
        .register_blocking::<PlayerLeaveEvent, _>(Arc::new(Leave), EventPriority::Normal, None);
}
struct Payload;
impl EventRwHandler<PlayerCustomPayloadEvent> for Payload {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut PlayerCustomPayloadEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel != CHANNEL {
                return;
            }
            let id = event.player.entity_id();
            if event.data.as_ref() == [VERSION, 0] {
                lock(&CLIENTS).insert(id);
                return;
            }
            if !event.player.living_entity.is_alive() {
                return;
            }
            let bytes = event.data.as_ref();
            if bytes.len() <= 1024 && bytes.starts_with(&[VERSION, 3]) {
                let Ok(close) = serde_json::from_slice::<Close>(&bytes[2..]) else {
                    return;
                };
                let action = close_session(&mut lock(&OPEN), id, &close.token);
                if let Some(action) = action {
                    let mods: Vec<_> = lock(&HOST.mods).iter().map(|m| m.module).collect();
                    for module in mods {
                        module.menu_click(&event.player, &action);
                    }
                }
                return;
            }
            if bytes.len() > 1024 || !bytes.starts_with(&[VERSION, 2]) {
                return;
            }
            let Ok(click) = serde_json::from_slice::<Click>(&bytes[2..]) else {
                return;
            };
            let action = {
                let mut sessions = lock(&OPEN);
                let Some(action) = sessions.get(&id).and_then(|s| resolve(s, &click)) else {
                    return;
                };
                sessions.remove(&id);
                action
            };
            let mods: Vec<_> = lock(&HOST.mods).iter().map(|m| m.module).collect();
            REPLY_TO.with(|reply| {
                let previous = reply.replace(Some((id, click.token)));
                for module in mods {
                    module.menu_click(&event.player, &action);
                }
                reply.replace(previous);
            });
        })
    }
}
struct Leave;
impl EventRwHandler<PlayerLeaveEvent> for Leave {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut PlayerLeaveEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            lock(&CLIENTS).remove(&event.player.entity_id());
            invalidate(&event.player);
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_is_bound_to_current_action_and_token() {
        let session = Session {
            token: "2".into(),
            actions: HashMap::from([
                ("example:add".into(), true),
                ("example:refresh".into(), false),
            ]),
            free_text_actions: HashSet::new(),
            close_action: None,
        };
        let mut click = Click {
            token: "2".into(),
            action: "example:add".into(),
            text: "Player_1".into(),
        };
        assert_eq!(
            resolve(&session, &click).as_deref(),
            Some("example:add/Player_1")
        );
        click.text = "evil/path".into();
        assert!(resolve(&session, &click).is_none());
        let mut session = session;
        session.free_text_actions.insert("example:add".into());
        click.text = "龙 / Ivy".into();
        assert_eq!(
            resolve(&session, &click).as_deref(),
            Some("example:add/龙 / Ivy")
        );
        click.text = "a\n".into();
        assert!(resolve(&session, &click).is_none());
        click.text = "a".repeat(129);
        assert!(resolve(&session, &click).is_none());
        click.action = "example:refresh".into();
        assert!(resolve(&session, &click).is_none());
        click.text.clear();
        assert_eq!(
            resolve(&session, &click).as_deref(),
            Some("example:refresh")
        );
        click.token = "1".into();
        assert!(resolve(&session, &click).is_none());
    }
    #[test]
    fn close_only_consumes_matching_current_token_once() {
        let mut sessions = HashMap::from([(
            7,
            Session {
                token: "2".into(),
                actions: HashMap::new(),
                free_text_actions: HashSet::new(),
                close_action: Some("example:closed/2".into()),
            },
        )]);
        assert!(close_session(&mut sessions, 7, "1").is_none());
        assert!(close_session(&mut sessions, 8, "2").is_none());
        assert_eq!(
            close_session(&mut sessions, 7, "2").as_deref(),
            Some("example:closed/2")
        );
        assert!(close_session(&mut sessions, 7, "2").is_none());
    }
}
