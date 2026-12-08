//! Player moderation uses Pumpkin's data directory and live console commands.

use std::{
    io,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::{Path as UrlPath, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::{
    App,
    servers::{bad_name, error},
};

type Failure = (StatusCode, String);
const OPS: &str = "ops.json";
const WHITELIST: &str = "whitelist.json";
const BANNED: &str = "banned-players.json";

fn internal(err: impl std::fmt::Display) -> Failure {
    (StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
}

#[derive(Debug, Serialize, PartialEq)]
struct Player {
    name: String,
    uuid: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct StoredPlayer {
    name: String,
    uuid: String,
}

#[derive(Deserialize, Serialize)]
struct Banned {
    name: String,
    uuid: String,
    reason: Option<String>,
}

#[derive(Serialize)]
struct Players {
    online: Vec<Player>,
    ops: Vec<StoredPlayer>,
    whitelist: Vec<StoredPlayer>,
    banned: Vec<Banned>,
}

#[derive(Deserialize)]
pub(crate) struct Moderation {
    player: String,
    reason: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Kick,
    Ban,
    Pardon,
    Op,
    Deop,
    WhitelistAdd,
    WhitelistRemove,
}

impl Action {
    fn parse(action: &str) -> Option<Self> {
        Some(match action {
            "kick" => Self::Kick,
            "ban" => Self::Ban,
            "pardon" => Self::Pardon,
            "op" => Self::Op,
            "deop" => Self::Deop,
            "whitelist-add" => Self::WhitelistAdd,
            "whitelist-remove" => Self::WhitelistRemove,
            _ => return None,
        })
    }

    pub(crate) fn command(self, body: &Moderation) -> String {
        let verb = match self {
            Self::Kick => "kick",
            Self::Ban => "ban",
            Self::Pardon => "pardon",
            Self::Op => "op",
            Self::Deop => "deop",
            Self::WhitelistAdd => "whitelist add",
            Self::WhitelistRemove => "whitelist remove",
        };
        let mut line = format!("{verb} {}", body.player);
        if matches!(self, Self::Kick | Self::Ban)
            && let Some(reason) = body.reason.as_deref().filter(|r| !r.trim().is_empty())
        {
            line.push(' ');
            line.push_str(reason);
        }
        line
    }

    fn file(self) -> &'static str {
        match self {
            Self::Op | Self::Deop => OPS,
            Self::WhitelistAdd | Self::WhitelistRemove => WHITELIST,
            Self::Ban | Self::Pardon => BANNED,
            Self::Kick => unreachable!(),
        }
    }

    fn removes(self) -> bool {
        matches!(self, Self::Pardon | Self::Deop | Self::WhitelistRemove)
    }
}

fn valid_player(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn valid_reason(reason: &str) -> bool {
    reason.len() <= 512 && !reason.chars().any(char::is_control)
}

pub async fn get(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    match read_players(&app, &name).await {
        Ok(players) => Json(players).into_response(),
        Err((status, message)) => error(status, message),
    }
}

pub async fn post(
    State(app): State<Arc<App>>,
    UrlPath((name, action)): UrlPath<(String, String)>,
    Json(body): Json<Moderation>,
) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    let Some(action) = Action::parse(&action) else {
        return error(StatusCode::BAD_REQUEST, "unknown player action".into());
    };
    if !valid_player(&body.player) || body.reason.as_deref().is_some_and(|r| !valid_reason(r)) {
        return error(
            StatusCode::BAD_REQUEST,
            "invalid player name or reason".into(),
        );
    }
    match app.servers.player_action(&name, action, &body).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err((status, message)) => error(status, message),
    }
}

async fn read_list<T: serde::de::DeserializeOwned>(dir: &Path, file: &str) -> io::Result<Vec<T>> {
    match tokio::fs::read(dir.join("data").join(file)).await {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

async fn read_players(app: &App, name: &str) -> Result<Players, Failure> {
    let dir = app
        .servers
        .folder(name)
        .await
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("no server named {name}")))?;
    let online = if app.servers.is_running(name).await {
        // stats.json contains only a count. Pumpkin's list uuids prints real names and IDs.
        match app.servers.command_inner(name, "list uuids").await {
            Ok(mut lines) => {
                let reply = async {
                    loop {
                        match lines.recv().await {
                            Ok(line) => {
                                if let Some(players) = parse_list(&line) {
                                    return Some(players);
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => {}
                            Err(broadcast::error::RecvError::Closed) => return None,
                        }
                    }
                };
                tokio::time::timeout(Duration::from_secs(5), reply)
                    .await
                    .ok()
                    .flatten()
                    .ok_or_else(|| {
                        (
                            StatusCode::GATEWAY_TIMEOUT,
                            format!("{name} did not answer list uuids"),
                        )
                    })?
            }
            Err((StatusCode::CONFLICT, _)) => Vec::new(),
            Err(err) => return Err(err),
        }
    } else {
        Vec::new()
    };
    Ok(Players {
        online,
        ops: read_list(&dir, OPS).await.map_err(internal)?,
        whitelist: read_list(&dir, WHITELIST).await.map_err(internal)?,
        banned: read_list(&dir, BANNED).await.map_err(internal)?,
    })
}

fn parse_list(line: &str) -> Option<Vec<Player>> {
    // The console prints feedback directly to stdout, unlike timestamped chat/log lines.
    let response = line.strip_prefix("There are ")?;
    let (count, response) = response.split_once(" of a max of ")?;
    let count = count.parse::<usize>().ok()?;
    let (max, names) = response.split_once(" players online:")?;
    max.parse::<usize>().ok()?;
    let mut players = Vec::new();
    for entry in names.trim().split(',').filter(|s| !s.trim().is_empty()) {
        let entry = entry.trim();
        let (name, uuid) = if let Some((name, uuid)) = entry.rsplit_once(" (") {
            (name, Some(normalize_uuid(uuid.strip_suffix(')')?)?))
        } else {
            (entry, None)
        };
        if name.is_empty() {
            return None;
        }
        players.push(Player {
            name: name.into(),
            uuid,
        });
    }
    (players.len() == count).then_some(players)
}

fn normalize_uuid(uuid: &str) -> Option<String> {
    let hex = uuid.replace('-', "").to_ascii_lowercase();
    if hex.len() != 32 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

fn offline_uuid(name: &str) -> String {
    let mut bytes = md5::compute(format!("OfflinePlayer:{name}")).0;
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    normalize_uuid(&format!("{:032x}", u128::from_be_bytes(bytes))).unwrap()
}

async fn resolve_player(dir: &Path, name: &str, online: bool) -> Result<StoredPlayer, Failure> {
    for file in ["usercache.json", OPS, BANNED, WHITELIST] {
        let players: Vec<StoredPlayer> = read_list(dir, file).await.map_err(internal)?;
        if let Some(player) = players
            .into_iter()
            .find(|p| p.name.eq_ignore_ascii_case(name) && normalize_uuid(&p.uuid).is_some())
        {
            return Ok(player);
        }
    }
    if !online {
        return Ok(StoredPlayer {
            name: name.into(),
            uuid: offline_uuid(name),
        });
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(internal)?;
    let response = client
        .get(format!(
            "https://api.mojang.com/users/profiles/minecraft/{name}"
        ))
        .send()
        .await
        .map_err(|err| (StatusCode::BAD_GATEWAY, err.to_string()))?;
    if matches!(
        response.status(),
        StatusCode::NOT_FOUND | StatusCode::NO_CONTENT
    ) {
        return Err((StatusCode::NOT_FOUND, format!("unknown player {name}")));
    }
    #[derive(Deserialize)]
    struct Profile {
        name: String,
        id: String,
    }
    let profile: Profile = response
        .error_for_status()
        .map_err(|err| (StatusCode::BAD_GATEWAY, err.to_string()))?
        .json()
        .await
        .map_err(|err| (StatusCode::BAD_GATEWAY, err.to_string()))?;
    let uuid = normalize_uuid(&profile.id)
        .ok_or_else(|| (StatusCode::BAD_GATEWAY, "invalid profile UUID".into()))?;
    Ok(StoredPlayer {
        name: profile.name,
        uuid,
    })
}

// Pumpkin's ban list expects UTC timestamps in yyyy-mm-dd hh:mm:ss+00:00 format.
fn ban_date(secs: u64) -> String {
    let days = secs / 86400;
    // Gregorian civil date from days since the Unix epoch.
    let z = days + 719468;
    let era = z / 146097;
    let doe = z % 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}+00:00",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60
    )
}

pub(crate) async fn edit(dir: &Path, action: Action, body: &Moderation) -> Result<(), Failure> {
    let file = action.file();
    let mut entries: Vec<Value> = read_list(dir, file).await.map_err(internal)?;
    let same_name = |entry: &Value| {
        entry
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| name.eq_ignore_ascii_case(&body.player))
    };
    if action.removes() {
        entries.retain(|entry| !same_name(entry));
    } else {
        let config = crate::pumpkin_config::read(dir).await.map_err(internal)?;
        let online = config
            .get("networking")
            .and_then(|v| v.get("java"))
            .and_then(|v| v.get("online_mode"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(true);
        let player = resolve_player(dir, &body.player, online).await?;
        let uuid = normalize_uuid(&player.uuid).ok_or_else(|| internal("invalid player UUID"))?;
        if let Some(existing) = entries.iter_mut().find(|entry| {
            same_name(entry)
                || entry
                    .get("uuid")
                    .and_then(Value::as_str)
                    .and_then(normalize_uuid)
                    .as_deref()
                    == Some(&uuid)
        }) {
            existing["name"] = json!(player.name);
            if action == Action::Op {
                existing["level"] = json!(op_level(&config));
            }
        } else {
            let mut entry = json!({"name": player.name, "uuid": uuid});
            match action {
                Action::Op => {
                    entry["level"] = json!(op_level(&config));
                    entry["bypassesPlayerLimit"] = json!(false);
                }
                Action::Ban => {
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_err(internal)?
                        .as_secs();
                    entry["created"] = json!(ban_date(now));
                    entry["source"] = json!("Server");
                    entry["expires"] = json!("forever");
                    entry["reason"] = json!(
                        body.reason
                            .as_deref()
                            .filter(|r| !r.trim().is_empty())
                            .unwrap_or("Banned by an operator.")
                    );
                }
                _ => {}
            }
            entries.push(entry);
        }
    }
    let data = dir.join("data");
    tokio::fs::create_dir_all(&data).await.map_err(internal)?;
    let tmp = data.join(format!("{file}.tmp"));
    tokio::fs::write(&tmp, serde_json::to_vec_pretty(&entries).map_err(internal)?)
        .await
        .map_err(internal)?;
    tokio::fs::rename(tmp, data.join(file))
        .await
        .map_err(internal)
}

fn op_level(config: &toml::Table) -> i64 {
    config
        .get("op_permission_level")
        .and_then(toml::Value::as_integer)
        .filter(|level| (0..=4).contains(level))
        .unwrap_or(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_names_and_reason() {
        for name in ["a", "A_0123456789abcd"] {
            assert!(valid_player(name));
        }
        for name in ["", "a b", "@a", "a\nstop", "abcdefghijklmnopq", "é"] {
            assert!(!valid_player(name));
        }
        assert!(!valid_reason("reason\r\nop admin"));
        assert!(!valid_reason(&"a".repeat(513)));
        assert_eq!(
            Action::WhitelistAdd.command(&Moderation {
                player: "Steve".into(),
                reason: None
            }),
            "whitelist add Steve"
        );
    }

    #[test]
    fn parses_console_reply() {
        assert_eq!(
            parse_list("There are 0 of a max of 1000 players online: "),
            Some(vec![])
        );
        let list = parse_list("There are 2 of a max of 1000 players online: Steve (5627dd98-e6be-3c21-b8a8-e92344183641), Alex").unwrap();
        assert_eq!(
            list[0].uuid.as_deref(),
            Some("5627dd98-e6be-3c21-b8a8-e92344183641")
        );
        assert_eq!(list[1].name, "Alex");
        assert_eq!(list[1].uuid, None);
        assert!(parse_list("There are 2 of a max of 1000 players online: Steve").is_none());
        assert!(
            parse_list("[INFO] <Steve> There are 0 of a max of 1000 players online: ").is_none()
        );
        assert!(parse_list("unrelated").is_none());
    }

    #[test]
    fn pumpkin_uuid_and_dates() {
        assert_eq!(
            offline_uuid("Steve"),
            "5627dd98-e6be-3c21-b8a8-e92344183641"
        );
        assert_eq!(ban_date(0), "1970-01-01 00:00:00+00:00");
        assert_eq!(ban_date(1709251199), "2024-02-29 23:59:59+00:00");
    }

    #[tokio::test]
    async fn edits_pumpkin_files() {
        let dir = std::env::temp_dir().join(format!(
            "mmc-players-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        tokio::fs::create_dir_all(&dir).await.unwrap();
        crate::pumpkin_config::defaults(&dir, None, None, &Default::default())
            .await
            .unwrap();
        let body = Moderation {
            player: "Steve".into(),
            reason: Some("test reason".into()),
        };
        for action in [Action::Op, Action::WhitelistAdd, Action::Ban, Action::Ban] {
            edit(&dir, action, &body).await.unwrap();
        }
        let ops: Vec<Value> = read_list(&dir, OPS).await.unwrap();
        assert_eq!(ops[0]["level"], 4);
        assert_eq!(ops[0]["bypassesPlayerLimit"], false);
        let whitelist: Vec<StoredPlayer> = read_list(&dir, WHITELIST).await.unwrap();
        assert_eq!(whitelist[0].uuid, "5627dd98-e6be-3c21-b8a8-e92344183641");
        let bans: Vec<Value> = read_list(&dir, BANNED).await.unwrap();
        assert_eq!(bans.len(), 1);
        assert_eq!(bans[0]["reason"], "test reason");
        assert_eq!(bans[0]["expires"], "forever");
        let lower = Moderation {
            player: "steve".into(),
            reason: None,
        };
        for action in [Action::Deop, Action::WhitelistRemove, Action::Pardon] {
            edit(&dir, action, &lower).await.unwrap();
        }
        for file in [OPS, WHITELIST, BANNED] {
            assert!(read_list::<Value>(&dir, file).await.unwrap().is_empty());
        }
        tokio::fs::remove_dir_all(dir).await.unwrap();
    }
}
