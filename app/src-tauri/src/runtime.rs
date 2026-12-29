//! The server files this PC runs: the moddedMC server and the agent that manages it. They come
//! from the latest GitHub release (`runtime.json` lists them with checksums), live in the app's
//! local data folder at fixed paths, and are swapped in place when a newer release appears.

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write as _;
use tauri::{AppHandle, Emitter, Manager};
use tokio::{io::AsyncWriteExt, net::TcpStream};

const MANIFEST_URL: &str =
    "https://github.com/devmogged/moddedMC-rust/releases/latest/download/runtime.json";
const MAX_MANIFEST: usize = 64 * 1024;
const AGENT_ADDR: &str = "127.0.0.1:25599";

// All runtime writers (including the debug fallback) share this guard. The app is single-instance.
static RUNTIME_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn try_install_lock() -> Result<tokio::sync::MutexGuard<'static, ()>, String> {
    RUNTIME_LOCK.try_lock().map_err(|_| {
        "The server files are busy. Try again after the current operation finishes.".into()
    })
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Manifest {
    pub version: String,
    pub files: Vec<RuntimeFile>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct RuntimeFile {
    /// `server` or `agent`.
    pub role: String,
    /// `windows-x86_64`, `linux-x86_64`, `linux-aarch64`.
    pub target: String,
    pub url: String,
    /// Of the program itself, also when it is downloaded compressed.
    pub sha256: String,
    pub size: u64,
    /// The same program gzipped. Releases before v0.2.0 have only `url`.
    #[serde(default)]
    pub gz_url: Option<String>,
    #[serde(default)]
    pub gz_size: Option<u64>,
    #[serde(default)]
    pub patches: Vec<Patch>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Patch {
    pub from_sha256: String,
    pub url: String,
    pub size: u64,
}

#[derive(Serialize)]
pub struct Status {
    pub installed: Option<String>,
    pub latest: Option<String>,
    /// Why the latest version couldn't be checked (offline, no release yet).
    pub error: Option<String>,
}

#[derive(Serialize, Clone)]
struct Progress {
    role: String,
    received: u64,
    total: u64,
}

fn target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x86_64",
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-aarch64",
        _ => "unsupported",
    }
}

fn dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("runtime"))
}

fn exe(dir: &Path, role: &str) -> PathBuf {
    dir.join(format!("moddedmc-{role}{}", std::env::consts::EXE_SUFFIX))
}

/// Keep downloads and backups on the same filesystem as the installed programs.
struct Staging {
    path: PathBuf,
    keep: bool,
}

