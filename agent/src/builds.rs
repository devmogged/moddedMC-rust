//! Pack builds pushed by the app (`moddedmc-pack` output, zipped): `~/.moddedmc/builds/<id>/`
//! holds `pack-<pack>[.exe]`, `mods/*.mmc` and `pack.lock`. Servers run a build in place.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use axum::{
    Json,
    body::Body,
    extract::{Path as UrlPath, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tracing::info;

use crate::App;

/// A pack server binary is tens of MB; this leaves room for a big pack's mods.
pub const MAX_UPLOAD: usize = 1 << 30;
/// Most files one build may unpack, so a hostile zip can't fill the disk with entries.
const MAX_ENTRIES: usize = 4096;

// Only publication is serialized, including filesystem aliases of the same build ID.
static PUBLISH: Mutex<()> = Mutex::new(());
static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);

pub fn root() -> PathBuf {
    crate::config::home().join("builds")
}

/// Removes builds no server runs from, keeping the newest older one for rollback and any from
/// the last 10 minutes. Servers run
/// their `exe` straight from `builds/<id>/`, so a build a `server.json` points at stays.
pub fn prune(root: &Path, servers: &Path) -> std::io::Result<()> {
    let exes: Vec<PathBuf> = fs::read_dir(servers)?
        .flatten()
        .filter_map(|server| fs::read(server.path().join("server.json")).ok())
        .filter_map(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .filter_map(|json| json["exe"].as_str().map(PathBuf::from))
        .collect();
    let _publish = PUBLISH.lock().unwrap_or_else(|err| err.into_inner());
    let mut unused: Vec<(std::time::SystemTime, PathBuf)> = fs::read_dir(root)?
        .flatten()
        .filter(|build| !build.file_name().to_string_lossy().starts_with('.'))
        .filter(|build| !exes.iter().any(|exe| exe.starts_with(build.path())))
        .filter_map(|build| Some((build.metadata().ok()?.modified().ok()?, build.path())))
        .collect();
    unused.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    // A build uploaded in the last few minutes may be mid-deploy to another server.
    let recent = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
    for (_, build) in unused.into_iter().filter(|(at, _)| *at < recent).skip(1) {
        fs::remove_dir_all(&build)?;
        tracing::info!("removed unused build {}", build.display());
    }
    Ok(())
}

#[derive(Serialize)]
pub struct BuildInfo {
    id: String,
    pack: String,
    version: String,
}

#[derive(Deserialize)]
struct Lock {
    pack: LockPack,
}

#[derive(Deserialize)]
struct LockPack {
    id: String,
    version: String,
}

/// The pack id and version a build's `pack.lock` names, and its server binary.
pub async fn describe(dir: &Path) -> Option<(String, String, PathBuf)> {
    let dir = dir.to_path_buf();
    tokio::task::spawn_blocking(move || describe_sync(&dir))
        .await
        .ok()
        .flatten()
}

fn describe_sync(dir: &Path) -> Option<(String, String, PathBuf)> {
    let text = fs::read_to_string(dir.join("pack.lock")).ok()?;
    let lock: Lock = toml::from_str(&text).ok()?;
    let exe = dir.join(format!(
        "pack-{}{}",
        lock.pack.id,
        std::env::consts::EXE_SUFFIX
    ));
    exe.try_exists()
        .unwrap_or(false)
        .then_some((lock.pack.id, lock.pack.version, exe))
}

pub async fn list() -> Json<Vec<BuildInfo>> {
    let mut out = Vec::new();
    if let Ok(mut dir) = tokio::fs::read_dir(root()).await {
        while let Ok(Some(entry)) = dir.next_entry().await {
            let id = entry.file_name().to_string_lossy().into_owned();
            if !crate::servers::valid_name(&id) {
                continue;
            }
            if let Some((pack, version, _)) = describe(&entry.path()).await {
                out.push(BuildInfo { id, pack, version });
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Json(out)
}

pub async fn upload(
    State(_app): State<Arc<App>>,
    UrlPath(id): UrlPath<String>,
    body: Body,
) -> Response {
    if !crate::servers::valid_name(&id) {
        return (StatusCode::BAD_REQUEST, format!("bad build id {id:?}")).into_response();
    }
    let stage = match Stage::new(&root()) {
        Ok(stage) => stage,
        Err(err) => return (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    };
    // Streamed to disk: a build is up to 1 GiB, more than a Pi can hold in memory.
    if let Err(response) = receive(body, &stage.zip()).await {
        return response.into_response();
    }
    match tokio::task::spawn_blocking(move || store(&root(), &id, &stage)).await {
        Ok(response) => response.into_response(),
        Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    }
}

async fn receive(body: Body, path: &Path) -> Result<(), (StatusCode, String)> {
    let internal = |e: std::io::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    let mut file = tokio::fs::File::create(path).await.map_err(internal)?;
    let mut stream = body.into_data_stream();
    let mut total = 0usize;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        if chunk.len() > MAX_UPLOAD - total {
            return Err((StatusCode::PAYLOAD_TOO_LARGE, "build exceeds 1 GiB".into()));
        }
        total += chunk.len();
        file.write_all(&chunk).await.map_err(internal)?;
    }
    file.flush().await.map_err(internal)
}

fn store(root: &Path, id: &str, stage: &Stage) -> (StatusCode, String) {
    let dir = root.join(id);
    if describe_sync(&dir).is_some() {
        return (StatusCode::OK, "already uploaded".into());
    }
    let zip = match fs::File::open(stage.zip()) {
        Ok(zip) => zip,
        Err(err) => return (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    if let Err(err) = unpack(std::io::BufReader::new(zip), &stage.0) {
        return (StatusCode::BAD_REQUEST, err);
    }
    if describe_sync(&stage.0).is_none() {
        return (
            StatusCode::BAD_REQUEST,
            "not a pack build: needs pack.lock and its pack server".into(),
        );
    }
    let _publish = PUBLISH.lock().unwrap_or_else(|err| err.into_inner());
    // Another upload may have published this ID while we were unpacking.
    if describe_sync(&dir).is_some() {
        return (StatusCode::OK, "already uploaded".into());
    }
    if let Err(err) = fs::remove_dir_all(&dir)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        return (StatusCode::INTERNAL_SERVER_ERROR, err.to_string());
    }
    if let Err(err) = fs::rename(&stage.0, &dir) {
        return (StatusCode::INTERNAL_SERVER_ERROR, err.to_string());
    }
    info!("received build {id}");
    (StatusCode::CREATED, String::new())
}

/// Own a private staging directory until publication or failure.
struct Stage(PathBuf);

impl Stage {
    fn new(root: &Path) -> std::io::Result<Self> {
        fs::create_dir_all(root)?;
        loop {
            let seq = NEXT_STAGE.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!(".upload-{}-{seq}.partial", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
    }
}

impl Stage {
    /// The uploaded zip, beside the folder it unpacks into.
    fn zip(&self) -> PathBuf {
        self.0.with_extension("zip")
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_file(self.zip());
    }
}

fn unpack(zip: impl Read + std::io::Seek, dir: &Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(zip).map_err(|e| format!("not a zip: {e}"))?;
    if archive.len() > MAX_ENTRIES {
        return Err(format!("more than {MAX_ENTRIES} files"));
    }
    let mut total = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        // `enclosed_name` rejects absolute paths and `..`, so nothing lands outside `dir`.
        let Some(relative) = entry.enclosed_name() else {
            return Err(format!("unsafe path {:?}", entry.name()));
        };
        let path = dir.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        // Bound what one zip can expand to, whatever its headers claim; copied, never held whole.
        let limit = (MAX_UPLOAD as u64 * 4).saturating_sub(total);
        let mut out = fs::File::create(&path).map_err(|e| e.to_string())?;
        total += std::io::copy(&mut entry.by_ref().take(limit + 1), &mut out)
            .map_err(|e| e.to_string())?;
        if total > MAX_UPLOAD as u64 * 4 {
            return Err("unpacks too large".into());
        }
        #[cfg(unix)]
        if path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("pack-"))
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod unpack_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn unpack_streams_entries_from_a_file() {
        let base = std::env::temp_dir().join(format!("mmc-agent-unpack-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let zip_path = base.join("build.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("mods/a.mmc", options).unwrap();
        zip.write_all(&[7; 100_000]).unwrap();
        zip.finish().unwrap();

        let out = base.join("out");
        fs::create_dir_all(&out).unwrap();
        unpack(
            std::io::BufReader::new(fs::File::open(&zip_path).unwrap()),
            &out,
        )
        .unwrap();

        assert_eq!(fs::read(out.join("mods/a.mmc")).unwrap(), vec![7; 100_000]);
        let _ = fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod prune_tests {
    use super::*;

    fn open_dir(path: &Path) -> fs::File {
        let mut options = fs::OpenOptions::new();
        #[cfg(windows)]
        {
            // FILE_FLAG_BACKUP_SEMANTICS: needed to open a directory.
            std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0200_0000);
            options.write(true);
        }
        #[cfg(not(windows))]
        options.read(true);
        options.open(path).unwrap()
    }

    #[test]
    fn prune_keeps_used_and_newest_unused_builds() {
        let base = std::env::temp_dir().join(format!("mmc-agent-builds-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, servers) = (base.join("builds"), base.join("servers"));
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for (id, age) in [("used", 4), ("oldest", 3), ("older", 2), ("rollback", 1)] {
            fs::create_dir_all(root.join(id)).unwrap();
            let at = old - std::time::Duration::from_secs(age * 60);
            open_dir(&root.join(id)).set_modified(at).unwrap();
        }
        fs::create_dir_all(root.join("fresh")).unwrap();
        fs::create_dir_all(servers.join("a")).unwrap();
        let exe = root.join("used").join("server.exe");
        fs::write(
            servers.join("a/server.json"),
            serde_json::json!({ "exe": exe }).to_string(),
        )
        .unwrap();

        prune(&root, &servers).unwrap();

        let mut left: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["fresh", "rollback", "used"]);
        let _ = fs::remove_dir_all(&base);
    }
}
