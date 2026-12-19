//! Snapshots of a server folder (docs/DEVICES.md, "Backups"). Files are cut into
//! content-defined chunks (FastCDC), and each chunk is stored once under its SHA-256, compressed
//! with zstd, in a store all servers share. A snapshot is a manifest of chunk lists, so it costs
//! only the chunks that no earlier snapshot has.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::{Path as UrlPath, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;
use tracing::{info, warn};

use crate::{
    App,
    servers::{bad_name, error, server_key, valid_name},
};

/// Chunk sizes: small enough that a changed region of a world file costs little, large enough
/// that a big world doesn't turn into millions of blobs.
const MIN_CHUNK: usize = 16 << 10;
const AVG_CHUNK: usize = 64 << 10;
const MAX_CHUNK: usize = 256 << 10;
const ZSTD_LEVEL: i32 = 3;
/// How long a running server gets to finish `save-all flush`.
const SAVE_TIMEOUT: Duration = Duration::from_secs(120);
/// How often the agent checks whether a scheduled backup is due.
const SCHEDULE_TICK: Duration = Duration::from_secs(60);
const MAX_EVERY_MINUTES: u32 = 7 * 24 * 60;
const MAX_KEEP: u32 = 1000;
/// Pre-change snapshots kept per server; a marketplace install can take several at once.
const PRE_CHANGE_KEEP: usize = 10;

/// Taking and restoring snapshots read and add blobs; garbage collection removes the ones no
/// manifest names yet, so it must not run while a snapshot is half written.
static STORE: RwLock<()> = RwLock::const_new(());
static TEMP_ID: AtomicU64 = AtomicU64::new(0);
/// Serializes the final existence check and rename, not compression or writing.
static PUBLISH: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Servers with a backup, restore, or other exclusive operation in progress.
static BUSY: std::sync::Mutex<BTreeSet<String>> = std::sync::Mutex::new(BTreeSet::new());
// A failed backup may mean the disk is full; still report the result if the
// schedules file cannot be updated.
static LAST_RESULTS: std::sync::Mutex<BTreeMap<String, ScheduleRecord>> =
    std::sync::Mutex::new(BTreeMap::new());

pub struct Busy(String);

impl Busy {
    pub fn claim(server: &str) -> Result<Self, (StatusCode, String)> {
        let mut busy = BUSY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let key = server_key(server);
        if busy.insert(key.clone()) {
            Ok(Self(key))
        } else {
            Err((
                StatusCode::CONFLICT,
                format!("another operation on {server} is already running"),
            ))
        }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
    }
}

/// Not part of a server's state: logs, live stats, lock and temporary files.
fn skipped(relative: &Path) -> bool {
    let mut parts = relative.components();
    let first = parts.next().map(|c| c.as_os_str().to_string_lossy());
    let name = relative.file_name().map(|n| n.to_string_lossy());
    matches!(first.as_deref(), Some("logs"))
        || matches!(name.as_deref(), Some("stats.json" | "session.lock"))
        || name.is_some_and(|n| n.starts_with('.') || n.ends_with(".partial"))
}

fn root() -> PathBuf {
    crate::config::home().join("backups")
}

fn blob_path(hash: &str) -> PathBuf {
    root()
        .join("blobs")
        .join(&hash[..2])
        .join(format!("{hash}.zst"))
}

fn snapshots_dir(server: &str) -> PathBuf {
    root().join("snapshots").join(server)
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    created: u64,
    files: Vec<FileEntry>,
    /// Size of the backed-up files.
    bytes: u64,
    /// What this snapshot added to the store, compressed.
    stored: u64,
    /// Taken by the schedule, so retention may remove it.
    #[serde(default)]
    scheduled: bool,
    /// Taken before a content change; only the newest `PRE_CHANGE_KEEP` stay.
    #[serde(default)]
    pre_change: bool,
}

#[derive(Serialize, Deserialize)]
struct FileEntry {
    /// Relative to the server folder, `/`-separated.
    path: String,
    size: u64,
    chunks: Vec<String>,
}