impl Staging {
    fn new(dir: &Path) -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = dir.join(format!(
                ".update-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path, keep: false }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }

    fn file(&self, dest: &Path) -> PathBuf {
        self.path.join(dest.file_name().expect("runtime file name"))
    }

    /// Publish in order, with version.txt last. No await points during the swap or rollback.
    fn publish(&mut self, dests: &[PathBuf]) -> Result<(), String> {
        use std::fs;
        let mut swapped = Vec::new();
        let result: std::io::Result<()> = (|| {
            for (i, dest) in dests.iter().enumerate() {
                let backup = self.path.join(format!("old-{i}"));
                let had_old = match fs::symlink_metadata(dest) {
                    Ok(meta) if meta.is_file() => {
                        // Windows allows renaming a running executable, but not overwriting it.
                        fs::rename(dest, &backup)?;
                        true
                    }
                    Ok(_) => return Err(std::io::Error::other("Runtime path is not a file")),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                    Err(e) => return Err(e),
                };
                swapped.push((dest, backup, had_old, false));
                fs::rename(self.file(dest), dest)?;
                swapped.last_mut().expect("recorded swap").3 = true;
            }
            Ok(())
        })();
        if let Err(error) = result {
            let mut rollback_errors = Vec::new();
            for (dest, backup, had_old, published) in swapped.into_iter().rev() {
                if published && let Err(e) = fs::rename(dest, self.file(dest)) {
                    rollback_errors.push(e.to_string());
                    continue;
                }
                if had_old && let Err(e) = fs::rename(&backup, dest) {
                    rollback_errors.push(e.to_string());
                }
            }
            if !rollback_errors.is_empty() {
                self.keep = true;
                return Err(format!(
                    "{error}; rollback failed: {}. Backups retained in {}",
                    rollback_errors.join("; "),
                    self.path.display()
                ));
            }
            return Err(error.to_string());
        }
        Ok(())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.keep {
            // A running Windows executable may still hold its backup open.
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

async fn installed(dir: &Path) -> Option<String> {
    let text = tokio::fs::read_to_string(dir.join("version.txt"))
        .await
        .ok()?;
    let version = text.trim().to_owned();
    (!version.is_empty() && exe(dir, "server").is_file() && exe(dir, "agent").is_file())
        .then_some(version)
}

async fn manifest() -> Result<Manifest, String> {
    // MODDEDMC_RUNTIME_MANIFEST points at a test copy of a release (scripts/fresh-install-test.ps1).
    let url = std::env::var("MODDEDMC_RUNTIME_MANIFEST").unwrap_or_else(|_| MANIFEST_URL.into());
    let response = crate::agent::http()
        .get(url)
        .send()
        .await
        .map_err(|_| "Can't reach GitHub. Are you online?".to_string())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("No release has been published yet.".into());
    }
    if !response.status().is_success() {
        return Err(format!("GitHub answered {}.", response.status()));
    }
    let bytes = crate::agent::body_within(response, MAX_MANIFEST)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("The release list is too large.")?;
    serde_json::from_slice(&bytes).map_err(|_| "The release list is damaged.".into())
}

/// Development builds with no release to download from install the server and agent built in
/// this checkout instead (`MODDEDMC_DEV_SERVER` / `MODDEDMC_DEV_AGENT` override the paths).
#[cfg(debug_assertions)]
async fn install_local(dir: &Path) -> Option<String> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = option_env!("CARGO_TARGET_DIR").map_or_else(|| repo.join("target"), PathBuf::from);
    let pick = |var: &str, candidates: Vec<PathBuf>| {
        std::env::var_os(var)
            .map(PathBuf::from)
            .into_iter()
            .chain(candidates)
            .find(|p| p.is_file())
    };
    let server = pick(
        "MODDEDMC_DEV_SERVER",
        vec![
            repo.join("engine/target/pack/pack-dev.exe"),
            repo.join("engine/target/release/pack-dev.exe"),
            target.join("../engine/target/pack/pack-dev.exe"),
        ],
    )?;
    let agent = pick(
        "MODDEDMC_DEV_AGENT",
        vec![target.join("debug/moddedmc-agent.exe")],
    )?;
    tokio::fs::create_dir_all(dir).await.ok()?;
    let mut staging = Staging::new(dir).ok()?;
    let dests = [
        exe(dir, "server"),
        exe(dir, "agent"),
        dir.join("version.txt"),
    ];
    tokio::fs::copy(server, staging.file(&dests[0]))
        .await
        .ok()?;
    tokio::fs::copy(agent, staging.file(&dests[1])).await.ok()?;
    tokio::fs::write(staging.file(&dests[2]), "dev")
        .await
        .ok()?;
    staging.publish(&dests).ok()?;
    Some("dev".into())
}

#[tauri::command]
pub async fn runtime_status(app: AppHandle) -> Result<Status, String> {
    let dir = dir(&app)?;
    let latest = manifest().await;
    let _guard = RUNTIME_LOCK.lock().await;
    #[allow(unused_mut)]
    let mut installed = installed(&dir).await;
    #[cfg(debug_assertions)]
    if installed.is_none() && latest.is_err() {
        installed = install_local(&dir).await;
    }
    Ok(status_for_runtime_target(installed, latest, target()))
}

fn status_for_runtime_target(
    installed: Option<String>,
    latest: Result<Manifest, String>,
    target: &str,
) -> Status {
    let latest = latest.and_then(|manifest| {
        runtime_pair(&manifest, target)?;
        Ok(manifest.version)
    });
    match latest {
        Ok(version) => Status {
            installed,
            latest: Some(version),
            error: None,
        },
        Err(error) => Status {
            installed,
            latest: None,
            error: Some(error),
        },
    }
}

/// Resolve the entire local runtime before any staging or download. A release
/// may contain distinct targets, but each selected role must be unambiguous.
fn runtime_pair<'a>(manifest: &'a Manifest, target: &str) -> Result<[&'a RuntimeFile; 2], String> {
    if !matches!(target, "windows-x86_64" | "linux-x86_64" | "linux-aarch64") {
        return Err("This platform has no supported server runtime.".into());
    }
    let select = |role: &str| {
        let mut matching = manifest
            .files
            .iter()
            .filter(|file| file.role == role && file.target == target);
        let file = matching
            .next()
            .ok_or_else(|| format!("This release has no {role} for {target}."))?;
        if matching.next().is_some() {
            return Err(format!("This release has multiple {role} files for {target}."));
        }
        Ok(file)
    };
    Ok([select("server")?, select("agent")?])
}

/// Download this PC's server and agent from the latest release, verify them and put them in
/// place. Restart an idle agent after publication; running servers keep their current binaries.
#[tauri::command]
pub async fn runtime_install(app: AppHandle) -> Result<String, String> {
    let _guard = try_install_lock()?;
    let dir = dir(&app)?;
    let manifest = manifest().await?;
    let files = runtime_pair(&manifest, target())?;
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| e.to_string())?;
    let mut staging = Staging::new(&dir).map_err(|e| e.to_string())?;
    let mut dests = Vec::new();
    for file in files {
        let dest = exe(&dir, &file.role);
        let installed_hash = sha256_of(&dest).await;
        if installed_hash.as_deref() != Some(&*file.sha256.to_ascii_lowercase()) {
            download_update(
                &app,
                file,
                &dest,
                installed_hash.as_deref(),
                &staging.file(&dest),
            )
            .await?;
            dests.push(dest);
        }
    }
    let version = dir.join("version.txt");
    tokio::fs::write(staging.file(&version), &manifest.version)
        .await
        .map_err(|e| e.to_string())?;
    dests.push(version);
    let agent_replaced = dests.contains(&exe(&dir, "agent"));
    staging.publish(&dests)?;
    if agent_replaced && agent_up().await {
        ensure_agent_locked(&app, &dir, true)
            .await
            .map_err(|e| format!("Server files installed, but the agent could not restart: {e}"))?;
    }
    Ok(manifest.version)
}

/// The hex SHA-256 of an installed file, or `None` if it's missing.
async fn sha256_of(path: &Path) -> Option<String> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::open(path).ok()?;
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash).ok()?;
        Some(hex(&hash.finalize()))
    })
    .await
    .ok()?
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct ByteBudget {
    limit: u64,
    used: u64,
}

