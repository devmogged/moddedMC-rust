//! Server folders under the servers root, and the processes the agent runs for them.

use std::{
    collections::{HashMap, VecDeque},
    io,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use axum::{
    Json,
    extract::{
        Path as UrlPath, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
};
use futures_util::{StreamExt, stream::FuturesUnordered};
use serde::{Deserialize, Serialize};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    process::{Child, ChildStdin},
    sync::{Mutex, broadcast, mpsc, oneshot, watch},
};
use tracing::{info, warn};

use crate::{
    App,
    backups::Busy,
    restart_policy::{self, LocalMinute, RestartPolicy},
};

/// Log lines a console client gets when it connects.
const BACKLOG_LINES: usize = 500;
/// How long `stop` waits for the server to exit after sending `stop` before killing it.
const STOP_TIMEOUT: Duration = Duration::from_secs(60);

/// Console clients get plain text; Pumpkin colors its log even when piped.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        // CSI: ESC [ parameters... final byte in @..~
        if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

/// `<server>/server.json`.
#[derive(Serialize, Deserialize, Clone)]
pub struct ServerFile {
    /// The server binary, absolute or relative to the server folder.
    pub exe: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub pack: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub auto_restart: bool,
    #[serde(default)]
    pub daily_restart: Option<String>,
}

impl ServerFile {
    fn restart_policy(&self) -> RestartPolicy {
        RestartPolicy {
            auto_restart: self.auto_restart,
            daily_restart: self.daily_restart.clone(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ServerState {
    Stopped,
    Starting,
    Running,
    Stopping,
    Crashed,
}

struct Running {
    pid: u32,
    program: Option<ProgramStamp>,
    stdin: ChildStdin,
    started: Instant,
    kill: mpsc::Sender<oneshot::Sender<io::Result<()>>>,
    exit: watch::Receiver<Option<Result<(), String>>>,
}

/// Runtime installs write a fresh file before renaming it into place. Compare its
/// metadata so polling never reads the server binary.
// shortcut: a replacement that preserves size and mtime is invisible; use file identity or a
// cached digest if runtime installation starts preserving timestamps.
#[derive(PartialEq, Eq)]
struct ProgramStamp {
    size: u64,
    modified: SystemTime,
}

impl ProgramStamp {
    fn from_metadata(metadata: std::fs::Metadata) -> Option<Self> {
        Some(Self {
            size: metadata.len(),
            modified: metadata.modified().ok()?,
        })
    }

    async fn update_pending(&self, path: &Path) -> bool {
        tokio::fs::metadata(path)
            .await
            .ok()
            .and_then(Self::from_metadata)
            .is_some_and(|next| next != *self)
    }
}

struct Managed {
    state: ServerState,
    running: Option<Running>,
    backlog: VecDeque<String>,
    /// How many of the newest backlog lines the current process printed.
    run_lines: usize,
    lines: broadcast::Sender<String>,
    exit_code: Option<i32>,
    start_error: Option<String>,
    crashes: VecDeque<Instant>,
    retry_at: Option<Instant>,
    last_daily: Option<u32>,
    pending_daily: Option<(u32, u16)>,
    restarts: u32,
}

impl Managed {
    fn new() -> Self {
        Self {
            state: ServerState::Stopped,
            running: None,
            backlog: VecDeque::with_capacity(BACKLOG_LINES),
            run_lines: 0,
            lines: broadcast::channel(1024).0,
            exit_code: None,
            start_error: None,
            crashes: VecDeque::new(),
            retry_at: None,
            last_daily: None,
            pending_daily: None,
            restarts: 0,
        }
    }

    fn push_line(&mut self, line: String) {
        let line = strip_ansi(&line);
        if self.backlog.len() == BACKLOG_LINES {
            self.backlog.pop_front();
        }
        self.backlog.push_back(line.clone());
        self.run_lines = (self.run_lines + 1).min(self.backlog.len());
        // No receivers is fine: nobody is watching the console.
        let _ = self.lines.send(line);
    }

    fn restart_action(
        &mut self,
        file: &ServerFile,
        now: Instant,
        local: Option<LocalMinute>,
    ) -> Option<RestartAction> {
        if !file.auto_restart {
            self.retry_at = None;
        }
        if self.state != ServerState::Running {
            self.pending_daily = None;
            return (self.state == ServerState::Crashed
                && self.retry_at.is_some_and(|at| now >= at))
            .then_some(RestartAction::Crash);
        }
        let local = local?;
        let minute = file
            .daily_restart
            .as_deref()
            .and_then(restart_policy::parse_time);
        let due = minute.map(|minute| (local.date, minute));
        if self.last_daily == Some(local.date) || self.pending_daily != due {
            self.pending_daily = None;
        }
        if self.last_daily != Some(local.date) && minute == Some(local.minute) {
            // Remember the due restart even if a backup still holds Busy.
            self.pending_daily = due;
        }
        self.pending_daily
            .map(|(date, _)| RestartAction::Daily(date))
    }
}

#[derive(Clone, Copy)]
enum RestartAction {
    Crash,
    Daily(u32),
}

pub struct Servers {
    root: PathBuf,
    find_in: Vec<PathBuf>,
    managed: Mutex<HashMap<String, Arc<Mutex<Managed>>>>,
    java_ports: Arc<Mutex<HashMap<u16, String>>>,
    shutting_down: AtomicBool,
}

#[derive(Serialize, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    state: ServerState,
    pack: Option<String>,
    pub port: Option<u16>,
    pid: Option<u32>,
    uptime_secs: Option<u64>,
    exit_code: Option<i32>,
    start_error: Option<String>,
    health: Option<Health>,
    /// A newer server executable is installed and will be used on restart.
    #[serde(default)]
    update_pending: bool,
    #[serde(default)]
    restarts: u32,
    /// Running on this machine, but not started by the agent: shown, not controlled.
    external: bool,
    /// The external server's program (`java`, `pack-buja`).
    program: Option<String>,
    /// The external server's folder.
    folder: Option<String>,
}

/// Tick health and players, from the `stats.json` the pack server writes every two seconds.
#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct Health {
    mspt: f64,
    mspt_max: f64,
    tps: f64,
    tickrate: f64,
    players: u32,
    max_players: u32,
}

/// Older than this, `stats.json` is from a server that stopped writing it.
const HEALTH_STALE_SECS: u64 = 6;

async fn read_health(dir: &Path) -> Option<Health> {
    #[derive(Deserialize)]
    struct File {
        at: u64,
        #[serde(flatten)]
        health: Health,
    }
    let text = tokio::fs::read_to_string(dir.join("stats.json"))
        .await
        .ok()?;
    let file: File = serde_json::from_str(&text).ok()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    (now.saturating_sub(file.at) <= HEALTH_STALE_SECS).then_some(file.health)
}

/// A folder name is a server name: letters, digits, `-`, `_`, `.`, no path tricks.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && (!cfg!(windows) || !name.ends_with('.'))
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub fn server_key(name: &str) -> String {
    if cfg!(windows) {
        name.to_ascii_lowercase()
    } else {
        name.to_owned()
    }
}

type ServerError = (StatusCode, String);

fn internal(err: impl std::fmt::Display) -> ServerError {
    (StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
}

fn missing(name: &str) -> ServerError {
    (StatusCode::NOT_FOUND, format!("no server named {name}"))
}

async fn wait_for_exit(
    exit: &mut watch::Receiver<Option<Result<(), String>>>,
) -> Result<(), ServerError> {
    let result = exit
        .wait_for(Option::is_some)
        .await
        .map_err(internal)?
        .clone()
        .expect("waited for exit result");
    result.map_err(internal)
}

/// Wait on the channels belonging to this exact child, even if its PID is reused.
async fn stop_process(
    name: &str,
    pid: u32,
    kill: mpsc::Sender<oneshot::Sender<io::Result<()>>>,
    mut exit: watch::Receiver<Option<Result<(), String>>>,
    grace: Duration,
) -> Result<(), ServerError> {
    if let Ok(result) = tokio::time::timeout(grace, wait_for_exit(&mut exit)).await {
        return result;
    }
    warn!("{name} did not stop in {grace:?}; killing pid {pid}");
    let forced = async {
        let (reply, response) = oneshot::channel();
        if kill.send(reply).await.is_ok() {
            // If the child exited first, its waiter drops the request and publishes exit below.
            if let Ok(result) = response.await {
                result.map_err(internal)?;
            }
        }
        wait_for_exit(&mut exit).await
    };
    tokio::time::timeout(STOP_TIMEOUT, forced)
        .await
        .map_err(|_| {
            (
                StatusCode::GATEWAY_TIMEOUT,
                format!("{name} exit not confirmed"),
            )
        })?
}

fn blocked_port(port: u16, owner: Option<&str>) -> String {
    let reason = owner.map_or_else(
        || "is already in use".to_string(),
        |name| format!("is in use by {name}"),
    );
    format!(
        "Server cannot start. Java port {port} {reason}. Choose another port in Settings or free this port."
    )
}

async fn check_port(address: SocketAddr) -> Result<(), ServerError> {
    let port = address.port();
    // Winsock can bind a wildcard even with a listener on one of its interfaces.
    #[cfg(windows)]
    if crate::external::listening_ports()
        .await
        .values()
        .any(|ports| ports.contains(&port))
    {
        return Err((StatusCode::CONFLICT, blocked_port(port, None)));
    }
    TcpListener::bind(address).await.map(drop).map_err(|err| {
        if err.kind() == io::ErrorKind::AddrInUse {
            (StatusCode::CONFLICT, blocked_port(port, None))
        } else {
            internal(format!("Cannot use Java port {port}: {err}"))
        }
    })
}

async fn write_server_file(dir: &Path, file: &ServerFile) -> io::Result<()> {
    let json = serde_json::to_vec_pretty(file).map_err(io::Error::other)?;
    let tmp = dir.join(".server.json.tmp");
    tokio::fs::write(&tmp, json).await?;
    tokio::fs::rename(tmp, dir.join("server.json")).await
}

async fn read_server_file(dir: &Path) -> Option<ServerFile> {
    let text = tokio::fs::read_to_string(dir.join("server.json"))
        .await
        .ok()?;
    serde_json::from_str(&text).ok()
}

fn server_exe(dir: &Path, file: &ServerFile) -> PathBuf {
    dir.join(&file.exe)
}

/// Prepare a complete deployment before changing the live mods or config. Keep displaced
/// mods until the config is published, so a failed rename can be rolled back.
fn deploy_files(dir: &Path, build: &Path, file: &ServerFile) -> io::Result<()> {
    use std::fs;

    let mods = dir.join("mods");
    let stage = dir.join(".deploy");
    // Refuse to overwrite a staging directory retained after a failed rollback.
    fs::create_dir(&stage)?;
    let new = stage.join("new");
    let old = stage.join("old");
    let mut displaced = Vec::new();
    let mut installed = Vec::new();
    let result = (|| {
        fs::create_dir(&new)?;
        fs::create_dir(&old)?;
        let mut replacements = Vec::new();
        match fs::read_dir(build.join("mods")) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry?;
                    if entry.path().extension().is_some_and(|e| e == "mmc") {
                        let name = entry.file_name();
                        fs::copy(entry.path(), new.join(&name))?;
                        replacements.push(name);
                    }
                }
            }
            // A pack without mods is valid; other directory errors must fail deployment.
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        let config = stage.join("server.json");
        fs::write(
            &config,
            serde_json::to_vec_pretty(file).map_err(io::Error::other)?,
        )?;

        fs::create_dir_all(&mods)?;
        let mut previous = Vec::new();
        for entry in fs::read_dir(&mods)? {
            let entry = entry?;
            if entry.path().extension().is_some_and(|e| e == "mmc") {
                if entry.file_type()?.is_dir() {
                    return Err(io::Error::other("a .mmc entry is a directory"));
                }
                previous.push(entry.file_name());
            }
        }
        for name in previous {
            fs::rename(mods.join(&name), old.join(&name))?;
            displaced.push(name);
        }
        for name in replacements {
            fs::rename(new.join(&name), mods.join(&name))?;
            installed.push(name);
        }
        // Last fallible publication step: the old config remains in place until this succeeds.
        fs::rename(config, dir.join("server.json"))
    })();
    if let Err(err) = result {
        let mut rollback_errors = Vec::new();
        for name in installed.iter().rev() {
            if let Err(err) = fs::remove_file(mods.join(name)) {
                rollback_errors.push(err);
            }
        }
        for name in displaced.iter().rev() {
            if let Err(err) = fs::rename(old.join(name), mods.join(name)) {
                rollback_errors.push(err);
            }
        }
        if !rollback_errors.is_empty() {
            return Err(io::Error::other(format!(
                "deployment failed: {err}; rollback failed: {rollback_errors:?}; previous mods retained in {}",
                old.display()
            )));
        }
        if let Err(cleanup) = fs::remove_dir_all(&stage) {
            warn!("could not remove {}: {cleanup}", stage.display());
        }
        return Err(err);
    }
    if let Err(err) = fs::remove_dir_all(&stage) {
        warn!("could not remove {}: {err}", stage.display());
    }
    Ok(())
}

impl Servers {
    pub fn new(root: PathBuf, find_in: Vec<PathBuf>) -> Self {
        Self {
            root,
            find_in,
            managed: Mutex::new(HashMap::new()),
            java_ports: Arc::default(),
            shutting_down: AtomicBool::new(false),
        }
    }

    async fn entry(&self, name: &str) -> Arc<Mutex<Managed>> {
        self.managed
            .lock()
            .await
            .entry(server_key(name))
            .or_insert_with(|| Arc::new(Mutex::new(Managed::new())))
            .clone()
    }

    /// A managed server's folder, when there is one by that name.
    pub async fn folder(&self, name: &str) -> Option<PathBuf> {
        let dir = self.root.join(name);
        read_server_file(&dir).await.map(|_| dir)
    }

    /// Runs `change` on a stopped server's folder, holding the server so it can't start halfway
    /// through.
    pub async fn with_stopped(
        &self,
        name: &str,
        change: impl AsyncFnOnce(&Path) -> std::io::Result<()>,
    ) -> Result<(), (StatusCode, String)> {
        self.change_folder(name, true, change).await
    }

    pub async fn with_folder(
        &self,
        name: &str,
        change: impl AsyncFnOnce(&Path) -> io::Result<()>,
    ) -> Result<(), ServerError> {
        self.change_folder(name, false, change).await
    }

    async fn change_folder(
        &self,
        name: &str,
        stopped: bool,
        change: impl AsyncFnOnce(&Path) -> io::Result<()>,
    ) -> Result<(), ServerError> {
        let _busy = Busy::claim(name)?;
        let managed = self.entry(name).await;
        let guard = managed.lock().await;
        let dir = self.root.join(name);
        read_server_file(&dir).await.ok_or_else(|| missing(name))?;
        if stopped && guard.running.is_some() {
            return Err((StatusCode::CONFLICT, format!("Stop {name} first.")));
        }
        change(&dir).await.map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                (StatusCode::NOT_FOUND, err.to_string())
            } else {
                internal(err)
            }
        })
    }

    async fn set_port(&self, name: &str, port: u16) -> Result<(), ServerError> {
        let _busy = Busy::claim(name)?;
        let managed = self.entry(name).await;
        let mut guard = managed.lock().await;
        let dir = self.root.join(name);
        let mut file = read_server_file(&dir).await.ok_or_else(|| missing(name))?;
        if guard.running.is_some() {
            return Err((
                StatusCode::CONFLICT,
                format!("Stop {name} before changing its port."),
            ));
        }
        file.port = Some(port);
        write_server_file(&dir, &file).await.map_err(internal)?;
        guard.start_error = None;
        Ok(())
    }

    async fn set_restart_policy(
        &self,
        name: &str,
        policy: RestartPolicy,
    ) -> Result<RestartPolicy, ServerError> {
        let _busy = Busy::claim(name)?;
        let managed = self.entry(name).await;
        let mut guard = managed.lock().await;
        let dir = self.root.join(name);
        let mut file = read_server_file(&dir).await.ok_or_else(|| missing(name))?;
        let daily_changed = file.daily_restart != policy.daily_restart;
        file.auto_restart = policy.auto_restart;
        file.daily_restart.clone_from(&policy.daily_restart);
        write_server_file(&dir, &file).await.map_err(internal)?;
        if !policy.auto_restart {
            guard.retry_at = None;
        }
        if daily_changed {
            guard.pending_daily = None;
        }
        Ok(policy)
    }

    async fn delete(&self, name: &str) -> Result<(), ServerError> {
        let _busy = Busy::claim(name)?;
        let managed = self.entry(name).await;
        let mut guard = managed.lock().await;
        let dir = self.root.join(name);
        let metadata = tokio::fs::symlink_metadata(&dir).await.map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                missing(name)
            } else {
                internal(err)
            }
        })?;
        #[cfg(windows)]
        let is_redirect = {
            use std::os::windows::fs::MetadataExt;
            metadata.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
        };
        #[cfg(not(windows))]
        let is_redirect = metadata.is_symlink();
        if !metadata.is_dir() || is_redirect {
            return Err((
                StatusCode::CONFLICT,
                "The server folder must be a local directory.".into(),
            ));
        }
        let file = read_server_file(&dir).await.ok_or_else(|| missing(name))?;
        if guard.running.is_some() {
            return Err((
                StatusCode::CONFLICT,
                format!("Stop {name} before deleting it."),
            ));
        }
        crate::backups::purge_server(name).await?;
        if let Err(err) = tokio::fs::remove_dir_all(&dir).await {
            // Keep a partially removed server visible so deletion can be retried.
            if matches!(
                tokio::fs::try_exists(dir.join("server.json")).await,
                Ok(false)
            ) {
                let _ = write_server_file(&dir, &file).await;
            }
            return Err(internal(format!("Could not remove {name}: {err}")));
        }
        *guard = Managed::new();
        info!("deleted {name}");
        Ok(())
    }

    /// The console lines the agent keeps for a server, oldest first.
    pub async fn backlog(&self, name: &str) -> Option<Vec<String>> {
        let managed = self.existing(name).await?;
        let guard = managed.lock().await;
        Some(guard.backlog.iter().cloned().collect())
    }

    /// The kept lines of the running process, oldest first; empty when nothing runs.
    pub async fn run_backlog(&self, name: &str) -> Option<Vec<String>> {
        let managed = self.existing(name).await?;
        let guard = managed.lock().await;
        if guard.running.is_none() {
            return Some(Vec::new());
        }
        let skip = guard.backlog.len() - guard.run_lines;
        Some(guard.backlog.iter().skip(skip).cloned().collect())
    }

    pub async fn is_running(&self, name: &str) -> bool {
        match self.existing(name).await {
            Some(managed) => managed.lock().await.running.is_some(),
            None => false,
        }
    }

    /// Sends a console command to a running server.
    pub async fn command(&self, name: &str, line: &str) -> Result<(), (StatusCode, String)> {
        self.command_inner(name, line).await.map(drop)
    }

    /// Sends a console command and waits for a log line containing `expect`.
    pub async fn command_until(
        &self,
        name: &str,
        line: &str,
        expect: &str,
        wait: std::time::Duration,
    ) -> Result<(), (StatusCode, String)> {
        let mut lines = self.command_inner(name, line).await?;
        let found = async {
            loop {
                match lines.recv().await {
                    Ok(l) if l.contains(expect) => return true,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return false,
                }
            }
        };
        match tokio::time::timeout(wait, found).await {
            Ok(true) => Ok(()),
            _ => Err((
                StatusCode::GATEWAY_TIMEOUT,
                format!("{name} didn't answer {line:?} in time"),
            )),
        }
    }

    /// Subscribes to the log, then writes the command, so the answer can't be missed.
    pub(crate) async fn command_inner(
        &self,
        name: &str,
        line: &str,
    ) -> Result<broadcast::Receiver<String>, (StatusCode, String)> {
        let managed = self
            .existing(name)
            .await
            .ok_or((StatusCode::NOT_FOUND, format!("no server named {name}")))?;
        let mut guard = managed.lock().await;
        let lines = guard.lines.subscribe();
        let running = guard
            .running
            .as_mut()
            .ok_or((StatusCode::CONFLICT, format!("{name} isn't running")))?;
        running
            .stdin
            .write_all(format!("{line}\n").as_bytes())
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(lines)
    }

    /// Choose console or disk while holding the same lifecycle lock used for start/stop.
    pub(crate) async fn player_action(
        &self,
        name: &str,
        action: crate::players::Action,
        body: &crate::players::Moderation,
    ) -> Result<(), ServerError> {
        let _busy = Busy::claim(name)?;
        let managed = self.entry(name).await;
        let mut guard = managed.lock().await;
        let dir = self.root.join(name);
        read_server_file(&dir).await.ok_or_else(|| missing(name))?;
        if let Some(running) = guard.running.as_mut() {
            running
                .stdin
                .write_all(format!("{}\n", action.command(body)).as_bytes())
                .await
                .map_err(internal)?;
            return Ok(());
        }
        if action == crate::players::Action::Kick {
            return Err((StatusCode::CONFLICT, format!("{name} isn't running")));
        }
        crate::players::edit(&dir, action, body).await
    }

    /// The managed entry for a server folder that exists, so unknown names make no entries.
    async fn existing(&self, name: &str) -> Option<Arc<Mutex<Managed>>> {
        read_server_file(&self.root.join(name)).await?;
        Some(self.entry(name).await)
    }

    pub async fn list(&self) -> Vec<ServerInfo> {
        let mut out = Vec::new();
        let Ok(mut dir) = tokio::fs::read_dir(&self.root).await else {
            return out;
        };
        while let Ok(Some(entry)) = dir.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !valid_name(&name) {
                continue;
            }
            let managed = self.entry(&name).await;
            let managed = managed.lock().await;
            let Some(file) = read_server_file(&entry.path()).await else {
                continue;
            };
            let port = if file.port.is_some() {
                file.port
            } else {
                crate::pumpkin_config::read(&entry.path())
                    .await
                    .ok()
                    .and_then(|table| crate::pumpkin_config::java_address(&table).ok())
                    .map(|address| address.port())
            };
            let health = if managed.state == ServerState::Running {
                read_health(&entry.path()).await
            } else {
                None
            };
            let update_pending = match &managed.running {
                Some(running) if managed.state == ServerState::Running => match &running.program {
                    Some(program) => {
                        program
                            .update_pending(&server_exe(&entry.path(), &file))
                            .await
                    }
                    None => false,
                },
                _ => false,
            };
            out.push(ServerInfo {
                name,
                state: managed.state,
                pack: file.pack,
                port,
                pid: managed.running.as_ref().map(|r| r.pid),
                uptime_secs: managed
                    .running
                    .as_ref()
                    .map(|r| r.started.elapsed().as_secs()),
                exit_code: managed.exit_code,
                start_error: managed.start_error.clone(),
                health,
                update_pending,
                restarts: managed.restarts,
                external: false,
                program: None,
                folder: None,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));

        let ours: std::collections::HashSet<u32> = out.iter().filter_map(|s| s.pid).collect();
        let mut names: std::collections::HashSet<String> =
            out.iter().map(|s| s.name.clone()).collect();
        let running = crate::external::scan(&ours).await;
        let installed = crate::external::installed(&running, &self.find_in, &self.root).await;
        // Names key the app's rows, so a clash gets the port (or a number) added.
        let mut unique = |name: String, port: Option<u16>| {
            let mut out = name.clone();
            let mut n = 1;
            while names.contains(&out) {
                n += 1;
                out = match port {
                    Some(port) if n == 2 => format!("{name}:{port}"),
                    _ => format!("{name}-{n}"),
                };
            }
            names.insert(out.clone());
            out
        };
        for found in running {
            let name = unique(found.name, Some(found.port));
            out.push(ServerInfo {
                name,
                state: ServerState::Running,
                // The version the server reports ("Paper 1.21.4") stands in for a pack.
                pack: found.version,
                port: Some(found.port),
                pid: Some(found.pid),
                uptime_secs: None,
                exit_code: None,
                start_error: None,
                health: None,
                update_pending: false,
                restarts: 0,
                external: true,
                program: Some(found.program),
                folder: found.dir.map(|d| d.display().to_string()),
            });
        }
        for found in installed {
            out.push(ServerInfo {
                name: unique(found.name, found.port),
                state: ServerState::Stopped,
                pack: found.version,
                port: found.port,
                pid: None,
                uptime_secs: None,
                exit_code: None,
                start_error: None,
                health: None,
                update_pending: false,
                restarts: 0,
                external: true,
                program: found.program,
                folder: Some(found.dir.display().to_string()),
            });
        }
        out
    }

    async fn start(&self, name: &str) -> Result<Option<u16>, ServerError> {
        let _busy = Busy::claim(name)?;
        self.start_locked(name, false).await
    }

    async fn start_locked(&self, name: &str, automatic: bool) -> Result<Option<u16>, ServerError> {
        if automatic && self.shutting_down.load(Ordering::Acquire) {
            return Err((StatusCode::CONFLICT, "agent is shutting down".into()));
        }
        let dir = self.root.join(name);
        let managed = self.entry(name).await;
        let mut guard = managed.lock().await;
        let file = read_server_file(&dir).await.ok_or_else(|| missing(name))?;
        if guard.running.is_some() {
            return Err((StatusCode::CONFLICT, format!("{name} is already running")));
        }
        guard.retry_at = None;
        guard.pending_daily = None;
        if !automatic {
            // A manual start is an explicit new attempt after a crash loop.
            guard.crashes.clear();
        }
        guard.start_error = None;
        let address = crate::pumpkin_config::prepare_java(&dir, file.port)
            .await
            .map_err(internal)?;
        let mut ports = self.java_ports.lock().await;
        if let Some(address) = address {
            let port = address.port();
            let available = if let Some(owner) = ports.get(&port) {
                Err((StatusCode::CONFLICT, blocked_port(port, Some(owner))))
            } else {
                check_port(address).await
            };
            if let Err((status, message)) = available {
                guard.state = ServerState::Stopped;
                guard.exit_code = None;
                guard.start_error = Some(message.clone());
                return Err((status, message));
            }
        }
        // Health from the last run would look live until it goes stale.
        let _ = tokio::fs::remove_file(dir.join("stats.json")).await;
        let exe = server_exe(&dir, &file);
        let program = std::fs::metadata(&exe)
            .ok()
            .and_then(ProgramStamp::from_metadata);
        let mut child: Child = crate::command(&exe)
            .args(&file.args)
            .current_dir(&dir)
            .env("MODDEDMC_STATS", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("cannot start {}: {e}", exe.display()),
                )
            })?;
        let (Some(stdin), Some(stdout), Some(stderr), Some(pid)) = (
            child.stdin.take(),
            child.stdout.take(),
            child.stderr.take(),
            child.id(),
        ) else {
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "child has no pipes".into(),
            ));
        };
        info!("started {name} (pid {pid})");
        let (kill, mut kill_rx) = mpsc::channel::<oneshot::Sender<io::Result<()>>>(1);
        let (exit_tx, exit) = watch::channel(None);
        guard.state = ServerState::Starting;
        guard.exit_code = None;
        guard.run_lines = 0;
        if automatic {
            guard.restarts = guard.restarts.saturating_add(1);
        }
        guard.running = Some(Running {
            pid,
            program,
            stdin,
            started: Instant::now(),
            kill,
            exit,
        });
        let port = address.map(|address| address.port());
        if let Some(port) = port {
            ports.insert(port, name.to_owned());
        }
        drop(ports);
        drop(guard);

        let readers = [
            Box::new(stdout) as Box<dyn tokio::io::AsyncRead + Send + Unpin>,
            Box::new(stderr),
        ]
        .map(|stream| {
            let managed = managed.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stream).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let mut managed = managed.lock().await;
                    // Pumpkin logs this once it accepts players.
                    if managed.state == ServerState::Starting {
                        if line.contains("Started server") {
                            managed.state = ServerState::Running;
                        } else if let Some(port) = port
                            && line.contains(
                                "Make sure another instance of the server isn't already running",
                            )
                        {
                            managed.start_error = Some(blocked_port(port, None));
                        }
                    }
                    managed.push_line(line);
                }
            })
        });
        let ports = self.java_ports.clone();
        let name = name.to_owned();
        tokio::spawn(async move {
            let status = loop {
                tokio::select! {
                    biased;
                    status = child.wait() => break status,
                    Some(reply) = kill_rx.recv() => {
                        let _ = reply.send(child.start_kill());
                    }
                }
            };
            drop(kill_rx);
            let status = match status {
                Ok(status) => status,
                Err(err) => {
                    // Without confirmed exit, retain the running entry and port reservation.
                    warn!("{name}: cannot confirm child exit: {err}");
                    exit_tx.send_replace(Some(Err(err.to_string())));
                    return;
                }
            };
            // The bind error may still be in a pipe when the process exits.
            for reader in readers {
                let _ = reader.await;
            }
            let mut managed = managed.lock().await;
            let code = status.code();
            if let Some(port) = port {
                ports.lock().await.remove(&port);
            }
            let clean = managed.state == ServerState::Stopping || code == Some(0);
            let blocked = managed.start_error.is_some();
            managed.state = if clean || blocked {
                ServerState::Stopped
            } else {
                ServerState::Crashed
            };
            managed.running = None;
            managed.exit_code = if blocked { None } else { code };
            if managed.state == ServerState::Crashed {
                let now = Instant::now();
                let retry = restart_policy::record_crash(&mut managed.crashes, now);
                if read_server_file(&dir)
                    .await
                    .is_some_and(|file| file.auto_restart)
                {
                    if retry {
                        managed.retry_at = Some(now + restart_policy::RETRY_DELAY);
                    } else {
                        managed.push_line(
                            "[agent] auto-restart stopped after 3 crashes in 10 minutes".into(),
                        );
                    }
                }
            }
            managed.push_line(format!("[agent] {name} exited with {code:?}"));
            info!("{name} exited with {code:?}");
            exit_tx.send_replace(Some(Ok(())));
        });
        Ok(port)
    }

    async fn stop(&self, name: &str) -> Result<(), (StatusCode, String)> {
        let _busy = Busy::claim(name)?;
        if self.stop_locked(name).await? {
            Ok(())
        } else {
            Err((StatusCode::CONFLICT, format!("{name} is not running")))
        }
    }

    async fn stop_locked(&self, name: &str) -> Result<bool, ServerError> {
        let managed = self.entry(name).await;
        let (pid, kill, exit) = {
            let mut guard = managed.lock().await;
            let pending = guard.retry_at.take().is_some();
            guard.pending_daily = None;
            let Some(running) = guard.running.as_mut() else {
                if pending {
                    guard.state = ServerState::Stopped;
                }
                return Ok(pending);
            };
            if running.stdin.write_all(b"stop\n").await.is_err() {
                warn!("{name}: console closed; waiting for exit");
            }
            let process = (running.pid, running.kill.clone(), running.exit.clone());
            guard.state = ServerState::Stopping;
            process
        };
        stop_process(name, pid, kill, exit, STOP_TIMEOUT).await?;
        Ok(true)
    }

    pub async fn stop_all(&self) {
        self.shutting_down.store(true, Ordering::Release);
        let names: Vec<String> = self.managed.lock().await.keys().cloned().collect();
        for name in names {
            // Shutdown must not skip a server just because a backup is in progress.
            let _busy = loop {
                if let Ok(busy) = Busy::claim(&name) {
                    break busy;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            };
            let _ = self.stop_locked(&name).await;
        }
    }

    async fn restart(&self, name: &str) -> Result<Option<u16>, ServerError> {
        let _busy = Busy::claim(name)?;
        self.restart_locked(name, false).await
    }

    async fn restart_locked(
        &self,
        name: &str,
        automatic: bool,
    ) -> Result<Option<u16>, ServerError> {
        self.stop_locked(name).await?;
        self.start_locked(name, automatic).await
    }

    async fn claim_restart(
        &self,
        name: &str,
        managed: &Mutex<Managed>,
        local: Option<LocalMinute>,
    ) -> Option<(Busy, RestartAction)> {
        let dir = self.root.join(name);
        {
            let mut guard = managed.try_lock().ok()?;
            if guard.state != ServerState::Running && guard.retry_at.is_none() {
                return None;
            }
            let file = read_server_file(&dir).await?;
            guard.restart_action(&file, Instant::now(), local)?;
        }
        // Recheck after claiming Busy: a stop, policy change or deletion could have won.
        let busy = Busy::claim(name).ok()?;
        if self.shutting_down.load(Ordering::Acquire) {
            return None;
        }
        let action = {
            let mut guard = managed.lock().await;
            let file = read_server_file(&dir).await?;
            let action = guard.restart_action(&file, Instant::now(), local)?;
            match action {
                RestartAction::Crash => guard.retry_at = None,
                RestartAction::Daily(date) => {
                    guard.last_daily = Some(date);
                    guard.pending_daily = None;
                }
            }
            action
        };
        Some((busy, action))
    }

    async fn perform_restart(
        &self,
        name: &str,
        managed: &Mutex<Managed>,
        _busy: Busy,
        action: RestartAction,
    ) {
        if self.shutting_down.load(Ordering::Acquire) {
            return;
        }
        let result = match action {
            RestartAction::Crash => self.start_locked(name, true).await,
            RestartAction::Daily(_) => self.restart_locked(name, true).await,
        };
        match result {
            Ok(port) => {
                info!("{name}: automatic restart");
                if let Some(port) = port {
                    tokio::spawn(crate::playit::ensure_for(port));
                }
            }
            Err((_, message)) => {
                warn!("{name}: automatic restart failed: {message}");
                let mut guard = managed.lock().await;
                if matches!(action, RestartAction::Crash) {
                    guard.state = ServerState::Crashed;
                    guard.start_error = Some(message.clone());
                }
                guard.push_line(format!("[agent] automatic restart failed: {message}"));
            }
        }
    }

    /// Points a stopped server at a build and replaces its drop-in mods with the build's.
    async fn deploy(
        &self,
        name: &str,
        build: &Path,
        exe: PathBuf,
        pack: String,
    ) -> Result<(), (StatusCode, String)> {
        let _busy = Busy::claim(name)?;
        let dir = self.root.join(name);
        let managed = self.entry(name).await;
        // Held to the end, so nobody starts the server halfway through.
        let guard = managed.lock().await;
        let mut file = read_server_file(&dir).await.ok_or_else(|| missing(name))?;
        if guard.running.is_some() {
            return Err((StatusCode::CONFLICT, format!("stop {name} first")));
        }
        file.exe = exe;
        file.pack = Some(pack);
        let source = build.to_path_buf();
        tokio::task::spawn_blocking(move || deploy_files(&dir, &source, &file))
            .await
            .map_err(internal)?
            .map_err(internal)?;
        drop(guard);
        info!("{name} now runs {}", build.display());
        Ok(())
    }
}

