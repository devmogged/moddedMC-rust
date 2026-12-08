//! Moving whole files between this PC and an agent: world and support zips. `agent` only
//! carries JSON, and these can be gigabytes, so they stream to and from disk.

use std::path::PathBuf;

use tauri::State;
use tokio::io::AsyncWriteExt;

use crate::{agent, devices::Tunnels, store::Store};

/// Only the per-server zip routes, so the app can't stream arbitrary agent paths to disk.
fn zip_route(path: &str) -> Result<(), String> {
    let rest = path.strip_prefix("/v1/servers/").ok_or("bad agent path")?;
    match rest.split_once('/') {
        Some((server, file))
            if !server.is_empty()
                && !server.contains(['\\', '?', '#', '.'])
                && matches!(file, "world.zip" | "support.zip") =>
        {
            Ok(())
        }
        _ => Err("bad agent path".into()),
    }
}

async fn error_text(response: reqwest::Response) -> String {
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if text.is_empty() {
        status.to_string()
    } else {
        text
    }
}

/// Saves the agent's file at `path` (a server's `world.zip` or `support.zip`) to `dest`.
#[tauri::command]
pub async fn agent_download(
    store: State<'_, Store>,
    tunnels: State<'_, Tunnels>,
    device: String,
    path: String,
    dest: String,
) -> Result<(), String> {
    zip_route(&path)?;
    let (endpoint, name) = agent::endpoint(&store, &tunnels, &device).await?;
    let mut response = agent::http()
        .get(format!("http://{endpoint}{path}"))
        .timeout(agent::BACKUP_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("Can't reach {name}: {e}"))?;
    if !response.status().is_success() {
        return Err(error_text(response).await);
    }
    let dest = PathBuf::from(dest);
    let part = dest.with_extension("zip.part");
    let mut file = tokio::fs::File::create(&part)
        .await
        .map_err(|e| format!("Can't write {}: {e}", part.display()))?;
    // Write to a side file so a dropped connection never leaves a half zip under the real name.
    let copied = async {
        while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
            file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        }
        file.flush().await.map_err(|e| e.to_string())
    }
    .await;
    drop(file);
    if let Err(err) = copied {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(err);
    }
    tokio::fs::rename(&part, &dest)
        .await
        .map_err(|e| format!("Can't write {}: {e}", dest.display()))
}

/// Sends the file at `source` to the agent's `path` (a server's `world.zip`).
#[tauri::command]
pub async fn agent_upload(
    store: State<'_, Store>,
    tunnels: State<'_, Tunnels>,
    device: String,
    path: String,
    source: String,
) -> Result<(), String> {
    zip_route(&path)?;
    let file = tokio::fs::File::open(&source)
        .await
        .map_err(|e| format!("Can't read {source}: {e}"))?;
    let (endpoint, name) = agent::endpoint(&store, &tunnels, &device).await?;
    let response = agent::http()
        .put(format!("http://{endpoint}{path}"))
        // The agent backs the world up before replacing it.
        .timeout(agent::BACKUP_TIMEOUT)
        .body(reqwest::Body::from(file))
        .send()
        .await
        .map_err(|e| format!("Can't reach {name}: {e}"))?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(error_text(response).await)
    }
}

#[cfg(test)]
mod tests {
    use super::zip_route;

    #[test]
    fn only_server_zips() {
        assert!(zip_route("/v1/servers/survival/world.zip").is_ok());
        assert!(zip_route("/v1/servers/survival/support.zip").is_ok());
        assert!(zip_route("/v1/servers/survival/config").is_err());
        assert!(zip_route("/v1/servers/../world.zip").is_err());
        assert!(zip_route("/v1/servers//world.zip").is_err());
        assert!(zip_route("/v1/device").is_err());
    }
}