#[derive(Serialize)]
pub struct Snapshot {
    id: String,
    created: u64,
    files: usize,
    bytes: u64,
    stored: u64,
    scheduled: bool,
    pre_change: bool,
}

impl Snapshot {
    fn new(id: String, m: &Manifest) -> Self {
        Self {
            id,
            created: m.created,
            files: m.files.len(),
            bytes: m.bytes,
            stored: m.stored,
            scheduled: m.scheduled,
            pre_change: m.pre_change,
        }
    }
}

/// When a server is backed up on its own, and how many of those backups stay.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    every_minutes: u32,
    keep: u32,
}

#[derive(Serialize, Deserialize, Clone)]
struct ScheduleRecord {
    #[serde(flatten)]
    schedule: Schedule,
    #[serde(default)]
    last_run: Option<String>,
    #[serde(default)]
    last_error: Option<String>,
}

impl ScheduleRecord {
    fn new(schedule: Schedule) -> Self {
        Self {
            schedule,
            last_run: None,
            last_error: None,
        }
    }

    fn record(&mut self, timestamp: u64, error: Option<String>) {
        self.last_run = Some(rfc3339(timestamp));
        self.last_error = error;
    }
}

// Convert Unix seconds to UTC without a new dependency. Gregorian leap days are
// counted before converting the day of the year to its month and day.
fn rfc3339(timestamp: u64) -> String {
    let mut days = timestamp / 86400;
    let seconds = timestamp % 86400;
    let mut year = 1970;
    let leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let months = [
        31,
        28 + u64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 1;
    for length in months {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!(
        "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}Z",
        days + 1,
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn schedules_path() -> PathBuf {
    root().join("schedules.json")
}

/// Read-only view for the scheduler and the app: a damaged file reads as empty, untouched,
/// until a writer sets it aside.
fn read_schedules() -> BTreeMap<String, ScheduleRecord> {
    load_schedules().unwrap_or_else(|err| {
        warn!("{}: {err}", schedules_path().display());
        BTreeMap::new()
    })
}

fn load_schedules() -> std::io::Result<BTreeMap<String, ScheduleRecord>> {
    match std::fs::read(schedules_path()) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e),
    }
}

/// For writers holding `STORE`'s write lock. A damaged file is first moved to a name of its own,
/// so the write that follows cannot erase it; if that move fails, nothing is written.
fn read_schedules_for_update() -> std::io::Result<BTreeMap<String, ScheduleRecord>> {
    match load_schedules() {
        Err(err) if err.kind() == std::io::ErrorKind::InvalidData => {
            let path = schedules_path();
            let kept = path.with_extension(format!("json.bad-{}", now()));
            if kept.exists() {
                return Err(std::io::Error::other(format!(
                    "{} already exists",
                    kept.display()
                )));
            }
            std::fs::rename(&path, &kept)?;
            warn!("{}: {err}; kept as {}", path.display(), kept.display());
            Ok(BTreeMap::new())
        }
        other => other,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Every file under `dir` that belongs in a snapshot, relative and sorted.
fn walk(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(relative) = stack.pop() {
        for entry in std::fs::read_dir(dir.join(&relative))? {
            let entry = entry?;
            let path = relative.join(entry.file_name());
            if skipped(&path) {
                continue;
            }
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                // A linked world would otherwise be left out without a word.
                return Err(std::io::Error::other(format!(
                    "{} is a link; backups cannot follow it. Move the real folder into the server folder",
                    path.display()
                )));
            } else if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file() {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Writes a blob unless the store has it; returns the compressed bytes written.
fn store_chunk(hash: &str, data: &[u8]) -> std::io::Result<u64> {
    let path = blob_path(hash);
    store_chunk_at(&path, data)
}

fn store_chunk_at(path: &Path, data: &[u8]) -> std::io::Result<u64> {
    if path.exists() {
        return Ok(0);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let compressed = zstd::bulk::compress(data, ZSTD_LEVEL)?;
    let (partial, mut file) = loop {
        let partial = path.with_extension(format!(
            "{}-{}.partial",
            std::process::id(),
            TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)
        {
            Ok(file) => break (partial, file),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    };
    let written = file.write_all(&compressed);
    drop(file);
    let result = written.and_then(|()| {
        let _publish = PUBLISH
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if path.try_exists()? {
            return Ok(0);
        }
        std::fs::rename(&partial, path)?;
        Ok(compressed.len() as u64)
    });
    if partial.exists() {
        std::fs::remove_file(&partial)?;
    }
    result
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn take(dir: &Path, scheduled: bool) -> std::io::Result<Manifest> {
    let mut manifest = Manifest {
        created: now(),
        files: Vec::new(),
        bytes: 0,
        stored: 0,
        scheduled,
        pre_change: false,
    };
    for relative in walk(dir)? {
        let file = std::fs::File::open(dir.join(&relative))?;
        let mut entry = FileEntry {
            path: relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
            size: 0,
            chunks: Vec::new(),
        };
        for chunk in fastcdc::v2020::StreamCDC::new(file, MIN_CHUNK, AVG_CHUNK, MAX_CHUNK) {
            let chunk = chunk.map_err(std::io::Error::other)?;
            let hash = hex(&Sha256::digest(&chunk.data));
            manifest.stored += store_chunk(&hash, &chunk.data)?;
            entry.size += chunk.length as u64;
            entry.chunks.push(hash);
        }
        manifest.bytes += entry.size;
        manifest.files.push(entry);
    }
    Ok(manifest)
}

/// A manifest path as a safe relative path: no roots, no `..`.
fn relative_path(path: &str) -> Option<PathBuf> {
    let path = PathBuf::from(path);
    path.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then_some(path)
}

/// Puts the folder back as the manifest has it: rewrites changed files and removes files the
/// snapshot didn't have (outside the skipped ones).
fn restore(dir: &Path, manifest: &Manifest) -> std::io::Result<()> {
    restore_from(dir, manifest, blob_path)
}

fn restore_from(
    dir: &Path,
    manifest: &Manifest,
    blob: impl Fn(&str) -> PathBuf,
) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let bad = |what: String| Error::new(ErrorKind::InvalidData, what);
    // Keep both trees on the same filesystem as the live files. walk() ignores this directory.
    let scratch = loop {
        let path = dir.join(format!(
            ".restore-{}-{}",
            std::process::id(),
            TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::create_dir(&path) {
            Ok(()) => break path,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    };
    let staged = scratch.join("staged");
    let previous = scratch.join("previous");
    let mut preserve = false;
    let result = (|| {
        let mut files = Vec::new();
        for entry in &manifest.files {
            let relative = relative_path(&entry.path)
                .filter(|p| !p.as_os_str().is_empty() && !p.ancestors().any(skipped))
                .ok_or_else(|| bad(format!("bad path {}", entry.path)))?;
            let target = staged.join(&relative);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out = std::io::BufWriter::new(
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)?,
            );
            let mut size = 0;
            for hash in &entry.chunks {
                if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(bad(format!("bad chunk id {hash}")));
                }
                let mut compressed = Vec::new();
                std::fs::File::open(blob(hash))?.read_to_end(&mut compressed)?;
                let data = zstd::bulk::decompress(&compressed, MAX_CHUNK)?;
                if hex(&Sha256::digest(&data)) != *hash {
                    return Err(bad(format!("chunk {hash} is damaged")));
                }
                out.write_all(&data)?;
                size += data.len() as u64;
            }
            if size != entry.size {
                return Err(bad(format!("wrong size for {}", entry.path)));
            }
            out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            files.push(relative);
        }

        let originals = walk(dir)?;
        let mut moved = Vec::new();
        let mut installed = Vec::new();
        let mut created_dirs = Vec::new();
        let commit = (|| {
            // Save every live file, including those absent from the snapshot.
            for relative in &originals {
                let old = previous.join(relative);
                if let Some(parent) = old.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::rename(dir.join(relative), &old)?;
                moved.push(relative);
            }
            for relative in &files {
                let target = dir.join(relative);
                let mut parent = dir.to_path_buf();
                for component in relative
                    .components()
                    .take(relative.components().count() - 1)
                {
                    parent.push(component);
                    match std::fs::symlink_metadata(&parent) {
                        Ok(meta) if meta.file_type().is_dir() => {}
                        Ok(_) => return Err(bad(format!("not a directory: {}", parent.display()))),
                        Err(err) if err.kind() == ErrorKind::NotFound => {
                            std::fs::create_dir(&parent)?;
                            created_dirs.push(parent.clone());
                        }
                        Err(err) => return Err(err),
                    }
                }
                match std::fs::symlink_metadata(&target) {
                    Ok(_) => {
                        return Err(bad(format!("restore target exists: {}", target.display())));
                    }
                    Err(err) if err.kind() == ErrorKind::NotFound => {}
                    Err(err) => return Err(err),
                }
                std::fs::rename(staged.join(relative), &target)?;
                installed.push(target);
            }
            Ok(())
        })();
        if let Err(err) = commit {
            let mut rollback_error = None;
            for target in installed.into_iter().rev() {
                if let Err(err) = std::fs::remove_file(target) {
                    rollback_error = Some(err);
                }
            }
            for parent in created_dirs.into_iter().rev() {
                if let Err(err) = std::fs::remove_dir(parent) {
                    rollback_error = Some(err);
                }
            }
            for relative in moved.into_iter().rev() {
                if let Err(err) = std::fs::rename(previous.join(relative), dir.join(relative)) {
                    rollback_error = Some(err);
                }
            }
            if let Some(rollback_error) = rollback_error {
                preserve = true;
                return Err(Error::other(format!(
                    "restore failed: {err}; rollback failed: {rollback_error}; original files retained in {}",
                    previous.display()
                )));
            }
            return Err(err);
        }
        Ok(())
    })();
    if !preserve && let Err(err) = std::fs::remove_dir_all(&scratch) {
        warn!(
            "could not remove restore staging folder {}: {err}",
            scratch.display()
        );
    }
    result
}

fn read_manifest(server: &str, id: &str) -> Option<Manifest> {
    let bytes = std::fs::read(snapshots_dir(server).join(format!("{id}.json"))).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Removes blobs no snapshot of any server refers to.
fn collect_garbage() -> std::io::Result<u64> {
    let mut used = HashSet::new();
    let mut damaged = false;
    for server in std::fs::read_dir(root().join("snapshots"))?.flatten() {
        for snapshot in std::fs::read_dir(server.path())?.flatten() {
            let file = snapshot.file_name().to_string_lossy().into_owned();
            if file.ends_with(".partial") {
                // Callers hold the store's write lock, so no publication is in flight.
                std::fs::remove_file(snapshot.path())?;
                continue;
            }
            if !file.ends_with(".json") {
                continue;
            }
            let bytes = std::fs::read(snapshot.path())?;
            match serde_json::from_slice::<Manifest>(&bytes) {
                Ok(manifest) => used.extend(manifest.files.into_iter().flat_map(|f| f.chunks)),
                Err(err) => {
                    // Set it aside so it stops blocking every server, and free nothing this pass:
                    // its blobs are unknown.
                    let kept = snapshot.path().with_extension("json.bad");
                    std::fs::rename(snapshot.path(), &kept)?;
                    warn!(
                        "{}: {err}; kept as {}",
                        snapshot.path().display(),
                        kept.display()
                    );
                    damaged = true;
                }
            }
        }
    }
    if damaged {
        return Ok(0);
    }
    let mut freed = 0;
    for prefix in std::fs::read_dir(root().join("blobs"))?.flatten() {
        for blob in std::fs::read_dir(prefix.path())?.flatten() {
            let name = blob.file_name().to_string_lossy().into_owned();
            let hash = name.trim_end_matches(".zst");
            if !used.contains(hash) {
                freed += blob.metadata().map_or(0, |m| m.len());
                std::fs::remove_file(blob.path())?;
            }
        }
    }
    Ok(freed)
}

fn internal(err: impl std::fmt::Display) -> Response {
    error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
}

/// Every snapshot of a server, newest first.
fn snapshots(server: &str) -> Vec<Snapshot> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(snapshots_dir(server))
        .into_iter()
        .flatten()
        .flatten()
    {
        let file = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = file.strip_suffix(".json") else {
            continue;
        };
        if let Some(m) = read_manifest(server, id) {
            out.push(Snapshot::new(id.to_string(), &m));
        }
    }
    out.sort_by(|a, b| b.created.cmp(&a.created).then(b.id.cmp(&a.id)));
    out
}

pub async fn list(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    if app.servers.folder(&name).await.is_none() {
        return error(StatusCode::NOT_FOUND, format!("no server named {name}"));
    }
    let found = tokio::task::spawn_blocking(move || snapshots(&name))
        .await
        .unwrap_or_default();
    Json(found).into_response()
}

fn internal_error(err: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
}

/// The operation owns its guards and cleanup even if its HTTP caller is dropped.
async fn owned_operation<T: Send + 'static>(
    operation: impl std::future::Future<Output = Result<T, (StatusCode, String)>> + Send + 'static,
) -> Result<T, (StatusCode, String)> {
    tokio::spawn(operation).await.map_err(internal_error)?
}

/// Snapshots a stopped server before its content changes, as PRODUCT.md promises. A failed
/// snapshot stops the change, so nothing is replaced without a way back.
pub async fn before_change(app: &Arc<App>, name: &str) -> Result<(), (StatusCode, String)> {
    if app.servers.is_running(name).await {
        return Err((StatusCode::CONFLICT, format!("stop {name} first")));
    }
    let (app, owned) = (app.clone(), name.to_owned());
    let snapshot = owned_operation(async move {
        let _busy = Busy::claim(&owned)?;
        back_up_claimed(&app, &owned, false, true).await
    })
    .await?;
    info!("{name}: backup {} before changing its content", snapshot.id);
    prune_pre_change(name).await;
    Ok(())
}

/// Removes all but the newest `PRE_CHANGE_KEEP` pre-change snapshots. Failure only costs disk.
async fn prune_pre_change(name: &str) {
    let server = name.to_owned();
    let old: Vec<String> = tokio::task::spawn_blocking(move || {
        snapshots(&server)
            .into_iter()
            .filter(|s| s.pre_change)
            .skip(PRE_CHANGE_KEEP)
            .map(|s| s.id)
            .collect()
    })
    .await
    .unwrap_or_default();
    if !old.is_empty()
        && let Err(err) = remove(name.to_owned(), old).await
    {
        warn!("{name}: pruning pre-change backups: {err}");
    }
}

/// Takes a snapshot. A running server saves first and doesn't write while the files are read.
async fn back_up(app: &App, name: &str, scheduled: bool) -> Result<Snapshot, (StatusCode, String)> {
    let _busy = Busy::claim(name)?;
    back_up_claimed(app, name, scheduled, false).await
}

/// Caller holds the server's Busy guard throughout the backup and subsequent change.
pub async fn before_change_claimed(
    app: &App,
    name: &str,
    busy: &Busy,
) -> Result<(), (StatusCode, String)> {
    debug_assert_eq!(busy.0, server_key(name));
    if app.servers.is_running(name).await {
        return Err((StatusCode::CONFLICT, format!("stop {name} first")));
    }
    let snapshot = back_up_claimed(app, name, false, true).await?;
    info!("{name}: backup {} before changing its content", snapshot.id);
    prune_pre_change(name).await;
    Ok(())
}

async fn back_up_claimed(
    app: &App,
    name: &str,
    scheduled: bool,
    pre_change: bool,
) -> Result<Snapshot, (StatusCode, String)> {
    let dir = app
        .servers
        .folder(name)
        .await
        .ok_or((StatusCode::NOT_FOUND, format!("no server named {name}")))?;
    let running = app.servers.is_running(name).await;
    if running {
        app.servers.command(name, "save-off").await?;
        let saved = app
            .servers
            .command_until(name, "save-all flush", "Saved the game", SAVE_TIMEOUT)
            .await;
        if let Err(err) = saved {
            let _ = app.servers.command(name, "save-on").await;
            return Err(err);
        }
    }
    let store = STORE.read().await;
    let taken = tokio::task::spawn_blocking(move || take(&dir, scheduled)).await;
    if running {
        let _ = app.servers.command(name, "save-on").await;
    }
    let mut manifest = taken.map_err(internal_error)?.map_err(internal_error)?;
    manifest.pre_change = pre_change;
    let server = name.to_string();
    let snapshot = tokio::task::spawn_blocking(move || {
        let dir = snapshots_dir(&server);
        std::fs::create_dir_all(&dir)?;
        let mut id = manifest.created.to_string();
        let mut n = 1;
        while dir.join(format!("{id}.json")).exists() {
            n += 1;
            id = format!("{}-{n}", manifest.created);
        }
        let json = serde_json::to_vec_pretty(&manifest).map_err(std::io::Error::other)?;
        let partial = dir.join(format!(".{id}.partial"));
        let mut file = std::fs::File::create(&partial)?;
        file.write_all(&json)?;
        // A power cut must not leave a committed but empty manifest.
        file.sync_all()?;
        drop(file);
        std::fs::rename(&partial, dir.join(format!("{id}.json")))?;
        Ok::<_, std::io::Error>(Snapshot::new(id, &manifest))
    })
    .await
    .map_err(internal_error)?
    .map_err(internal_error)?;
    drop(store);
    info!(
        "{name}: backup {} ({} files, {} bytes, {} new)",
        snapshot.id, snapshot.files, snapshot.bytes, snapshot.stored
    );
    Ok(snapshot)
}

pub async fn create(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    match owned_operation(async move { back_up(&app, &name, false).await }).await {
        Ok(snapshot) => (StatusCode::CREATED, Json(snapshot)).into_response(),
        Err((status, message)) => error(status, message),
    }
}

pub async fn restore_one(
    State(app): State<Arc<App>>,
    UrlPath((name, id)): UrlPath<(String, String)>,
) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    if !valid_name(&id) {
        return error(StatusCode::BAD_REQUEST, format!("bad backup id {id:?}"));
    }
    // A restore replaces the current files, so they are snapshotted first, like any content change.
    if let Err((status, message)) = before_change(&app, &name).await {
        return error(status, message);
    }
    match owned_operation(async move { restore_backup(&app, &name, &id).await }).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err((status, message)) => error(status, message),
    }
}

async fn restore_backup(app: &App, name: &str, id: &str) -> Result<(), (StatusCode, String)> {
    // with_stopped claims Busy for the server, so it is not claimed here.
    app.servers
        .with_stopped(name, async |dir: &Path| {
            let _store = STORE.read().await;
            let (dir, server, id) = (dir.to_path_buf(), name.to_owned(), id.to_owned());
            tokio::task::spawn_blocking(move || {
                let manifest = read_manifest(&server, &id).ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::NotFound, format!("no backup {id}"))
                })?;
                restore(&dir, &manifest)
            })
            .await
            .map_err(std::io::Error::other)?
        })
        .await?;
    info!("{name}: restored backup {id}");
    Ok(())
}

/// Removes this server's backup data while it is locked against start and folder changes.
pub async fn purge_server(name: &str) -> Result<(), (StatusCode, String)> {
    let _store = STORE.write().await;
    let name = name.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut schedules = read_schedules_for_update()?;
        let before = schedules.len();
        let key = server_key(&name);
        schedules.retain(|server, _| server_key(server) != key);
        if schedules.len() != before {
            write_schedules(&schedules)?;
        }
        LAST_RESULTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&key);
        match std::fs::remove_dir_all(snapshots_dir(&name)) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        // The snapshots are already gone; a failed sweep only leaves unused blobs on disk.
        if root().join("snapshots").try_exists()?
            && root().join("blobs").try_exists()?
            && let Err(err) = collect_garbage()
        {
            warn!("{name}: freeing unused backup data: {err}");
        }
        Ok(())
    })
    .await
    .map_err(internal_error)?
    .map_err(internal_error)
}

fn write_schedules(schedules: &BTreeMap<String, ScheduleRecord>) -> std::io::Result<()> {
    std::fs::create_dir_all(root())?;
    let json = serde_json::to_vec_pretty(schedules).map_err(std::io::Error::other)?;
    let partial = root().join(".schedules.partial");
    std::fs::write(&partial, json)?;
    std::fs::rename(&partial, schedules_path())
}

/// Removes snapshots, then the blobs nothing names any more.
async fn remove(server: String, ids: Vec<String>) -> std::io::Result<u64> {
    let _store = STORE.write().await;
    tokio::task::spawn_blocking(move || {
        for id in &ids {
            std::fs::remove_file(snapshots_dir(&server).join(format!("{id}.json")))?;
        }
        collect_garbage()
    })
    .await
    .map_err(std::io::Error::other)?
}

pub async fn delete(
    State(app): State<Arc<App>>,
    UrlPath((name, id)): UrlPath<(String, String)>,
) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    if !valid_name(&id) {
        return error(StatusCode::BAD_REQUEST, format!("bad backup id {id:?}"));
    }
    if app.servers.folder(&name).await.is_none() {
        return error(StatusCode::NOT_FOUND, format!("no server named {name}"));
    }
    match remove(name, vec![id]).await {
        Ok(freed) => {
            info!("removed a backup, freed {freed} bytes");
            StatusCode::NO_CONTENT.into_response()
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            error(StatusCode::NOT_FOUND, "no such backup".into())
        }
        Err(err) => {
            warn!("removing a backup: {err}");
            internal(err)
        }
    }
}

pub async fn get_schedule(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    if app.servers.folder(&name).await.is_none() {
        return error(StatusCode::NOT_FOUND, format!("no server named {name}"));
    }
    let schedules = tokio::task::spawn_blocking(read_schedules)
        .await
        .unwrap_or_default();
    let key = server_key(&name);
    let schedule = schedules
        .iter()
        .find(|(server, _)| server_key(server) == key)
        .map(|(_, schedule)| {
            let mut schedule = schedule.clone();
            if let Some(last) = LAST_RESULTS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&key)
            {
                schedule.last_run = last.last_run.clone();
                schedule.last_error = last.last_error.clone();
            }
            schedule
        });
    Json(schedule).into_response()
}