/// A single supervisor for processes started by this agent.
pub async fn run_restart_policies(app: Arc<App>) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // Keep one supervisor task while allowing an unrelated server to restart during a slow stop.
    let mut pending = FuturesUnordered::new();
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if app.servers.shutting_down.load(Ordering::Acquire) {
                    // Let claimed operations release Busy before shutdown stops those servers.
                    while pending.next().await.is_some() {}
                    return;
                }
                let local = restart_policy::local_minute();
                let entries = app.servers.managed.lock().await.clone();
                for (name, managed) in entries {
                    if let Some((busy, action)) = app.servers.claim_restart(&name, &managed, local).await {
                        let app = app.clone();
                        pending.push(async move {
                            app.servers.perform_restart(&name, &managed, busy, action).await;
                        });
                    }
                }
            }
            _ = pending.next(), if !pending.is_empty() => {}
        }
    }
}

pub fn error(status: StatusCode, message: String) -> Response {
    (status, message).into_response()
}

#[derive(Deserialize)]
pub struct Deploy {
    build: String,
}

pub async fn deploy(
    State(app): State<Arc<App>>,
    UrlPath(name): UrlPath<String>,
    Json(body): Json<Deploy>,
) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    if !valid_name(&body.build) {
        return error(
            StatusCode::BAD_REQUEST,
            format!("bad build id {:?}", body.build),
        );
    }
    let build = crate::builds::root().join(&body.build);
    let Some((pack, version, exe)) = crate::builds::describe(&build).await else {
        return error(
            StatusCode::NOT_FOUND,
            format!("no build named {}", body.build),
        );
    };
    // Keep the operation guard through publication even if the client disconnects.
    let result = tokio::spawn(async move {
        crate::backups::before_change(&app, &name).await?;
        app.servers
            .deploy(&name, &build, exe, format!("{pack} {version}"))
            .await
    })
    .await
    .map_err(internal)
    .and_then(|result| result);
    match result {
        Ok(()) => StatusCode::OK.into_response(),
        Err((status, message)) => error(status, message),
    }
}

