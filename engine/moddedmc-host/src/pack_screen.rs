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
    time::{Duration, Instant},
};

const CHANNEL: &str = "moddedmc:pack_screen";
pub const MARKER: &str = "moddedmc:pack_screen";
const VERSION: u8 = 1;
const MAX_OPEN: usize = 256 * 1024;
const MAX_FILE: usize = 256 * 1024;
const MAX_FILE_PART: usize = 32_000;
const FILE_IDLE: Duration = Duration::from_secs(30);
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";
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
    grid_actions: HashSet<String>,
    #[serde(default)]
    close_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    upload: Option<UploadDefinition>,
}
#[derive(Deserialize, Serialize)]
struct UploadDefinition {
    action: String,
    max_bytes: usize,
    part_bytes: usize,
}
struct Upload {
    file: String,
    expected: usize,
    bytes: Vec<u8>,
    last: Instant,
}
struct Session {
    token: String,
    actions: HashMap<String, bool>,
    free_text_actions: HashSet<String>,
    grid_actions: HashSet<String>,
    close_action: Option<String>,
    upload: Option<UploadDefinition>,
    pending_upload: Option<Upload>,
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

fn valid_file_label(file: &str) -> bool {
    file.len() <= 100
        && !file.starts_with('.')
        && std::path::Path::new(file)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("nbt"))
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.- ".contains(&b))
}

