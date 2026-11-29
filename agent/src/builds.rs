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
    body::Bytes,
    extract::{Path as UrlPath, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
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
    body: Bytes,
) -> Response {
    if !crate::servers::valid_name(&id) {
        return (StatusCode::BAD_REQUEST, format!("bad build id {id:?}")).into_response();
    }
    match tokio::task::spawn_blocking(move || store(&root(), &id, &body)).await {
        Ok(response) => response.into_response(),
        Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    }
}

fn store(root: &Path, id: &str, body: &[u8]) -> (StatusCode, String) {
    let dir = root.join(id);
    if describe_sync(&dir).is_some() {
        return (StatusCode::OK, "already uploaded".into());
    }
    let stage = match Stage::new(root) {
        Ok(stage) => stage,
        Err(err) => return (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    if let Err(err) = unpack(body, &stage.0) {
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

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn unpack(bytes: &[u8], dir: &Path) -> Result<(), String> {
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("not a zip: {e}"))?;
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
        let mut data = Vec::new();
        // Bound what one zip can expand to, whatever its headers claim.
        let limit = (MAX_UPLOAD as u64 * 4).saturating_sub(total);
        entry
            .by_ref()
            .take(limit + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        total += data.len() as u64;
        if total > MAX_UPLOAD as u64 * 4 {
            return Err("unpacks too large".into());
        }
        std::fs::write(&path, &data).map_err(|e| e.to_string())?;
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
mod tests {
    use super::*;
    use std::{io::Write, sync::Barrier};

    fn archive(version: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("pack.lock", options).unwrap();
        write!(zip, "[pack]\nid = \"example\"\nversion = {version:?}\n").unwrap();
        zip.start_file(
            format!("pack-example{}", std::env::consts::EXE_SUFFIX),
            options,
        )
        .unwrap();
        zip.write_all(version.as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn staging_is_private_and_cleaned_up() {
        let root = Stage::new(&std::env::temp_dir()).unwrap();
        let first = Stage::new(&root.0).unwrap();
        let second = Stage::new(&root.0).unwrap();
        assert_ne!(first.0, second.0);
        let first_path = first.0.clone();
        fs::write(first.0.join("marker"), "first").unwrap();
        unpack(&archive("second"), &second.0).unwrap();
        drop(second);
        assert_eq!(fs::read_to_string(first.0.join("marker")).unwrap(), "first");
        drop(first);
        assert!(!first_path.exists());
    }

    #[test]
    fn concurrent_duplicate_upload_preserves_winner() {
        let root = Stage::new(&std::env::temp_dir()).unwrap();
        let barrier = Barrier::new(2);
        let first = archive("first");
        let second = archive("second");
        let alias = if cfg!(windows) { "BUILD" } else { "build" };
        let (a, b) = std::thread::scope(|scope| {
            let a = scope.spawn(|| {
                barrier.wait();
                store(&root.0, "build", &first).0
            });
            let b = scope.spawn(|| {
                barrier.wait();
                store(&root.0, alias, &second).0
            });
            (a.join().unwrap(), b.join().unwrap())
        });
        let winner = match (a, b) {
            (StatusCode::CREATED, StatusCode::OK) => "first",
            (StatusCode::OK, StatusCode::CREATED) => "second",
            other => panic!("expected one successful publication: {other:?}"),
        };
        let (_, version, exe) = describe_sync(&root.0.join("build")).unwrap();
        assert_eq!(version, winner);
        assert_eq!(fs::read_to_string(&exe).unwrap(), winner);
        assert_eq!(store(&root.0, "build", b"invalid zip").0, StatusCode::OK);
        assert_eq!(fs::read_to_string(&exe).unwrap(), winner);
        assert_eq!(
            store(&root.0, "failed", b"invalid zip").0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
    }
}