pub async fn list(State(app): State<Arc<App>>) -> Json<Vec<ServerInfo>> {
    Json(app.servers.list().await)
}

#[derive(Deserialize)]
pub struct CreateServer {
    name: String,
    /// World seed for a new world; only used when the server is made.
    #[serde(default)]
    seed: Option<String>,
    #[serde(flatten)]
    settings: crate::settings::CreationSettings,
    #[serde(flatten)]
    file: ServerFile,
}

#[cfg(test)]
#[test]
fn create_settings_are_optional_and_validated() {
    let old: CreateServer = serde_json::from_str(r#"{"name":"test","exe":"server.exe"}"#).unwrap();
    old.settings.validate().unwrap();
    let mut table = toml::Table::new();
    old.settings.apply(&mut table);
    assert!(table.is_empty());

    let new: CreateServer = serde_json::from_str(r#"{"name":"test","exe":"server.exe","seed":"123","port":25566,"gamemode":"Creative","difficulty":"Hard","hardcore":true,"world_type":"default"}"#).unwrap();
    new.settings.validate().unwrap();
    assert_eq!(new.seed.as_deref(), Some("123"));
    assert_eq!(new.file.port, Some(25566));
    new.settings.apply(&mut table);
    assert_eq!(table["default_gamemode"].as_str(), Some("Creative"));
    assert_eq!(table["default_difficulty"].as_str(), Some("Hard"));
    assert_eq!(table["hardcore"].as_bool(), Some(true));
    assert!(!table.contains_key("world_type"));

    for (key, value) in [
        ("gamemode", "Unknown"),
        ("difficulty", "Unknown"),
        ("world_type", "flat"),
    ] {
        let mut body = serde_json::json!({"name":"test","exe":"server.exe"});
        body[key] = serde_json::json!(value);
        let invalid: CreateServer = serde_json::from_value(body).unwrap();
        assert!(invalid.settings.validate().is_err());
    }
}

pub async fn create(State(app): State<Arc<App>>, Json(body): Json<CreateServer>) -> Response {
    if !valid_name(&body.name) {
        return error(
            StatusCode::BAD_REQUEST,
            format!("bad server name {:?}", body.name),
        );
    }
    if body.file.port == Some(0) {
        return error(
            StatusCode::BAD_REQUEST,
            "Choose a port from 1 to 65535.".into(),
        );
    }
    if let Err(message) = body.settings.validate() {
        return error(StatusCode::BAD_REQUEST, message);
    }
    if body
        .file
        .daily_restart
        .as_deref()
        .is_some_and(|time| restart_policy::parse_time(time).is_none())
    {
        return error(
            StatusCode::BAD_REQUEST,
            "daily_restart must be HH:MM (24-hour local time)".into(),
        );
    }
    let _busy = match Busy::claim(&body.name) {
        Ok(busy) => busy,
        Err((status, message)) => return error(status, message),
    };
    let managed = app.servers.entry(&body.name).await;
    let _guard = managed.lock().await;
    let dir = app.servers.root.join(&body.name);
    match tokio::fs::try_exists(dir.join("server.json")).await {
        Ok(true) => {
            return error(
                StatusCode::CONFLICT,
                format!("{} already exists", body.name),
            );
        }
        Ok(false) => {}
        Err(err) => return error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    // A folder that already has a config (an imported server) keeps it.
    if !tokio::fs::try_exists(dir.join("pumpkin.toml"))
        .await
        .unwrap_or(true)
        && let Err(e) = crate::pumpkin_config::defaults(
            &dir,
            body.file.port,
            body.seed.as_deref(),
            &body.settings,
        )
        .await
    {
        return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    if let Err(err) = write_server_file(&dir, &body.file).await {
        return error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string());
    }
    StatusCode::CREATED.into_response()
}

#[derive(Deserialize)]
pub struct PortSetting {
    port: u16,
}

pub async fn set_port(
    State(app): State<Arc<App>>,
    UrlPath(name): UrlPath<String>,
    Json(body): Json<PortSetting>,
) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    if body.port == 0 {
        return error(
            StatusCode::BAD_REQUEST,
            "Choose a port from 1 to 65535.".into(),
        );
    }
    match app.servers.set_port(&name, body.port).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err((status, message)) => error(status, message),
    }
}

pub async fn get_restart_policy(
    State(app): State<Arc<App>>,
    UrlPath(name): UrlPath<String>,
) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    match read_server_file(&app.servers.root.join(&name)).await {
        Some(file) => Json(file.restart_policy()).into_response(),
        None => error(StatusCode::NOT_FOUND, format!("no server named {name}")),
    }
}

