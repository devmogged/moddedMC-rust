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
    let bytes = response.bytes().await.map_err(|e| e.to_string())?;
    if bytes.len() > MAX_MANIFEST {
        return Err("The release list is too large.".into());
    }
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
    Ok(match latest {
        Ok(m) => Status {
            installed,
            latest: Some(m.version),
            error: None,
        },
        Err(error) => Status {
            installed,
            latest: None,
            error: Some(error),
        },
    })
}

/// Download this PC's server and agent from the latest release, verify them and put them in
/// place. Restart an idle agent after publication; running servers keep their current binaries.
#[tauri::command]
pub async fn runtime_install(app: AppHandle) -> Result<String, String> {
    let _guard = try_install_lock()?;
    let dir = dir(&app)?;
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| e.to_string())?;
    let manifest = manifest().await?;
    let mut staging = Staging::new(&dir).map_err(|e| e.to_string())?;
    let mut dests = Vec::new();
    for role in ["server", "agent"] {
        let file = manifest
            .files
            .iter()
            .find(|f| f.role == role && f.target == target())
            .ok_or_else(|| format!("This release has no {role} for {}.", target()))?;
        let dest = exe(&dir, role);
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

/// Turns downloaded chunks into the program's bytes: gunzips them when the download is the .gz.
enum Unpack {
    Plain,
    Gzip(Box<flate2::write::GzDecoder<Vec<u8>>>),
}

impl Unpack {
    fn feed(&mut self, chunk: &[u8]) -> std::io::Result<Vec<u8>> {
        match self {
            Unpack::Plain => Ok(chunk.to_vec()),
            Unpack::Gzip(gz) => {
                gz.write_all(chunk)?;
                Ok(std::mem::take(gz.get_mut()))
            }
        }
    }

    fn finish(self) -> std::io::Result<Vec<u8>> {
        match self {
            Unpack::Plain => Ok(Vec::new()),
            Unpack::Gzip(gz) => gz.finish(),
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
        let unpack = Unpack::Gzip(Box::new(flate2::write::GzDecoder::new(Vec::new())));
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
    let mut received = 0u64;
    let mut written = 0u64;
    let damaged = || format!("The {} download is damaged. Try again.", file.role);
    loop {
        let chunk = response
            .chunk()
            .await
            .map_err(|e| format!("Downloading the {}: {e}", file.role))?;
        let bytes = match &chunk {
            Some(chunk) => {
                received += chunk.len() as u64;
                unpack.feed(chunk)
            }
            None => std::mem::replace(&mut unpack, Unpack::Plain).finish(),
        }
        .map_err(|_| damaged())?;
        written += bytes.len() as u64;
        if received > total || written > file.size {
            return Err(format!(
                "The {} download is larger than expected.",
                file.role
            ));
        }
        hash.update(&bytes);
        out.write_all(&bytes).await.map_err(|e| e.to_string())?;
        if chunk.is_none() {
            break;
        }
        let _ = app.emit(
            "runtime-progress",
            Progress {
                role: file.role.clone(),
                received,
                total,
            },
        );
    }
    out.flush().await.map_err(|e| e.to_string())?;
    drop(out);
    if hex(&hash.finalize()) != file.sha256.to_ascii_lowercase() {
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
    let log = std::fs::File::create(dir.join("agent.log")).map_err(|e| e.to_string())?;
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

    #[test]
    fn restart_only_when_replaced_or_older_and_idle() {
        let server = |state: &str, external| AgentServer {
            state: state.into(),
            external,
        };
        assert!(should_restart("0.1.0", "v0.1.1", false, &[]));
        assert!(!should_restart("0.1.1", "v0.1.1", false, &[]));
        assert!(!should_restart("0.2.0", "v0.1.1", false, &[]));
        assert!(should_restart("0.1.9", "v0.1.10", false, &[]));
        assert!(!should_restart("0.1.0", "dev", false, &[]));
        assert!(should_restart("0.1.1", "v0.1.1", true, &[]));
        for state in ["running", "starting", "stopping", "unknown"] {
            let servers = [server(state, false)];
            assert!(!should_restart("0.1.0", "v0.1.1", false, &servers));
            assert!(!should_restart("0.1.0", "v0.1.1", true, &servers));
        }
        let idle = [
            server("stopped", false),
            server("crashed", false),
            server("running", true),
        ];
        assert!(should_restart("0.1.0", "v0.1.1", false, &idle));
    }

    #[tokio::test]
    async fn concurrent_install_is_rejected_until_guard_is_released() {
        let guard = try_install_lock().unwrap();
        assert!(try_install_lock().is_err());
        drop(guard);
        assert!(try_install_lock().is_ok());
    }

    #[test]
    fn staging_directories_are_unique() {
        let dir = tempfile::tempdir().unwrap();
        let first = Staging::new(dir.path()).unwrap();
        let second = Staging::new(dir.path()).unwrap();
        assert_ne!(first.path, second.path);
        let dest = exe(dir.path(), "server");
        std::fs::write(first.file(&dest), b"first").unwrap();
        std::fs::write(second.file(&dest), b"second").unwrap();
        drop(first);
        assert_eq!(std::fs::read(second.file(&dest)).unwrap(), b"second");
    }

    #[test]
    fn publication_rolls_back_when_a_later_file_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let dests = [
            exe(dir.path(), "server"),
            exe(dir.path(), "agent"),
            dir.path().join("version.txt"),
        ];
        for failed in 1..dests.len() {
            let mut staging = Staging::new(dir.path()).unwrap();
            for (i, dest) in dests.iter().enumerate() {
                std::fs::write(dest, b"old").unwrap();
                if i != failed {
                    std::fs::write(staging.file(dest), b"new").unwrap();
                }
            }
            assert!(staging.publish(&dests).is_err());
            for dest in &dests {
                assert_eq!(std::fs::read(dest).unwrap(), b"old");
            }
        }
    }

    #[test]
    fn failed_first_install_removes_new_program() {
        let dir = tempfile::tempdir().unwrap();
        let dests = [exe(dir.path(), "server"), exe(dir.path(), "agent")];
        let mut staging = Staging::new(dir.path()).unwrap();
        std::fs::write(staging.file(&dests[0]), b"new").unwrap();
        assert!(staging.publish(&dests).is_err());
        assert!(dests.iter().all(|dest| !dest.exists()));
    }

    #[test]
    fn publication_commits_all_files() {
        let dir = tempfile::tempdir().unwrap();
        let dests = [
            exe(dir.path(), "server"),
            exe(dir.path(), "agent"),
            dir.path().join("version.txt"),
        ];
        let mut staging = Staging::new(dir.path()).unwrap();
        for dest in &dests {
            std::fs::write(dest, b"old").unwrap();
            std::fs::write(staging.file(dest), b"new").unwrap();
        }
        staging.publish(&dests).unwrap();
        for dest in &dests {
            assert_eq!(std::fs::read(dest).unwrap(), b"new");
        }
    }

    #[test]
    fn gzip_download_unpacks_across_chunks() {
        let program: Vec<u8> = (0..200_000u32)
            .flat_map(|i| (i % 251).to_le_bytes())
            .collect();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(&program).unwrap();
        let packed = gz.finish().unwrap();
        let mut unpack = Unpack::Gzip(Box::new(flate2::write::GzDecoder::new(Vec::new())));
        let mut out = Vec::new();
        for chunk in packed.chunks(1000) {
            out.extend(unpack.feed(chunk).unwrap());
        }
        out.extend(unpack.finish().unwrap());
        assert_eq!(out, program);
    }

    #[tokio::test]
    async fn sha256_of_matches_and_misses() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        assert_eq!(sha256_of(&path).await, None);
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(
            sha256_of(&path).await.unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn patch_reconstructs_program_and_rejects_wrong_base_or_output() {
        let base: Vec<u8> = (0..100_000u32).flat_map(u32::to_le_bytes).collect();
        let mut new = base.clone();
        new[1000..1004].copy_from_slice(b"edit");
        let mut encoder =
            zstd::stream::write::Encoder::with_ref_prefix(Vec::new(), 19, &base).unwrap();
        encoder.window_log(20).unwrap();
        encoder.long_distance_matching(true).unwrap();
        encoder
            .set_pledged_src_size(Some(new.len() as u64))
            .unwrap();
        encoder.write_all(&new).unwrap();
        let patch = encoder.finish().unwrap();
        assert!(patch.len() < new.len() / 10);
        let from = hex(&Sha256::digest(&base));
        let to = hex(&Sha256::digest(&new));
        let mut out = Vec::new();
        apply_patch(
            &base,
            patch.as_slice(),
            &mut out,
            &from,
            &to,
            new.len() as u64,
        )
        .unwrap();
        assert_eq!(out, new);
        let mut wrong = base.clone();
        wrong[0] ^= 1;
        assert!(
            apply_patch(
                &wrong,
                patch.as_slice(),
                Vec::new(),
                &from,
                &to,
                new.len() as u64
            )
            .is_err()
        );
        assert!(
            apply_patch(
                &base,
                patch.as_slice(),
                Vec::new(),
                &from,
                &to,
                new.len() as u64 - 1
            )
            .is_err()
        );
        assert!(
            apply_patch(
                &base,
                patch.as_slice(),
                Vec::new(),
                &from,
                &from,
                new.len() as u64
            )
            .is_err()
        );
    }

    #[test]
    fn old_manifest_has_no_patches() {
        let file: RuntimeFile = serde_json::from_str(r#"{"role":"agent","target":"windows-x86_64","url":"https://example.com/agent.exe","sha256":"abc","size":3}"#).unwrap();
        assert!(file.patches.is_empty());
        assert!(file.gz_url.is_none());
    }
}