fn valid_upload(screen: &str, upload: &UploadDefinition) -> bool {
    valid_id(&upload.action)
        && screen.split(':').next() == upload.action.split(':').next()
        && (1..=MAX_FILE).contains(&upload.max_bytes)
        && (1..=MAX_FILE_PART).contains(&upload.part_bytes)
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
        || !valid_grid_actions(
            &definition.actions,
            &definition.free_text_actions,
            &definition.grid_actions,
            definition.close_action.as_deref(),
            definition
                .upload
                .as_ref()
                .map(|upload| upload.action.as_str()),
        )
        || definition.upload.as_ref().is_some_and(|upload| {
            !valid_upload(&definition.id, upload) || definition.actions.contains_key(&upload.action)
        })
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
    let mut open = serde_json::json!({
        "id": definition.id, "state": definition.state, "token": token, "replyTo": reply_to,
        "upload": definition.upload.as_ref()
    });
    if !definition.grid_actions.is_empty() {
        open["gridActions"] = serde_json::json!(&definition.grid_actions);
    }
    let Ok(body) = serde_json::to_vec(&open) else {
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
            grid_actions: definition.grid_actions,
            close_action: definition.close_action,
            upload: definition.upload,
            pending_upload: None,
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

// The client supplies only a fixed gesture, never a numeric amount or an item
// identity. Each opaque row action must be admitted by this particular session.
const GRID_GESTURES: [&str; 8] = [
    "click-left",
    "click-right",
    "click-shift-left",
    "click-shift-right",
    "wheel-up",
    "wheel-down",
    "wheel-shift-up",
    "wheel-shift-down",
];

fn valid_grid_actions(
    actions: &HashMap<String, bool>,
    free_text: &HashSet<String>,
    grid: &HashSet<String>,
    close_action: Option<&str>,
    upload_action: Option<&str>,
) -> bool {
    grid.iter().all(|action| {
        actions.get(action) == Some(&true)
            && !free_text.contains(action)
            && close_action != Some(action.as_str())
            && GRID_GESTURES.iter().all(|gesture| {
                let callback = format!("{action}/{gesture}");
                // No ordinary direct action or variable-text prefix may alias
                // this typed callback; close and upload use the same mod ABI.
                !actions.contains_key(&callback)
                    && close_action != Some(callback.as_str())
                    && upload_action != Some(callback.as_str())
                    && !callback
                        .match_indices('/')
                        .any(|(index, _)| free_text.contains(&callback[..index]))
            })
    })
}

fn valid_grid_gesture(text: &str) -> bool {
    GRID_GESTURES.contains(&text)
}

fn resolve(session: &Session, click: &Click) -> Option<String> {
    if click.token != session.token {
        return None;
    }
    let input = *session.actions.get(&click.action)?;
    if session.grid_actions.contains(&click.action) {
        return (input && valid_grid_gesture(&click.text))
            .then(|| format!("{}/{}", click.action, click.text));
    }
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
fn consume_click(sessions: &mut HashMap<i32, Session>, id: i32, click: &Click) -> Option<String> {
    let action = resolve(sessions.get(&id)?, click)?;
    sessions.remove(&id);
    Some(action)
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

fn begin_upload(session: &mut Session, packet: &[u8], now: Instant) -> Option<()> {
    let spec = session.upload.as_ref()?;
    let expected = u32::from_be_bytes(packet.get(..4)?.try_into().ok()?) as usize;
    let label = str::from_utf8(packet.get(4..)?).ok()?;
    if !(1..=spec.max_bytes).contains(&expected) || !valid_file_label(label) {
        return None;
    }
    session.pending_upload = Some(Upload {
        file: label.to_owned(),
        expected,
        bytes: Vec::new(),
        last: now,
    });
    Some(())
}

fn upload_part(session: &mut Session, part: &[u8], now: Instant) -> Option<(String, String)> {
    let spec = session.upload.as_ref()?;
    let upload = session.pending_upload.as_mut()?;
    if part.is_empty()
        || part.len() > spec.part_bytes
        || now.duration_since(upload.last) > FILE_IDLE
        || upload.bytes.len().saturating_add(part.len()) > upload.expected
    {
        session.pending_upload = None;
        return None;
    }
    upload.bytes.extend_from_slice(part);
    upload.last = now;
    if upload.bytes.len() != upload.expected {
        return None;
    }
    let mut action = format!("{}/{}/", spec.action, upload.file);
    action.reserve(upload.bytes.len() * 2);
    for &byte in &upload.bytes {
        action.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
        action.push(char::from(HEX_DIGITS[usize::from(byte & 15)]));
    }
    Some((spec.action.split_once(':')?.0.to_owned(), action))
}

fn transfer(id: i32, bytes: &[u8]) -> Option<(String, String)> {
    let [version, op, ..] = bytes else {
        return None;
    };
    if *version != VERSION || !matches!(*op, 4 | 5) {
        return None;
    }
    let token = u64::from_be_bytes(bytes.get(2..10)?.try_into().ok()?).to_string();
    let packet = bytes.get(10..)?;
    let mut sessions = lock(&OPEN);
    let session = sessions
        .get_mut(&id)
        .filter(|session| session.token == token)?;
    let now = Instant::now();
    if *op == 4 {
        if packet.len() <= 104 {
            begin_upload(session, packet, now);
        }
        return None;
    }
    let complete = upload_part(session, packet, now)?;
    sessions.remove(&id);
    Some(complete)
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
            if matches!(bytes, [VERSION, 4 | 5, ..]) {
                if let Some((namespace, action)) = transfer(id, bytes) {
                    let module = lock(&HOST.mods)
                        .iter()
                        .find(|m| m.active && m.module.id == namespace)
                        .map(|m| m.module);
                    if let Some(module) = module {
                        module.menu_click(&event.player, &action);
                    }
                }
                return;
            }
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
                let Some(action) = consume_click(&mut sessions, id, &click) else {
                    return;
                };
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
    fn grid_declaration_rejects_untyped_and_aliased_callbacks() {
        let row = "fixture:stock/opaque-row";
        let legacy = "fixture:legacy";
        let unrestricted = "fixture:name";
        let actions = HashMap::from([
            (row.to_owned(), true),
            (legacy.to_owned(), false),
            (unrestricted.to_owned(), true),
        ]);
        let grid = HashSet::from([row.to_owned()]);
        let free_text = HashSet::from([unrestricted.to_owned()]);
        assert!(valid_grid_actions(&actions, &free_text, &grid, None, None));
        assert!(!valid_grid_actions(
            &actions,
            &free_text,
            &grid,
            Some(row),
            None
        ));
        assert!(!valid_grid_actions(
            &actions,
            &free_text,
            &HashSet::from([legacy.to_owned()]),
            None,
            None,
        ));
        assert!(!valid_grid_actions(
            &actions,
            &free_text,
            &HashSet::from([unrestricted.to_owned()]),
            None,
            None,
        ));
        assert!(!valid_grid_actions(
            &actions,
            &free_text,
            &HashSet::from(["fixture:unknown".to_owned()]),
            None,
            None,
        ));
        let callback = format!("{row}/wheel-up");
        assert!(!valid_grid_actions(
            &actions,
            &free_text,
            &grid,
            Some(&callback),
            None
        ));
        assert!(!valid_grid_actions(
            &actions,
            &free_text,
            &grid,
            None,
            Some(&callback)
        ));
        let mut aliases = actions.clone();
        aliases.insert(callback, false);
        assert!(!valid_grid_actions(&aliases, &free_text, &grid, None, None));
        let _ = aliases.remove(&format!("{row}/wheel-up"));
        aliases.insert("fixture:stock".into(), true);
        let mut text_aliases = free_text.clone();
        text_aliases.insert("fixture:stock".into());
        assert!(!valid_grid_actions(
            &aliases,
            &text_aliases,
            &grid,
            None,
            None
        ));
    }

    #[test]
    fn grid_controls_validate_gesture_and_consume_only_the_matching_token() {
        let row = "fixture:stock/opaque-row";
        let legacy = "fixture:legacy";
        let unrestricted = "fixture:name";
        let actions = HashMap::from([
            (row.to_owned(), true),
            (legacy.to_owned(), false),
            (unrestricted.to_owned(), true),
        ]);
        let grid = HashSet::from([row.to_owned()]);
        let free_text = HashSet::from([unrestricted.to_owned()]);
        let mut sessions = HashMap::from([(
            7,
            Session {
                token: "9".into(),
                actions,
                free_text_actions: free_text,
                grid_actions: grid,
                close_action: None,
                upload: None,
                pending_upload: None,
            },
        )]);
        let click = |token: &str, action: &str, text: &str| Click {
            token: token.into(),
            action: action.into(),
            text: text.into(),
        };
        // Unknown items, stale tokens and arbitrary quantities never consume a current token.
        for rejected in [
            click("8", row, "click-left"),
            click("9", "fixture:other-row", "wheel-up"),
            click("9", row, "99999999"),
            click("9", row, "wheel-up/other"),
            click("9", row, ""),
        ] {
            assert_eq!(consume_click(&mut sessions, 7, &rejected), None);
            assert!(sessions.contains_key(&7));
        }
        for gesture in [
            "click-left",
            "click-right",
            "click-shift-left",
            "click-shift-right",
            "wheel-up",
            "wheel-down",
            "wheel-shift-up",
            "wheel-shift-down",
        ] {
            assert!(valid_grid_gesture(gesture));
        }
        assert_eq!(
            resolve(&sessions[&7], &click("9", legacy, "")),
            Some(legacy.into())
        );
        assert_eq!(
            resolve(&sessions[&7], &click("9", unrestricted, "ordinary text")),
            Some(format!("{unrestricted}/ordinary text"))
        );
        let valid = click("9", row, "wheel-shift-down");
        assert_eq!(
            consume_click(&mut sessions, 7, &valid),
            Some(format!("{row}/wheel-shift-down"))
        );
        assert_eq!(consume_click(&mut sessions, 7, &valid), None);
    }

    #[test]
    fn explicit_local_file_keeps_its_name_and_completes_once() {
        let now = Instant::now();
        let spec = UploadDefinition {
            action: "create:schematic_table/7/load".into(),
            max_bytes: 10,
            part_bytes: 2,
        };
        assert!(valid_upload("create:schematic_table_files", &spec));
        let mut session = Session {
            token: "1".into(),
            actions: HashMap::new(),
            free_text_actions: HashSet::new(),
            grid_actions: HashSet::new(),
            close_action: None,
            upload: Some(spec),
            pending_upload: None,
        };
        assert!(begin_upload(&mut session, b"\0\0\0\x03rail_workshop.nbt", now).is_some());
        assert_eq!(upload_part(&mut session, &[0x11, 0x22], now), None);
        assert_eq!(
            upload_part(&mut session, &[0x33], now),
            Some((
                "create".into(),
                "create:schematic_table/7/load/rail_workshop.nbt/112233".into()
            ))
        );
        assert_eq!(upload_part(&mut session, &[0x44], now), None);
    }
}