pub async fn put_restart_policy(
    State(app): State<Arc<App>>,
    UrlPath(name): UrlPath<String>,
    Json(policy): Json<RestartPolicy>,
) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    if policy
        .daily_restart
        .as_deref()
        .is_some_and(|time| restart_policy::parse_time(time).is_none())
    {
        return error(
            StatusCode::BAD_REQUEST,
            "daily_restart must be HH:MM (24-hour local time)".into(),
        );
    }
    match app.servers.set_restart_policy(&name, policy).await {
        Ok(policy) => Json(policy).into_response(),
        Err((status, message)) => error(status, message),
    }
}

pub async fn delete(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    let result = tokio::spawn(async move { app.servers.delete(&name).await })
        .await
        .map_err(internal)
        .and_then(|result| result);
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err((status, message)) => error(status, message),
    }
}

pub fn bad_name(name: &str) -> Option<Response> {
    if valid_name(name) {
        None
    } else {
        Some(error(
            StatusCode::BAD_REQUEST,
            format!("bad server name {name:?}"),
        ))
    }
}

pub async fn start(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    let result = tokio::spawn(async move { app.servers.start(&name).await })
        .await
        .map_err(internal)
        .and_then(|result| result);
    match result {
        Ok(port) => started(port),
        Err((status, message)) => error(status, message),
    }
}