/// Sets a server's schedule; `null` turns scheduled backups off.
pub async fn put_schedule(
    State(app): State<Arc<App>>,
    UrlPath(name): UrlPath<String>,
    Json(schedule): Json<Option<Schedule>>,
) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    let _busy = match Busy::claim(&name) {
        Ok(busy) => busy,
        Err((status, message)) => return error(status, message),
    };
    if app.servers.folder(&name).await.is_none() {
        return error(StatusCode::NOT_FOUND, format!("no server named {name}"));
    }
    if let Some(s) = schedule
        && (!(1..=MAX_EVERY_MINUTES).contains(&s.every_minutes)
            || !(1..=MAX_KEEP).contains(&s.keep))
    {
        return error(
            StatusCode::BAD_REQUEST,
            format!("every_minutes must be 1 to {MAX_EVERY_MINUTES} and keep 1 to {MAX_KEEP}"),
        );
    }
    let _store = STORE.write().await;
    let written = tokio::task::spawn_blocking(move || {
        let mut schedules = read_schedules_for_update()?;
        // Case aliases of one server folder on Windows collapse into this entry.
        let key = server_key(&name);
        let previous = schedules
            .iter()
            .find(|(server, _)| server_key(server) == key)
            .map(|(_, record)| record.clone());
        schedules.retain(|server, _| server_key(server) != key);
        if let Some(s) = schedule {
            let mut record = previous.unwrap_or_else(|| ScheduleRecord::new(s));
            record.schedule = s;
            schedules.insert(name, record);
        }
        write_schedules(&schedules)?;
        if schedule.is_none() {
            LAST_RESULTS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&key);
        }
        Ok::<_, std::io::Error>(())
    })
    .await;
    match written {
        Ok(Ok(())) => Json(schedule).into_response(),
        Ok(Err(err)) => internal(err),
        Err(err) => internal(err),
    }
}

