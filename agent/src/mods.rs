//! A server's drop-in mods: the `.mmc` files in its `mods/` folder (docs/DEVICES.md).

use std::{collections::HashSet, io, path::Path, sync::Arc};

use axum::{
    Json,
    body::Bytes,
    extract::{Path as UrlPath, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::{
    App,
    servers::{bad_name, error, valid_name},
};

/// Largest `.mmc` one upload may be.
pub const MAX_MOD: usize = 256 << 20;
/// `mod.json` is a few lines; anything bigger isn't one.
const MAX_MOD_JSON: u64 = 64 << 10;

#[derive(Serialize)]
pub struct ModFile {
    file: String,
    id: Option<String>,
    version: Option<String>,
    bytes: u64,
}

#[derive(Deserialize)]
struct ModJson {
    id: Option<String>,
    version: Option<String>,
}

/// `id` and `version` from an `.mmc`'s `mod.json`; `None` when it isn't a mod archive.
fn mod_json(reader: impl std::io::Read + std::io::Seek) -> Option<ModJson> {
    let mut archive = zip::ZipArchive::new(reader).ok()?;
    let entry = archive.by_name("mod.json").ok()?;
    if entry.size() > MAX_MOD_JSON {
        return None;
    }
    serde_json::from_reader(std::io::Read::take(entry, MAX_MOD_JSON)).ok()
}

/// The server refuses a world that recorded a mod it can't load (`moddedmc/mods.txt` in the
/// world). Mods the app removed on purpose, after a snapshot, leave that record here; a mod
/// still in `mods/` stays recorded, so one that fails to load still stops the server.
pub fn forget_removed(dir: &Path) -> io::Result<()> {
    let table = crate::pumpkin_config::read_blocking(dir)?;
    let Some(world) = crate::pumpkin_config::world(&table) else {
        return Ok(());
    };
    let record = dir.join(world).join("moddedmc/mods.txt");
    let saved = match std::fs::read_to_string(&record) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut present = HashSet::new();
    for entry in std::fs::read_dir(dir.join("mods"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let file = entry.file_name().to_string_lossy().into_owned();
        if !valid_file(&file) {
            continue;
        }
        match std::fs::File::open(entry.path())
            .ok()
            .and_then(mod_json)
            .and_then(|j| j.id)
        {
            Some(id) => present.insert(id),
            // A mod whose id can't be read might be any recorded one, so nothing is dropped.
            None => return Ok(()),
        };
    }
    let kept: String = saved.lines().filter(|id| present.contains(id.trim())).fold(
        String::new(),
        |mut text, id| {
            text.push_str(id);
            text.push('\n');
            text
        },
    );
    if kept == saved {
        return Ok(());
    }
    let partial = record.with_extension("txt.partial");
    std::fs::write(&partial, kept)?;
    std::fs::rename(&partial, &record)
}

fn valid_file(file: &str) -> bool {
    valid_name(file) && file.ends_with(".mmc")
}

pub async fn list(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    let Some(dir) = app.servers.folder(&name).await else {
        return error(StatusCode::NOT_FOUND, format!("no server named {name}"));
    };
    let mods = dir.join("mods");
    let found = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&mods).into_iter().flatten().flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if !valid_file(&file) {
                continue;
            }
            let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let json = std::fs::File::open(entry.path()).ok().and_then(mod_json);
            out.push(ModFile {
                file,
                id: json.as_ref().and_then(|j| j.id.clone()),
                version: json.and_then(|j| j.version),
                bytes,
            });
        }
        out.sort_by(|a, b| a.file.cmp(&b.file));
        out
    })
    .await
    .unwrap_or_default();
    Json(found).into_response()
}

pub async fn put(
    State(app): State<Arc<App>>,
    UrlPath((name, file)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    if !valid_file(&file) {
        return error(StatusCode::BAD_REQUEST, format!("bad mod file {file:?}"));
    }
    let Some(json) = mod_json(std::io::Cursor::new(&body[..])) else {
        return error(
            StatusCode::BAD_REQUEST,
            format!("{file} isn't a mod: no mod.json inside"),
        );
    };
    if let Err((status, message)) = crate::backups::before_change(&app, &name).await {
        return error(status, message);
    }
    let result = app
        .servers
        .with_stopped(&name, async |dir: &Path| {
            let mods = dir.join("mods");
            tokio::fs::create_dir_all(&mods).await?;
            let partial = mods.join(format!(".{file}.partial"));
            tokio::fs::write(&partial, &body).await?;
            tokio::fs::rename(&partial, mods.join(&file)).await?;
            // An upload replaces any other file of the same mod, or the server would load
            // whichever sorts first.
            let (Some(id), kept) = (json.id, file.clone()) else {
                return Ok(());
            };
            tokio::task::spawn_blocking(move || remove_same_id(&mods, &id, &kept))
                .await
                .map_err(io::Error::other)?
        })
        .await;
    match result {
        Ok(()) => {
            info!("{name}: added {file}");
            StatusCode::NO_CONTENT.into_response()
        }
        Err((status, message)) => error(status, message),
    }
}

/// Removes every mod file in `mods` other than `kept` whose `mod.json` id is `id`.
fn remove_same_id(mods: &Path, id: &str, kept: &str) -> io::Result<()> {
    for entry in std::fs::read_dir(mods)?.flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if file == kept || !valid_file(&file) {
            continue;
        }
        let same = std::fs::File::open(entry.path())
            .ok()
            .and_then(mod_json)
            .and_then(|j| j.id)
            .is_some_and(|other| other == id);
        if same {
            std::fs::remove_file(entry.path())?;
            info!("removed {file}: replaced by {kept} (same mod id {id})");
        }
    }
    Ok(())
}

pub async fn delete(
    State(app): State<Arc<App>>,
    UrlPath((name, file)): UrlPath<(String, String)>,
) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    if !valid_file(&file) {
        return error(StatusCode::BAD_REQUEST, format!("bad mod file {file:?}"));
    }
    if let Err((status, message)) = crate::backups::before_change(&app, &name).await {
        return error(status, message);
    }
    let result = app
        .servers
        .with_stopped(&name, async |dir: &Path| {
            let mods = dir.join("mods");
            match tokio::fs::remove_file(mods.join(&file)).await {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                other => other?,
            }
            let dir = dir.to_owned();
            if let Err(e) = tokio::task::spawn_blocking(move || forget_removed(&dir)).await? {
                warn!("could not update the world's mod record: {e}");
            }
            Ok(())
        })
        .await;
    match result {
        Ok(()) => {
            info!("{name}: removed {file}");
            StatusCode::NO_CONTENT.into_response()
        }
        Err((status, message)) => error(status, message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_mod(path: &Path, id: &str) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        zip.start_file(
            "mod.json",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(format!(r#"{{"id":"{id}"}}"#).as_bytes())
            .unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn an_upload_replaces_older_files_of_the_same_mod() {
        let mods = std::env::temp_dir().join(format!("mmc-agent-mods-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&mods);
        std::fs::create_dir_all(&mods).unwrap();
        write_mod(&mods.join("counter-1.1.mmc"), "counter");
        write_mod(&mods.join("counter.mmc"), "counter");
        write_mod(&mods.join("other.mmc"), "other");

        remove_same_id(&mods, "counter", "counter.mmc").unwrap();

        assert!(!mods.join("counter-1.1.mmc").exists());
        assert!(mods.join("counter.mmc").exists());
        assert!(mods.join("other.mmc").exists());
        let _ = std::fs::remove_dir_all(&mods);
    }
}