impl ByteBudget {
    const fn new(limit: u64) -> Self {
        Self { limit, used: 0 }
    }

    fn add(&mut self, amount: usize) -> std::io::Result<()> {
        let amount = u64::try_from(amount).map_err(std::io::Error::other)?;
        let next = self
            .used
            .checked_add(amount)
            .filter(|&next| next <= self.limit)
            .ok_or_else(|| std::io::Error::other("Download exceeds declared size"))?;
        self.used = next;
        Ok(())
    }

    const fn complete(&self) -> bool {
        self.used == self.limit
    }
}

/// Reject inflated bytes before buffering them. Draining the output after each
/// input chunk must not reset the budget for the entire decoded program.
struct GzipOutput {
    bytes: Vec<u8>,
    budget: ByteBudget,
}

impl std::io::Write for GzipOutput {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.budget.add(bytes.len())?;
        self.bytes
            .try_reserve(bytes.len())
            .map_err(std::io::Error::other)?;
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn download_complete(
    wire: &ByteBudget,
    program: &ByteBudget,
    digest: &[u8],
    expected_hash: &str,
) -> bool {
    wire.complete() && program.complete() && hex(digest).eq_ignore_ascii_case(expected_hash)
}

/// Turns downloaded chunks into the program's bytes: gunzips them when the download is the .gz.
enum Unpack {
    Plain,
    Gzip(Box<flate2::write::GzDecoder<GzipOutput>>),
}

impl Unpack {
    fn gzip(size: u64) -> Self {
        Self::Gzip(Box::new(flate2::write::GzDecoder::new(GzipOutput {
            bytes: Vec::new(),
            budget: ByteBudget::new(size),
        })))
    }

