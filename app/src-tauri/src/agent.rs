//! Calls to a device's agent. Going through the backend keeps the webview free of CORS and
//! lets SSH devices share one tunnel.

use std::{sync::LazyLock, time::Duration};

use serde_json::Value;
use tauri::State;

use crate::{devices::Tunnels, store::Store};

pub const BACKUP_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Longer than the agent's 60 s stop grace, its kill and a restart's start.
const STOP_TIMEOUT: Duration = Duration::from_secs(150);

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_default()
});

pub fn http() -> &'static reqwest::Client {
    &HTTP
}

/// A response body read until it passes `max` bytes: `None` when it is too large.
pub async fn body_within(
    mut response: reqwest::Response,
    max: usize,
) -> reqwest::Result<Option<Vec<u8>>> {
    if response.content_length().is_some_and(|n| n > max as u64) {
        return Ok(None);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > max {
            return Ok(None);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(body))
}

/// The agent's `host:port` for a device, and the device's display name for errors.
pub async fn endpoint(
    store: &Store,
    tunnels: &Tunnels,
    device: &str,
) -> Result<(String, String), String> {
    let device = store.device(device).ok_or("That device is gone.")?;
    let endpoint = tunnels.endpoint(&device).await?;
    Ok((endpoint, device.name))
}

/// `GET` without a body, `POST` with one. Returns the agent's JSON, or `null` for an empty body.
#[tauri::command]
pub async fn agent(
    store: State<'_, Store>,
    tunnels: State<'_, Tunnels>,
    device: String,
    method: String,
    path: String,
    body: Option<Value>,
) -> Result<Value, String> {
    if !path.starts_with("/v1/") || path.contains("..") {
        return Err("bad agent path".into());
    }
    let (endpoint, name) = endpoint(&store, &tunnels, &device).await?;
    let url = format!("http://{endpoint}{path}");
    let request = match method.as_str() {
        "GET" => HTTP.get(&url),
        "POST" => {
            let request = HTTP.post(&url).json(&body.unwrap_or(Value::Null));
            if path.starts_with("/v1/servers/") && path.ends_with("/playit") {
                request.timeout(Duration::from_secs(120))
            } else if path.starts_with("/v1/servers/") && path.contains("/backups") {
                // Backing up or restoring a large world copies every file.
                request.timeout(BACKUP_TIMEOUT)
            } else if path.starts_with("/v1/servers/")
                && (path.ends_with("/stop") || path.ends_with("/restart"))
            {
                // The agent gives a server 60 s to save and stop before killing it.
                request.timeout(STOP_TIMEOUT)
            } else {
                request
            }
        }
        "PUT" => {
            let request = HTTP.put(&url).json(&body.unwrap_or(Value::Null));
            if path.contains("/backups/") {
                // Schedule changes wait for any backup in progress.
                request.timeout(BACKUP_TIMEOUT)
            } else {
                request
            }
        }
        "DELETE" => {
            let request = HTTP.delete(&url);
            if path
                .strip_prefix("/v1/servers/")
                .is_some_and(|name| !name.contains('/'))
            {
                request.timeout(Duration::from_secs(300))
            } else if path.contains("/mods/") || path.contains("/backups/") {
                // The agent backs the server up before removing a mod, and deleting a backup
                // waits for any backup in progress.
                request.timeout(BACKUP_TIMEOUT)
            } else {
                request
            }
        }
        _ => return Err("bad agent method".into()),
    };
    let response = request.send().await.map_err(|err| {
        if err.is_connect() {
            format!("Can't reach {name}. Is the agent running there?")
        } else if err.is_timeout() {
            format!("{name} took too long to respond.")
        } else {
            err.to_string()
        }
    })?;
    let status = response.status();
    let text = response.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(if text.is_empty() {
            status.to_string()
        } else {
            text
        });
    }
    if text.is_empty() {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_str(&text).unwrap_or(Value::String(text)))
}