pub async fn stop(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    let result = tokio::spawn(async move { app.servers.stop(&name).await })
        .await
        .map_err(internal)
        .and_then(|result| result);
    match result {
        Ok(()) => StatusCode::OK.into_response(),
        Err((status, message)) => error(status, message),
    }
}

pub async fn restart(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    let result = tokio::spawn(async move { app.servers.restart(&name).await })
        .await
        .map_err(internal)
        .and_then(|result| result);
    match result {
        Ok(port) => started(port),
        Err((status, message)) => error(status, message),
    }
}

fn started(port: Option<u16>) -> Response {
    // Friends joining through playit need it running too.
    if let Some(port) = port {
        tokio::spawn(crate::playit::ensure_for(port));
    }
    StatusCode::ACCEPTED.into_response()
}

#[derive(Serialize)]
pub struct Stats {
    state: ServerState,
    rss_bytes: Option<u64>,
    cpu_percent: Option<f32>,
    uptime_secs: Option<u64>,
    health: Option<Health>,
}

pub async fn stats(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    let Some(managed) = app.servers.existing(&name).await else {
        return error(StatusCode::NOT_FOUND, format!("no server named {name}"));
    };
    let (state, pid, uptime) = {
        let managed = managed.lock().await;
        (
            managed.state,
            managed.running.as_ref().map(|r| r.pid),
            managed
                .running
                .as_ref()
                .map(|r| r.started.elapsed().as_secs()),
        )
    };
    let (rss_bytes, cpu_percent) = match pid {
        Some(pid) => 'sample: {
            let pid = Pid::from_u32(pid);
            let Ok(mut system) = System::new() else {
                break 'sample (None, None);
            };
            let kind = ProcessRefreshKind::nothing().with_memory().with_cpu();
            // CPU use needs two samples.
            system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, kind);
            tokio::time::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL).await;
            system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, kind);
            system
                .process(pid)
                .map_or((None, None), |p| (Some(p.memory()), Some(p.cpu_usage())))
        }
        None => (None, None),
    };
    let health = if state == ServerState::Running {
        read_health(&app.servers.root.join(&name)).await
    } else {
        None
    };
    Json(Stats {
        state,
        rss_bytes,
        cpu_percent,
        uptime_secs: uptime,
        health,
    })
    .into_response()
}