    fn feed(&mut self, chunk: &[u8]) -> std::io::Result<Vec<u8>> {
        match self {
            Unpack::Plain => Ok(chunk.to_vec()),
            Unpack::Gzip(gz) => {
                gz.write_all(chunk)?;
                Ok(std::mem::take(&mut gz.get_mut().bytes))
            }
        }
    }

    fn finish(self) -> std::io::Result<Vec<u8>> {
        match self {
            Unpack::Plain => Ok(Vec::new()),
            Unpack::Gzip(gz) => gz.finish().map(|output| output.bytes),
        }
    }
}

async fn download_update(
    app: &AppHandle,
    file: &RuntimeFile,
    base: &Path,
    installed_hash: Option<&str>,
    dest: &Path,
) -> Result<(), String> {
    if let Some(patch) = file
        .patches
        .iter()
        .find(|p| installed_hash.is_some_and(|hash| hash.eq_ignore_ascii_case(&p.from_sha256)))
    {
        if download_patch(app, file, patch, base, dest).await.is_ok() {
            return Ok(());
        }
        // A rejected patch may have written a partial staged executable.
        remove_partial(dest).await?;
    }
    if let (Some(url), Some(size)) = (&file.gz_url, file.gz_size) {
        let unpack = Unpack::gzip(file.size);
        if download(app, file, dest, url, size, unpack).await.is_ok() {
            return Ok(());
        }
        remove_partial(dest).await?;
    }
    download(app, file, dest, &file.url, file.size, Unpack::Plain).await
}

async fn remove_partial(path: &Path) -> Result<(), String> {
    match tokio::fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

async fn download_patch(
    app: &AppHandle,
    file: &RuntimeFile,
    patch: &Patch,
    base: &Path,
    dest: &Path,
) -> Result<(), String> {
    let packed = dest.with_extension("zst");
    let mut response = crate::agent::http()
        .get(&patch.url)
        .timeout(Duration::from_secs(30 * 60))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| e.to_string())?;
    let mut out = tokio::fs::File::create_new(&packed)
        .await
        .map_err(|e| e.to_string())?;
    let mut received = 0u64;
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        received += chunk.len() as u64;
        if received > patch.size {
            return Err("Patch is larger than expected.".into());
        }
        out.write_all(&chunk).await.map_err(|e| e.to_string())?;
        let _ = app.emit(
            "runtime-progress",
            Progress {
                role: file.role.clone(),
                received,
                total: patch.size,
            },
        );
    }
    out.flush().await.map_err(|e| e.to_string())?;
    drop(out);
    if received != patch.size {
        return Err("Patch size does not match.".into());
    }
    let (file, patch, base, dest) = (
        file.clone(),
        patch.clone(),
        base.to_owned(),
        dest.to_owned(),
    );
    tokio::task::spawn_blocking(move || {
        let base = std::fs::read(base)?;
        let input = std::io::BufReader::new(std::fs::File::open(packed)?);
        let mut out = std::fs::File::options()
            .write(true)
            .create_new(true)
            .open(dest)?;
        apply_patch(
            &base,
            input,
            &mut out,
            &patch.from_sha256,
            &file.sha256,
            file.size,
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Decode a zstd patch against the exact installed program, checking the result before publication.
fn apply_patch(
    base: &[u8],
    input: impl std::io::BufRead,
    mut out: impl std::io::Write,
    from_sha256: &str,
    sha256: &str,
    size: u64,
) -> std::io::Result<()> {
    use std::io::{Error, Read};
    if !hex(&Sha256::digest(base)).eq_ignore_ascii_case(from_sha256) {
        return Err(Error::other("Patch base checksum does not match"));
    }
    let mut decoder = zstd::stream::read::Decoder::with_ref_prefix(input, base)?;
    decoder.window_log_max(31)?;
    let mut hash = Sha256::new();
    let mut written = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = decoder.read(&mut buf)?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if written > size {
            return Err(Error::other("Patched program is larger than expected"));
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    if written != size || !hex(&hash.finalize()).eq_ignore_ascii_case(sha256) {
        return Err(Error::other(
            "Patched program checksum or size does not match",
        ));
    }
    out.flush()
}

async fn download(
    app: &AppHandle,
    file: &RuntimeFile,
    dest: &Path,
    url: &str,
    total: u64,
    mut unpack: Unpack,
) -> Result<(), String> {
    let mut response = crate::agent::http()
        .get(url)
        .timeout(Duration::from_secs(30 * 60))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("Downloading the {}: {e}", file.role))?;
    let mut out = tokio::fs::File::create_new(dest)
        .await
        .map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut wire = ByteBudget::new(total);
    let mut program = ByteBudget::new(file.size);
    let damaged = || format!("The {} download is damaged. Try again.", file.role);
    let too_large = || format!("The {} download is larger than expected.", file.role);
    loop {
        let chunk = response
            .chunk()
            .await
            .map_err(|e| format!("Downloading the {}: {e}", file.role))?;
        let bytes = match &chunk {
            Some(chunk) => {
                wire.add(chunk.len()).map_err(|_| too_large())?;
                unpack.feed(chunk)
            }
            None if !wire.complete() => return Err(damaged()),
            None => std::mem::replace(&mut unpack, Unpack::Plain).finish(),
        }
        .map_err(|_| damaged())?;
        program.add(bytes.len()).map_err(|_| too_large())?;
        hash.update(&bytes);
        out.write_all(&bytes).await.map_err(|e| e.to_string())?;
        if chunk.is_none() {
            break;
        }
        let _ = app.emit(
            "runtime-progress",
            Progress {
                role: file.role.clone(),
                received: wire.used,
                total,
            },
        );
    }
    out.flush().await.map_err(|e| e.to_string())?;
    drop(out);
    if !download_complete(&wire, &program, &hash.finalize(), &file.sha256) {
        return Err(damaged());
    }
    Ok(())
}

/// The installed server program, for new servers on this PC.
#[tauri::command]
pub async fn runtime_server_exe(app: AppHandle) -> Result<String, String> {
    let _guard = RUNTIME_LOCK.lock().await;
    let dir = dir(&app)?;
    if installed(&dir).await.is_none() {
        return Err("The server files aren't installed yet.".into());
    }
    Ok(exe(&dir, "server").to_string_lossy().into_owned())
}

async fn agent_up() -> bool {
    tokio::time::timeout(Duration::from_millis(500), TcpStream::connect(AGENT_ADDR))
        .await
        .is_ok_and(|r| r.is_ok())
}

#[derive(Deserialize)]
struct RunningAgent {
    agent_version: String,
}

#[derive(Deserialize)]
struct AgentServer {
    state: String,
    external: bool,
}

fn release_version(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.trim().trim_start_matches('v').split('.');
    let version = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(version)
}

fn older_agent(running: &str, installed: &str) -> bool {
    release_version(running)
        .zip(release_version(installed))
        .is_some_and(|(running, installed)| running < installed)
}

fn should_restart(running: &str, installed: &str, replaced: bool, servers: &[AgentServer]) -> bool {
    (replaced || older_agent(running, installed))
        && servers
            .iter()
            .all(|s| s.external || matches!(s.state.as_str(), "stopped" | "crashed"))
}

async fn agent_json<T: serde::de::DeserializeOwned>(path: &str) -> Option<T> {
    crate::agent::http()
        .get(format!("http://{AGENT_ADDR}{path}"))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()
}

/// Start this PC's agent, or replace an idle older copy. Its log goes to `runtime/agent.log`.
#[tauri::command]
pub async fn agent_ensure(app: AppHandle) -> Result<(), String> {
    let _guard = RUNTIME_LOCK.lock().await;
    let dir = dir(&app)?;
    ensure_agent_locked(&app, &dir, false).await
}

/// Move the last agent log aside so the new run does not erase the output that explains a crash.
/// Best effort: if the move fails, the new log simply replaces the old one as before.
fn keep_previous_log(log: &Path) {
    let mut old = log.as_os_str().to_owned();
    old.push(".old");
    let _ = std::fs::rename(log, old);
}

async fn ensure_agent_locked(app: &AppHandle, dir: &Path, replaced: bool) -> Result<(), String> {
    if agent_up().await {
        let Some(installed) = installed(dir).await else {
            return Ok(());
        };
        let Some(running) = agent_json::<RunningAgent>("/v1/device").await else {
            return Ok(());
        };
        if !replaced && !older_agent(&running.agent_version, &installed) {
            return Ok(());
        }
        // Shutdown stops every managed server. Leave the old agent alone if any are active
        // or we cannot confirm their state; the next launch can retry.
        let Some(servers) = agent_json::<Vec<AgentServer>>("/v1/servers").await else {
            return Ok(());
        };
        if !should_restart(&running.agent_version, &installed, replaced, &servers) {
            return Ok(());
        }
        // shortcut: the v0.1.0 API has separate list and shutdown calls; an atomic
        // idle-only shutdown would also protect against a concurrent remote start.
        agent_shutdown().await;
        for _ in 0..40 {
            if !agent_up().await {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        if agent_up().await {
            return Err("The previous agent did not stop.".into());
        }
    }
    let agent = exe(dir, "agent");
    if !agent.is_file() {
        return Err("The server files aren't installed yet.".into());
    }
    let log_path = dir.join("agent.log");
    keep_previous_log(&log_path);
    let log = std::fs::File::create(&log_path).map_err(|e| e.to_string())?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    let mut command = std::process::Command::new(&agent);
    command
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stdout(log)
        .stderr(err);
    if let Ok(resources) = app.path().resource_dir() {
        let playit = resources.join("playitd.exe");
        if playit.is_file() {
            command.env("MODDEDMC_PLAYIT_DAEMON", playit);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map_err(|e| format!("Can't start the agent: {e}"))?;
    for _ in 0..40 {
        if agent_up().await {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err("The agent started but isn't answering. See runtime/agent.log.".into())
}

/// Ask this PC's agent to stop every server (and the playit it started) and exit. Used when the
/// app quits, so nothing keeps running behind it.
pub async fn agent_shutdown() {
    let _ = crate::agent::http()
        .post(format!("http://{AGENT_ADDR}/v1/shutdown"))
        .timeout(Duration::from_secs(3))
        .send()
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gzip_bytes(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
        let compression = flate2::Compression::default();
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), compression);
        std::io::Write::write_all(&mut encoder, bytes)?;
        encoder.finish()
    }

    fn decode_in_parts(bytes: &[u8], limit: u64) -> std::io::Result<Vec<u8>> {
        let mut unpack = Unpack::gzip(limit);
        let mut decoded = Vec::new();
        for chunk in bytes.chunks(7) {
            decoded.extend(unpack.feed(chunk)?);
        }
        decoded.extend(unpack.finish()?);
        Ok(decoded)
    }

    #[test]
    fn gzip_buffer_keeps_its_bound_across_drained_chunks() -> std::io::Result<()> {
        let mut output = GzipOutput {
            bytes: Vec::new(),
            budget: ByteBudget::new(5),
        };
        std::io::Write::write_all(&mut output, b"abc")?;
        assert_eq!(std::mem::take(&mut output.bytes).as_slice(), b"abc");
        assert!(std::io::Write::write_all(&mut output, b"def").is_err());
        assert!(output.bytes.is_empty());
        assert_eq!(output.budget.used, 3);
        std::io::Write::write_all(&mut output, b"de")?;
        assert!(output.budget.complete());
        assert_eq!(std::mem::take(&mut output.bytes).as_slice(), b"de");
        assert!(std::io::Write::write_all(&mut output, b"x").is_err());
        assert!(output.bytes.is_empty());
        Ok(())
    }

    #[test]
    fn gzip_decode_enforces_output_bound_and_complete_trailer() -> std::io::Result<()> {
        let source = vec![b'a'; 16_384];
        let encoded = gzip_bytes(&source)?;
        let decoded = decode_in_parts(&encoded, 16_384)?;
        assert_eq!(decoded, source);
        let compressed_size = u64::try_from(encoded.len()).map_err(std::io::Error::other)?;
        let mut wire = ByteBudget::new(compressed_size);
        let mut program = ByteBudget::new(16_384);
        wire.add(encoded.len())?;
        program.add(decoded.len())?;
        let digest = Sha256::digest(&decoded);
        assert!(download_complete(&wire, &program, &digest, &hex(&digest)));
        assert!(decode_in_parts(&encoded, 16_383).is_err());
        assert!(decode_in_parts(&encoded[..encoded.len() - 1], 16_384).is_err());
        Ok(())
    }

    #[test]
    fn download_receipt_requires_both_exact_lengths_and_hash() -> std::io::Result<()> {
        let bytes = b"synthetic program";
        let size = u64::try_from(bytes.len()).map_err(std::io::Error::other)?;
        let mut plain = Unpack::Plain;
        assert_eq!(plain.feed(bytes)?.as_slice(), bytes);
        assert!(plain.finish()?.is_empty());

        let mut program = ByteBudget::new(size);
        let mut wire = ByteBudget::new(size);
        program.add(bytes.len())?;
        wire.add(bytes.len())?;
        assert!(wire.add(1).is_err());
        assert!(program.add(1).is_err());
        let mut full = ByteBudget {
            limit: u64::MAX,
            used: u64::MAX,
        };
        assert!(full.add(1).is_err());
        assert!(full.complete());
        let digest = Sha256::digest(bytes);
        let expected = hex(&digest);
        assert!(download_complete(&wire, &program, &digest, &expected));

        let mut short_wire = ByteBudget::new(size + 1);
        short_wire.add(bytes.len())?;
        assert!(!download_complete(&short_wire, &program, &digest, &expected));
        assert!(!download_complete(&wire, &short_wire, &digest, &expected));
        let wrong = hex(&Sha256::digest(b"wrong program"));
        assert!(!download_complete(&wire, &program, &digest, &wrong));
        Ok(())
    }

    const WINDOWS: &str = "windows-x86_64";
    const LINUX_X64: &str = "linux-x86_64";
    const LINUX_ARM64: &str = "linux-aarch64";

    fn release(files: &[(&str, &str)]) -> Manifest {
        Manifest {
            version: "v0.2.1".into(),
            files: files
                .iter()
                .map(|(role, target)| RuntimeFile {
                    role: (*role).into(),
                    target: (*target).into(),
                    url: String::new(),
                    sha256: String::new(),
                    size: 0,
                    gz_url: None,
                    gz_size: None,
                    patches: vec![],
                })
                .collect(),
        }
    }

    #[test]
    fn runtime_status_advertises_a_matching_runtime_pair() {
        for target in [WINDOWS, LINUX_ARM64] {
            let manifest = release(&[("server", target), ("agent", target)]);
            let status = status_for_runtime_target(Some("v0.2.0".into()), Ok(manifest), target);
            assert_eq!(status.installed.as_deref(), Some("v0.2.0"));
            assert_eq!(status.latest.as_deref(), Some("v0.2.1"));
            assert!(status.error.is_none());
        }
    }

    #[test]
    fn runtime_pair_selects_exact_roles_in_order() -> Result<(), String> {
        let manifest = release(&[
            ("agent", LINUX_ARM64),
            ("server", WINDOWS),
            ("agent", LINUX_X64),
            ("server", LINUX_ARM64),
            ("server", LINUX_X64),
            ("agent", WINDOWS),
            ("agent", "linux-AARCH64"),
        ]);
        for (target, server, agent) in [
            (WINDOWS, 1, 5),
            (LINUX_X64, 4, 2),
            (LINUX_ARM64, 3, 0),
        ] {
            let [actual_server, actual_agent] = runtime_pair(&manifest, target)?;
            assert!(std::ptr::eq(actual_server, &manifest.files[server]));
            assert!(std::ptr::eq(actual_agent, &manifest.files[agent]));
        }
        Ok(())
    }

    #[test]
    fn ambiguous_target_does_not_offer_or_resolve_a_runtime() {
        for role in ["server", "agent"] {
            let manifest = release(&[
                ("server", LINUX_ARM64),
                ("agent", LINUX_ARM64),
                (role, LINUX_ARM64),
                ("server", WINDOWS),
                ("agent", WINDOWS),
            ]);
            let message = format!("This release has multiple {role} files for {LINUX_ARM64}.");
            assert_eq!(
                runtime_pair(&manifest, LINUX_ARM64).err().as_deref(),
                Some(message.as_str())
            );
            assert!(runtime_pair(&manifest, WINDOWS).is_ok());
            let installed = Some("v0.2.0".into());
            let status = status_for_runtime_target(installed, Ok(manifest), LINUX_ARM64);
            assert_eq!(status.installed.as_deref(), Some("v0.2.0"));
            assert!(status.latest.is_none());
            assert_eq!(status.error.as_deref(), Some(message.as_str()));
        }
    }

    #[test]
    fn incomplete_or_unsupported_target_cannot_resolve_a_runtime() {
        let manifest = release(&[
            ("server", LINUX_ARM64),
            ("agent", LINUX_X64),
            ("server", "experimental"),
            ("agent", "experimental"),
        ]);
        assert_eq!(
            runtime_pair(&manifest, LINUX_ARM64).err().as_deref(),
            Some("This release has no agent for linux-aarch64.")
        );
        assert_eq!(
            runtime_pair(&manifest, "experimental").err().as_deref(),
            Some("This platform has no supported server runtime.")
        );
    }

    #[test]
    fn runtime_status_does_not_offer_windows_files_to_linux() {
        let manifest = release(&[("server", WINDOWS), ("agent", WINDOWS)]);
        let status = status_for_runtime_target(None, Ok(manifest), LINUX_X64);
        assert!(status.installed.is_none());
        assert!(status.latest.is_none());
        assert_eq!(
            status.error.as_deref(),
            Some("This release has no server for linux-x86_64.")
        );
    }

    #[test]
    fn runtime_status_requires_both_roles_on_the_same_target() {
        let manifest = release(&[("server", LINUX_ARM64), ("agent", LINUX_X64)]);
        let status = status_for_runtime_target(Some("dev".into()), Ok(manifest), LINUX_ARM64);
        assert_eq!(status.installed.as_deref(), Some("dev"));
        assert!(status.latest.is_none());
        assert_eq!(
            status.error.as_deref(),
            Some("This release has no agent for linux-aarch64.")
        );
    }

    #[test]
    fn runtime_status_does_not_offer_an_unsupported_platform() {
        let manifest = release(&[("server", "unsupported"), ("agent", "unsupported")]);
        let status = status_for_runtime_target(None, Ok(manifest), "unsupported");
        assert!(status.latest.is_none());
        assert_eq!(
            status.error.as_deref(),
            Some("This platform has no supported server runtime.")
        );
    }

    #[test]
    fn runtime_status_preserves_manifest_errors_and_installed_version() {
        let status = status_for_runtime_target(Some("dev".into()), Err("offline".into()), WINDOWS);
        assert_eq!(status.installed.as_deref(), Some("dev"));
        assert!(status.latest.is_none());
        assert_eq!(status.error.as_deref(), Some("offline"));
    }

    #[test]
    fn previous_agent_log_is_kept_when_agent_restarts() {
        let dir = std::env::temp_dir().join(format!("mmc-agent-log-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("agent.log");
        std::fs::write(&log, "previous run: crash reason").unwrap();

        keep_previous_log(&log);
        std::fs::File::create(&log).unwrap();

        let kept = std::fs::read_to_string(dir.join("agent.log.old")).unwrap();
        let fresh = std::fs::read_to_string(&log).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(kept, "previous run: crash reason");
        assert_eq!(fresh, "");
    }
}