async fn record_schedule_result(name: &str, schedule: Schedule, error: Option<String>) {
    let _store = STORE.write().await;
    let key = server_key(name);
    let result = tokio::task::spawn_blocking(move || {
        let mut schedules = read_schedules_for_update()?;
        if let Some((_, record)) = schedules
            .iter_mut()
            .find(|(server, record)| server_key(server) == key && record.schedule == schedule)
        {
            record.record(now(), error);
            LAST_RESULTS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(key, record.clone());
            write_schedules(&schedules)?;
        }
        Ok::<_, std::io::Error>(())
    })
    .await;
    match result {
        Ok(Ok(())) => {}
        Ok(Err(err)) => warn!("{name}: could not record scheduled backup result: {err}"),
        Err(err) => warn!("{name}: could not record scheduled backup result: {err}"),
    }
}

/// Backs up running servers on their schedule and keeps the newest `keep` scheduled backups.
/// Backups taken by hand are never removed here.
pub async fn run_schedules(app: Arc<App>) {
    let mut tick = tokio::time::interval(SCHEDULE_TICK);
    loop {
        tick.tick().await;
        let schedules = tokio::task::spawn_blocking(read_schedules)
            .await
            .unwrap_or_default();
        let mut seen = HashSet::new();
        for (name, record) in schedules {
            let schedule = record.schedule;
            // A case alias written before schedules were normalized is the same folder.
            if !seen.insert(server_key(&name)) || !app.servers.is_running(&name).await {
                continue;
            }
            let server = name.clone();
            let scheduled: Vec<Snapshot> = tokio::task::spawn_blocking(move || {
                snapshots(&server)
                    .into_iter()
                    .filter(|s| s.scheduled)
                    .collect()
            })
            .await
            .unwrap_or_default();
            let due = scheduled.first().is_none_or(|last| {
                now().saturating_sub(last.created) >= u64::from(schedule.every_minutes) * 60
            });
            if !due {
                continue;
            }
            let (backup_app, backup_name) = (app.clone(), name.clone());
            let taken = match owned_operation(async move {
                back_up(&backup_app, &backup_name, true).await
            })
            .await
            {
                Ok(snapshot) => snapshot,
                Err((_, message)) => {
                    warn!("{name}: scheduled backup failed: {message}");
                    record_schedule_result(&name, schedule, Some(message)).await;
                    continue;
                }
            };
            let keep = usize::try_from(schedule.keep).unwrap_or(usize::MAX);
            let old: Vec<String> = std::iter::once(taken.id)
                .chain(scheduled.into_iter().map(|s| s.id))
                .skip(keep)
                .collect();
            if old.is_empty() {
                record_schedule_result(&name, schedule, None).await;
                continue;
            }
            match remove(name.clone(), old).await {
                Ok(freed) => {
                    info!("{name}: retention freed {freed} bytes");
                    record_schedule_result(&name, schedule, None).await;
                }
                Err(err) => {
                    warn!("{name}: retention: {err}");
                    record_schedule_result(
                        &name,
                        schedule,
                        Some(format!("Retention failed: {err}")),
                    )
                    .await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_manifest_is_set_aside_and_frees_nothing() {
        let home = std::env::temp_dir().join(format!("mmc-agent-gc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        // SAFETY: no other test in this crate reads or writes the environment.
        unsafe { std::env::set_var("MODDEDMC_HOME", &home) };
        let snaps = root().join("snapshots").join("a");
        let blobs = root().join("blobs").join("ab");
        std::fs::create_dir_all(&snaps).unwrap();
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::write(snaps.join("1.json"), b"").unwrap();
        std::fs::write(blobs.join("abcd.zst"), b"x").unwrap();

        assert_eq!(collect_garbage().unwrap(), 0);
        assert!(blobs.join("abcd.zst").exists());
        assert!(snaps.join("1.json.bad").exists());
        // The next pass no longer sees it and frees the unreferenced blob.
        assert_eq!(collect_garbage().unwrap(), 1);
        let _ = std::fs::remove_dir_all(&home);
    }
}
