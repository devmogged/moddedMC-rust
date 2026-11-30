//! The mod marketplace: `index.toml` from the public mods repo, and installing a listed `.mmc`
//! onto a server after checking it against the index's checksum.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::State;

use crate::{deploy::put_mod, devices::Tunnels, store::Store};

const INDEX_URL: &str = "https://raw.githubusercontent.com/devmogged/mods/main/index.toml";
const MAX_INDEX: usize = 4 << 20;
const MAX_MOD: usize = 64 << 20;

/// One entry of `index.toml` (format: devmogged/mods README).
#[derive(Serialize, Deserialize, Clone)]
pub struct Mod {
    pub id: String,
    pub name: String,
    pub version: String,
    /// `drop-in` (an `.mmc` file) or `port` (compiled into pack servers).
    pub kind: String,
    #[serde(default)]
    pub description: Option<String>,
    /// The ported release, like `Saint's Dragons 0.9.88`.
    #[serde(default)]
    pub original: Option<String>,
    #[serde(default)]
    pub minecraft: Option<String>,
    #[serde(default)]
    pub upstream: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    /// The built `.mmc`, for drop-in mods.
    #[serde(default)]
    pub download: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    /// Ids of mods installed along with this one.
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Deserialize)]
struct Index {
    #[serde(default)]
    mods: Vec<Mod>,
}

#[tauri::command]
pub async fn mods_index() -> Result<Vec<Mod>, String> {
    let offline = || "Can't load the mod list. Are you online?".to_string();
    let response = crate::agent::http()
        .get(INDEX_URL)
        .send()
        .await
        .map_err(|_| offline())?;
    if !response.status().is_success() {
        return Err(offline());
    }
    let bytes = crate::agent::body_within(response, MAX_INDEX)
        .await
        .map_err(|_| offline())?
        .ok_or("The mod list is too large.")?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "The mod list is damaged.".to_string())?;
    let index: Index = toml::from_str(text).map_err(|_| "The mod list is damaged.".to_string())?;
    Ok(index.mods)
}

/// Download mod `id` and the mods it depends on from the index and put them in a stopped
/// server's `mods/`.
#[tauri::command]
pub async fn mod_install(
    store: State<'_, Store>,
    tunnels: State<'_, Tunnels>,
    device: String,
    server: String,
    id: String,
) -> Result<(), String> {
    let index = mods_index().await?;
    let find = |id: &str| index.iter().find(|m| m.id == id);
    // The mod and everything it needs, dependencies first.
    let mut order: Vec<&Mod> = Vec::new();
    let mut stack = vec![(id.as_str(), false)];
    while let Some((id, expanded)) = stack.pop() {
        let entry = find(id).ok_or_else(|| format!("{id} isn't in the mod list anymore."))?;
        if order.iter().any(|m| m.id == entry.id) {
            continue;
        }
        if expanded {
            order.push(entry);
        } else if order.len() + stack.len() > 64 {
            return Err("That mod has too many dependencies.".into());
        } else {
            stack.push((id, true));
            stack.extend(entry.dependencies.iter().map(|d| (d.as_str(), false)));
        }
    }
    // Every download is verified before the server changes, so a bad one leaves it as it was.
    let mut files = Vec::with_capacity(order.len());
    for entry in order {
        files.push((format!("{}.mmc", entry.id), download(entry).await?));
    }
    for (file, bytes) in files {
        put_mod(&store, &tunnels, &device, &server, &file, bytes).await?;
    }
    Ok(())
}

async fn download(entry: &Mod) -> Result<Vec<u8>, String> {
    let (Some(url), Some(sha256)) = (entry.download.as_deref(), entry.sha256.as_deref()) else {
        return Err(format!("{} can't be installed on its own.", entry.name));
    };
    let response = crate::agent::http()
        .get(url)
        .timeout(Duration::from_secs(600))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("Downloading {}: {e}", entry.name))?;
    let bytes = crate::agent::body_within(response, MAX_MOD)
        .await
        .map_err(|e| format!("Downloading {}: {e}", entry.name))?
        .ok_or_else(|| format!("{} is too large.", entry.name))?;
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if digest != sha256.to_ascii_lowercase() {
        return Err(format!(
            "{} didn't download correctly. Try again.",
            entry.name
        ));
    }
    Ok(bytes)
}