pub async fn console(
    State(app): State<Arc<App>>,
    UrlPath(name): UrlPath<String>,
    upgrade: WebSocketUpgrade,
) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    let Some(managed) = app.servers.existing(&name).await else {
        return error(StatusCode::NOT_FOUND, format!("no server named {name}"));
    };
    upgrade.on_upgrade(move |socket| console_session(socket, managed))
}

async fn console_session(mut socket: WebSocket, managed: Arc<Mutex<Managed>>) {
    let (backlog, mut lines) = {
        let managed = managed.lock().await;
        (managed.backlog.clone(), managed.lines.subscribe())
    };
    for line in backlog {
        if socket.send(Message::Text(line.into())).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            line = lines.recv() => match line {
                Ok(line) => {
                    if socket.send(Message::Text(line.into())).await.is_err() {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    let note = format!("[agent] skipped {skipped} lines");
                    if socket.send(Message::Text(note.into())).await.is_err() {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return,
            },
            message = socket.recv() => match message {
                Some(Ok(Message::Text(command))) => {
                    let mut managed = managed.lock().await;
                    if let Some(running) = managed.running.as_mut() {
                        let line = format!("{}\n", command.trim_end());
                        let _ = running.stdin.write_all(line.as_bytes()).await;
                    }
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None => return,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_policy_defaults_and_daily_gate() {
        let mut file: ServerFile = serde_json::from_str(r#"{"exe":"server"}"#).unwrap();
        assert!(!file.auto_restart);
        assert!(file.daily_restart.is_none());
        file.daily_restart = Some("02:30".into());
        let now = Instant::now();
        let local = LocalMinute {
            date: 20261208,
            minute: 150,
        };
        let mut managed = Managed::new();
        assert!(managed.restart_action(&file, now, Some(local)).is_none());
        managed.state = ServerState::Running;
        assert!(matches!(
            managed.restart_action(&file, now, Some(local)),
            Some(RestartAction::Daily(20261208))
        ));
        assert!(matches!(
            managed.restart_action(
                &file,
                now,
                Some(LocalMinute {
                    minute: 151,
                    ..local
                })
            ),
            Some(RestartAction::Daily(20261208))
        ));
        file.daily_restart = Some("02:32".into());
        assert!(
            managed
                .restart_action(
                    &file,
                    now,
                    Some(LocalMinute {
                        minute: 151,
                        ..local
                    })
                )
                .is_none()
        );
        file.daily_restart = Some("02:30".into());
        managed.last_daily = Some(local.date);
        assert!(managed.restart_action(&file, now, Some(local)).is_none());
        assert!(matches!(
            managed.restart_action(
                &file,
                now,
                Some(LocalMinute {
                    date: 20261209,
                    ..local
                })
            ),
            Some(RestartAction::Daily(20261209))
        ));
    }

    #[tokio::test]
    async fn crash_supervisor_retries_and_manual_stop_cancels_pending_retry() {
        let root = std::env::temp_dir().join(format!("agent-restart-{}", std::process::id()));
        let name = "restart-policy-test";
        let dir = root.join(name);
        tokio::fs::create_dir_all(&dir).await.unwrap();
        // A short-lived test process with no Java listener, not a real server.
        #[cfg(windows)]
        let (exe, args) = (
            std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into()),
            vec!["/C".into(), "exit".into(), "/B".into(), "7".into()],
        );
        #[cfg(unix)]
        let (exe, args) = ("/bin/sh".to_string(), vec!["-c".into(), "exit 7".into()]);
        let file = ServerFile {
            exe: exe.into(),
            args,
            pack: None,
            port: None,
            auto_restart: true,
            daily_restart: None,
        };
        write_server_file(&dir, &file).await.unwrap();
        tokio::fs::write(
            dir.join("pumpkin.toml"),
            "[networking.java]\nenabled = false\n",
        )
        .await
        .unwrap();
        let servers = Servers::new(root.clone(), Vec::new());
        servers.start(name).await.unwrap();
        let managed = servers.entry(name).await;
        async fn crashed(managed: &Mutex<Managed>) {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    if managed.lock().await.state == ServerState::Crashed {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
        }
        crashed(&managed).await;
        {
            let guard = managed.lock().await;
            assert!(guard.retry_at.unwrap() > Instant::now());
            assert_eq!(guard.restarts, 0);
        }
        // Advance the retry deadline without sleeping five seconds in the unit test.
        managed.lock().await.retry_at = Some(Instant::now());
        let (busy, action) = servers.claim_restart(name, &managed, None).await.unwrap();
        servers.perform_restart(name, &managed, busy, action).await;
        crashed(&managed).await;
        assert_eq!(managed.lock().await.restarts, 1);
        servers.stop(name).await.unwrap();
        assert!(servers.claim_restart(name, &managed, None).await.is_none());
        {
            let guard = managed.lock().await;
            assert!(guard.state == ServerState::Stopped);
            assert!(guard.retry_at.is_none());
            assert_eq!(guard.restarts, 1);
        }
        tokio::fs::remove_dir_all(root).await.unwrap();
    }

    #[tokio::test]
    async fn program_update_pending_after_rename_swap() {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("agent-program-stamp-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("server");
        let staged = dir.join("staged");
        let old = dir.join("old");
        fs::write(&exe, b"old").unwrap();
        let launched = ProgramStamp::from_metadata(fs::metadata(&exe).unwrap()).unwrap();
        assert!(!launched.update_pending(&exe).await);

        // An install can replace a program with another of exactly the same size.
        fs::write(&staged, b"new").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&staged)
            .unwrap()
            .set_modified(launched.modified + Duration::from_secs(10))
            .unwrap();
        fs::rename(&exe, &old).unwrap();
        assert!(!launched.update_pending(&exe).await);
        fs::rename(&staged, &exe).unwrap();
        assert!(launched.update_pending(&exe).await);
        let restarted = ProgramStamp::from_metadata(fs::metadata(&exe).unwrap()).unwrap();
        assert!(!restarted.update_pending(&exe).await);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn server_info_defaults_update_pending_for_older_agents() {
        let info: ServerInfo =
            serde_json::from_str(r#"{"name":"test","state":"running","external":false}"#).unwrap();
        assert!(!info.update_pending);
        assert_eq!(info.restarts, 0);
    }

    #[tokio::test]
    async fn forced_stop_waits_for_exit_and_propagates_kill_failure() {
        let (kill, mut requests) = mpsc::channel(1);
        let (exit_tx, exit) = watch::channel(None);
        let stopping = tokio::spawn(stop_process("test", 42, kill, exit, Duration::ZERO));
        let reply = requests.recv().await.unwrap();
        reply.send(Ok(())).unwrap();
        tokio::task::yield_now().await;
        assert!(
            !stopping.is_finished(),
            "kill request is not exit confirmation"
        );
        exit_tx.send_replace(Some(Ok(())));
        assert!(stopping.await.unwrap().is_ok());

        let (kill, mut requests) = mpsc::channel(1);
        let (_exit_tx, exit) = watch::channel(None);
        let stopping = tokio::spawn(stop_process("test", 42, kill, exit, Duration::ZERO));
        let reply = requests.recv().await.unwrap();
        reply.send(Err(io::Error::other("kill failed"))).unwrap();
        assert_eq!(
            stopping.await.unwrap().unwrap_err().0,
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    #[test]
    fn deploy_preserves_existing_mods_until_replacement_is_ready() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("agent-deploy-{}", std::process::id()));
        let dir = root.join("server");
        let build = root.join("build");
        let mods = dir.join("mods");
        fs::create_dir_all(&mods).unwrap();
        fs::create_dir_all(&build).unwrap();
        fs::write(mods.join("old.mmc"), b"old").unwrap();
        fs::write(mods.join("keep.jar"), b"keep").unwrap();
        fs::write(dir.join("server.json"), b"old config").unwrap();
        let file = ServerFile {
            exe: "new-server".into(),
            args: Vec::new(),
            pack: Some("new pack".into()),
            port: None,
            auto_restart: false,
            daily_restart: None,
        };

        // A source path that cannot be enumerated must not be treated as an empty pack.
        fs::write(build.join("mods"), b"not a directory").unwrap();
        assert!(deploy_files(&dir, &build, &file).is_err());
        fs::remove_file(build.join("mods")).unwrap();
        fs::create_dir_all(build.join("mods/broken.mmc")).unwrap();
        fs::write(build.join("mods/new.mmc"), b"new").unwrap();
        assert!(deploy_files(&dir, &build, &file).is_err());
        assert_eq!(fs::read(mods.join("old.mmc")).unwrap(), b"old");
        assert_eq!(fs::read(dir.join("server.json")).unwrap(), b"old config");
        assert!(!mods.join("new.mmc").exists());

        // Force final config publication to fail after mods have been exchanged.
        fs::remove_dir(build.join("mods/broken.mmc")).unwrap();
        fs::remove_file(dir.join("server.json")).unwrap();
        fs::create_dir(dir.join("server.json")).unwrap();
        assert!(deploy_files(&dir, &build, &file).is_err());
        assert_eq!(fs::read(mods.join("old.mmc")).unwrap(), b"old");
        assert!(!mods.join("new.mmc").exists());
        assert!(!dir.join(".deploy").exists());

        fs::remove_dir(dir.join("server.json")).unwrap();
        fs::write(dir.join("server.json"), b"old config").unwrap();
        deploy_files(&dir, &build, &file).unwrap();
        assert!(!mods.join("old.mmc").exists());
        assert_eq!(fs::read(mods.join("new.mmc")).unwrap(), b"new");
        assert_eq!(fs::read(mods.join("keep.jar")).unwrap(), b"keep");
        let saved: ServerFile =
            serde_json::from_slice(&fs::read(dir.join("server.json")).unwrap()).unwrap();
        assert_eq!(saved.pack, file.pack);
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn backup_excludes_lifecycle_and_folder_mutations() {
        let name = "backup-exclusion-test";
        let servers = Servers::new(PathBuf::new(), Vec::new());
        let busy = Busy::claim(name).unwrap();
        assert_eq!(
            servers.start(name).await.unwrap_err().0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            servers.stop(name).await.unwrap_err().0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            servers.restart(name).await.unwrap_err().0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            servers.set_port(name, 1234).await.unwrap_err().0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            servers.delete(name).await.unwrap_err().0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            servers
                .deploy(name, Path::new("missing"), PathBuf::new(), String::new())
                .await
                .unwrap_err()
                .0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            servers
                .with_stopped(name, async |_| panic!("folder mutation ran"))
                .await
                .unwrap_err()
                .0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            servers
                .with_folder(name, async |_| panic!("folder mutation ran"))
                .await
                .unwrap_err()
                .0,
            StatusCode::CONFLICT
        );
        assert!(Busy::claim("unrelated-server").is_ok());
        drop(busy);
        assert!(Busy::claim(name).is_ok());
    }

    #[tokio::test]
    async fn busy_java_port_blocks_a_stopped_server_and_can_be_changed() {
        let root = std::env::temp_dir().join(format!("agent-server-port-{}", std::process::id()));
        let dir = root.join("test");
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let file = ServerFile {
            exe: "missing-server".into(),
            args: Vec::new(),
            pack: None,
            port: Some(port),
            auto_restart: false,
            daily_restart: None,
        };
        write_server_file(&dir, &file).await.unwrap();
        let servers = Servers::new(root.clone(), Vec::new());

        let (status, message) = servers.start("test").await.unwrap_err();
        assert_eq!(status, StatusCode::CONFLICT, "{message}");
        assert!(message.contains(&format!("Java port {port} is already in use")));
        let managed = servers.entry("test").await;
        {
            let guard = managed.lock().await;
            assert!(guard.state == ServerState::Stopped && guard.running.is_none());
            assert_eq!(guard.start_error.as_deref(), Some(message.as_str()));
        }

        drop(listener);
        let new_port = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        servers.set_port("test", new_port).await.unwrap();
        assert_eq!(read_server_file(&dir).await.unwrap().port, Some(new_port));
        assert!(managed.lock().await.start_error.is_none());
        assert_eq!(
            servers.start("test").await.unwrap_err().0,
            StatusCode::INTERNAL_SERVER_ERROR
        );
        let table = crate::pumpkin_config::read(&dir).await.unwrap();
        assert_eq!(
            crate::pumpkin_config::java_address(&table).unwrap().port(),
            new_port
        );
        tokio::fs::remove_dir_all(root).await.unwrap();
    }
}
