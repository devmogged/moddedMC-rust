//! Graphical scenario execution against a native subject or a Java oracle.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use moddedmc_harness::{
    client_process::{OwnedLauncher, ProcessSample, gpu_metrics},
    client_run::{ClientReport, ClientSlot, Metrics, RunArtifacts, Status, StepReport},
    client_wire::{Reply, Wire},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    oracle,
    process::{Server, ServerProgram},
    runner::{Bot, expect, rejection},
    scenario::{self, Action, ClientAction, Fixture, Scenario},
};

const USERNAME: &str = "TestClient";

pub struct Options {
    pub subject: ServerProgram,
    pub mods: Option<PathBuf>,
    pub launcher: PathBuf,
    pub bot: PathBuf,
    pub target: PathBuf,
    pub cache: PathBuf,
    pub port: u16,
    pub startup_timeout: Duration,
    pub uncapped: bool,
}

#[derive(Deserialize)]
struct Ready {
    protocol: u32,
    host: String,
    port: u16,
    pid: u32,
    username: String,
}

struct Client {
    launcher: OwnedLauncher,
    wire: Wire,
    pid: u32,
    initial_sample: Option<ProcessSample>,
}

impl Client {
    fn start(
        options: &Options,
        artifacts: &RunArtifacts,
        scenario: &Scenario,
        warm_diagnostic: bool,
    ) -> Result<Self, String> {
        // Three independently generated UUIDs provide more than 256 random bits.
        let token = format!(
            "{}{}{}",
            Uuid::new_v4().simple(),
            Uuid::new_v4().simple(),
            Uuid::new_v4().simple()
        );
        #[cfg(target_os = "linux")]
        let mut command = {
            let mut guard =
                Command::new(std::env::current_exe().map_err(|error| error.to_string())?);
            guard.arg(moddedmc_harness::linux_client::STOCK_MODE);
            guard
        };
        #[cfg(not(target_os = "linux"))]
        let mut command = Command::new("powershell.exe");
        command
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-File"])
            .arg(&options.launcher)
            .arg("-RunDir")
            .arg(&artifacts.client_directory)
            .args(["-Port", "0", "-Username", USERNAME])
            .env("MODDEDMC_TESTKIT_TOKEN", &token);
        if options.uncapped {
            command.arg("-Uncapped");
        }
        // The launcher must create a new game directory itself. Keep the
        // bounded, isolated fixture copy alive until it has launched the JVM.
        let fixtures = stage_client_fixtures(scenario, &artifacts.client_directory)?;
        if let Some(dir) = &fixtures {
            command.arg("-ConfigFixtureDir").arg(dir.path());
        }
        let launcher_log = if warm_diagnostic {
            // A separate owned cache sibling cannot be pruned by another slot
            // evaluating the same scenario while this JVM is still alive.
            artifacts.client_directory.with_extension("warm-session-launcher.log")
        } else {
            artifacts.directory.join("launcher.log")
        };
        let mut launcher = OwnedLauncher::spawn_client(command, &launcher_log)?;
        let deadline = Instant::now() + options.startup_timeout;
        let ready = loop {
            if let Some(status) = launcher.exited()? {
                return Err(format!("client launcher exited before readiness: {status}"));
            }
            match fs::read(artifacts.client_directory.join("ready.json")) {
                Ok(bytes) => {
                    let ready: Ready = serde_json::from_slice(&bytes)
                        .map_err(|_| "invalid client readiness file")?;
                    if ready.protocol != 1
                        || ready.host != "127.0.0.1"
                        || ready.port == 0
                        || ready.pid == 0
                        || ready.username != USERNAME
                    {
                        return Err("invalid client readiness metadata".into());
                    }
                    break ready;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("reading client readiness: {error}")),
            }
            if Instant::now() >= deadline {
                return Err("client readiness deadline exceeded".into());
            }
            thread::sleep(Duration::from_millis(100));
        };
        let mut wire = Wire::connect(ready.port, Duration::from_secs(3))?;
        wire.hello(&token)?;
        Ok(Self {
            launcher,
            wire,
            pid: ready.pid,
            initial_sample: ProcessSample::capture(ready.pid),
        })
    }

    fn stop(&mut self, metrics: &mut Metrics) -> Result<(), String> {
        if let Some(sample) = ProcessSample::capture(self.pid) {
            metrics.process_ram_bytes = Some(sample.ram_bytes);
            metrics.process_cpu_percent = self
                .initial_sample
                .as_ref()
                .and_then(|initial| sample.cpu_percent_since(initial));
        }
        metrics.gpus = gpu_metrics();
        if metrics.frames.is_none()
            && let Ok(reply) = self
                .wire
                .request("frame_stats", &json!({"frames":60}), 5000)
        {
            record_metrics(metrics, "frame_stats", &reply);
        }
        if metrics.heap_used_bytes.is_none()
            && let Ok(reply) = self.wire.request("jvm_stats", &json!({}), 3000)
        {
            record_metrics(metrics, "jvm_stats", &reply);
        }
        let _ = self.wire.request("shutdown", &json!({}), 3000);
        match self.launcher.wait(Duration::from_secs(10)) {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(format!("client launcher exited unsuccessfully: {status}")),
            Err(error) => {
                self.launcher.terminate()?;
                Err(format!(
                    "client launcher did not stop after shutdown and was terminated: {error}"
                ))
            }
        }
    }
}

struct Run<'a> {
    options: &'a Options,
    scenario: &'a Scenario,
    artifacts: &'a RunArtifacts,
    server: Option<Server>,
    client: Option<Client>,
    peers: BTreeMap<String, Bot>,
    peer_logs: Vec<PathBuf>,
    elapsed: u64,
    restarts: usize,
    last: Option<Value>,
    connected: bool,
    live: Option<Instant>,
    warm_diagnostic: bool,
    // Failed startup or teardown can have dropped an owned process whose
    // destructor cannot prove its exit. Do not launch a successor batch case.
    // Ordinary single-client reports still use their existing result semantics.
    owned_teardown_uncertain: bool,
}

fn warm_disconnect_confirmed(reply: &Reply) -> bool {
    reply.status == "PASS"
        && reply.error.is_none()
        && reply.result.get("connected").and_then(Value::as_bool) == Some(false)
        && reply.result.get("dimension") == Some(&Value::Null)
        && reply.result.get("username").and_then(Value::as_str) == Some(USERNAME)
}

impl Run<'_> {
    fn stop_or_disconnect_client(&mut self, metrics: &mut Metrics) -> Result<(), String> {
        if self.warm_diagnostic {
            // Always obtain the actual disconnected-state receipt, even when
            // the scenario has already sent its own disconnect.
            let client = self.client.as_mut().ok_or("warm client is not running")?;
            let reply = client.wire.request("disconnect", &json!({}), 15_000)?;
            if !warm_disconnect_confirmed(&reply) {
                return Err("warm client did not confirm a disconnected state".into());
            }
            self.connected = false;
        } else if let Some(mut client) = self.client.take() {
            let result = client.stop(metrics);
            if result.is_err() {
                self.owned_teardown_uncertain = true;
            }
            result?;
            self.connected = false;
        }
        Ok(())
    }

    fn step(
        &mut self,
        action: &Action,
        metrics: &mut Metrics,
    ) -> Result<(Status, Option<Value>, Option<String>), String> {
        if self.live.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err("live visual window exceeded its deadline".into());
        }
        let result = match action {
            Action::Start => {
                let mut server = Server::start_at(
                    &self.options.subject,
                    self.scenario,
                    self.artifacts.directory.join("server"),
                    self.options.mods.as_deref(),
                    Some(self.options.port),
                )?;
                server.prepare(self.scenario)?;
                self.server = Some(server);
                if self.client.is_none() {
                    self.client = Some(Client::start(
                        self.options,
                        self.artifacts,
                        self.scenario,
                        self.warm_diagnostic,
                    )?);
                }
                None
            }
            Action::Stop => {
                self.stop_peers()?;
                self.stop_or_disconnect_client(metrics)?;
                self.stop_owned_server()?;
                None
            }
            Action::Restart => {
                if self.connected {
                    return Err(
                        "disconnect the graphical client before restarting the server".into(),
                    );
                }
                self.stop_peers()?;
                let server = self.server.take().ok_or("server is not running")?;
                self.restarts += 1;
                let restarted = server.restart_client(&self.options.subject, self.restarts);
                if restarted.is_err() {
                    self.owned_teardown_uncertain = true;
                }
                self.server = Some(restarted?);
                self.elapsed = 0;
                None
            }
            Action::UpdateConfig(file) => {
                self.server.as_ref().ok_or("server is not running")?;
                replace_config_fixture(&self.artifacts.directory.join("server"), file)?;
                None
            }
            Action::Command(command) | Action::Probe(command) => {
                let command = if matches!(self.options.subject, ServerProgram::Oracle(_)) {
                    oracle::rewrite(command, &self.scenario.ids, true)
                } else {
                    command.clone()
                };
                let server = self.server.as_mut().ok_or("server is not running")?;
                let output = server.command(&command)?;
                if rejection(&output) {
                    return Ok((
                        Status::Fail,
                        Some(json!({"output":output})),
                        Some("server rejected command".into()),
                    ));
                }
                Some(json!({"output":output}))
            }
            Action::Expect(regex) => {
                let server = self.server.as_mut().ok_or("server is not running")?;
                // Drain pending console feedback through the existing fence.
                server.command("time query gametime")?;
                let found = expect(server, regex);
                if found.is_none() {
                    return Ok((
                        Status::Fail,
                        None,
                        Some(format!("console did not match {regex}")),
                    ));
                }
                Some(json!({"line":found}))
            }
            Action::ExpectStartup(regex) => return self.startup_receipt(regex),
            Action::Tick(count) => {
                let server = self.server.as_mut().ok_or("server is not running")?;
                advance(server, &mut self.elapsed, *count)?;
                None
            }
            Action::Join(name) => Some(self.join_peer(name)?),
            Action::Bot { name, input } => Some(self.peer_action(name, input)?),
            Action::Live(timeout_ms) => Some(self.begin_live(*timeout_ms)?),
            Action::Freeze => Some(self.freeze_live()?),
            Action::Client(action) => return self.client_step(action, metrics),
            Action::Snapshot { .. } => {
                return Ok((
                    Status::Blocked,
                    None,
                    Some("unsupported subject-only scenario step".into()),
                ));
            }
        };
        Ok((Status::Pass, result, None))
    }

    fn startup_receipt(
        &mut self,
        regex: &regex::Regex,
    ) -> Result<(Status, Option<Value>, Option<String>), String> {
        let server = self.server.as_mut().ok_or("server is not running")?;
        let Some(line) = server.expect_startup(regex) else {
            return Ok((
                Status::Fail,
                None,
                Some(format!("current startup console did not match {regex}")),
            ));
        };
        Ok((Status::Pass, Some(json!({"line":line})), None))
    }

    fn join_peer(&mut self, name: &str) -> Result<Value, String> {
        let server = self.server.as_mut().ok_or("server is not running")?;
        if self.live.is_none() {
            server.verify_clock(self.elapsed)?;
        }
        let key = name.to_ascii_lowercase();
        if name.eq_ignore_ascii_case(USERNAME) || self.peers.contains_key(&key) {
            return Err(format!("peer name already in use: {name}"));
        }
        let log = format!("bot-{name}-{}", self.restarts);
        self.peer_logs
            .push(PathBuf::from(format!("server/{log}.log")));
        let peer = Bot::join(&self.options.bot, server, name, false, &log);
        if peer.is_err() {
            self.owned_teardown_uncertain = true;
        }
        self.peers.insert(key, peer?);
        if self.live.is_none() {
            server.verify_clock(self.elapsed)?;
        }
        Ok(json!({"peer":name}))
    }

    fn peer_action(&mut self, name: &str, input: &str) -> Result<Value, String> {
        let server = self.server.as_mut().ok_or("server is not running")?;
        if self.live.is_none() {
            server.verify_clock(self.elapsed)?;
        }
        self.peers
            .get_mut(&name.to_ascii_lowercase())
            .ok_or_else(|| format!("unknown peer {name}"))?
            .action(input)?;
        if self.live.is_none() {
            server.verify_clock(self.elapsed)?;
        }
        Ok(json!({"peer":name,"action":input}))
    }

    fn stop_owned_server(&mut self) -> Result<(), String> {
        let Some(mut server) = self.server.take() else {
            return Ok(());
        };
        let result = server.request_stop().and_then(|()| server.finish_stop());
        if result.is_err() {
            self.owned_teardown_uncertain = true;
        }
        result
    }

    fn stop_peers(&mut self) -> Result<(), String> {
        let mut result = Ok(());
        for (_, peer) in std::mem::take(&mut self.peers) {
            result = result.and(peer.stop());
        }
        if result.is_err() {
            self.owned_teardown_uncertain = true;
        }
        result
    }

    fn begin_live(&mut self, timeout_ms: u64) -> Result<Value, String> {
        let server = self.server.as_mut().ok_or("server is not running")?;
        server.verify_clock(self.elapsed)?;
        self.live = Some(Instant::now() + Duration::from_millis(timeout_ms));
        server.require("tick unfreeze", "The game is running normally")?;
        Ok(json!({"timeout_ms": timeout_ms}))
    }

    fn freeze_live(&mut self) -> Result<Value, String> {
        let server = self.server.as_mut().ok_or("server is not running")?;
        server.require("tick freeze", "The game is frozen")?;
        if self.live.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err("live visual window exceeded its deadline while freezing".into());
        }
        let clock = server.settled_frozen_clock()?;
        let elapsed = clock
            .checked_sub(server.origin)
            .ok_or("game clock went backwards")?;
        let live_ticks = elapsed
            .checked_sub(self.elapsed)
            .ok_or("game clock went backwards")?;
        self.elapsed = elapsed;
        self.live = None;
        if live_ticks == 0 {
            return Err("live visual window advanced no server ticks".into());
        }
        Ok(json!({"live_ticks":live_ticks}))
    }

    fn client_step(
        &mut self,
        action: &ClientAction,
        metrics: &mut Metrics,
    ) -> Result<(Status, Option<Value>, Option<String>), String> {
        let mut args = action.args.clone();
        if matches!(self.options.subject, ServerProgram::Oracle(_)) {
            // Map values, not JSON keys or pointers. Keep observed reference IDs
            // in the report so the comparison can verify the actual model.
            if action.command == "assert_result" {
                if let Some(expected) = args.get_mut("equals") {
                    map_client_ids(expected, &self.scenario.ids);
                }
            } else {
                map_client_ids(&mut args, &self.scenario.ids);
            }
        }
        if action.command == "assert_result" {
            let pointer = args["pointer"]
                .as_str()
                .ok_or("assert_result requires a JSON pointer")?;
            let expected = args.get("equals").ok_or("assert_result requires equals")?;
            let actual = self.last.as_ref().and_then(|value| value.pointer(pointer));
            return Ok(if actual == Some(expected) {
                (Status::Pass, actual.cloned(), None)
            } else {
                (
                    Status::Fail,
                    actual.cloned(),
                    Some(format!(
                        "assert_result {pointer}: expected {expected}, observed {actual:?}"
                    )),
                )
            });
        }
        let live = self.live;
        let server = self.server.as_mut().ok_or("server is not running")?;
        let client = self.client.as_mut().ok_or("client is not running")?;
        if live.is_none() {
            server.verify_clock(self.elapsed)?;
        }
        let command = match action.command.as_str() {
            "join" => {
                args = json!({"host":"127.0.0.1","port":server.port});
                "join"
            }
            // Both are composites: the server moves the player, the client waits for it.
            "teleport" | "camera" => {
                let camera = action.command == "camera";
                let output = server.command(&teleport_command(&args, camera)?)?;
                if output.is_empty() || rejection(&output) {
                    return Ok((
                        Status::Fail,
                        Some(json!({"output":output})),
                        Some("server rejected teleport".into()),
                    ));
                }
                if camera { "camera" } else { "wait_position" }
            }
            command => command,
        };
        // A composite camera/teleport command may consume part of the window.
        // Calculate its remaining budget only after the console fence returns.
        let timeout_ms = if let Some(deadline) = live {
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u64;
            if remaining == 0 {
                return Err("live visual window exceeded its deadline".into());
            }
            action.timeout_ms.min(remaining)
        } else {
            action.timeout_ms
        };
        let reply = client.wire.request_with(command, &args, timeout_ms, || {
            if action.server_ticks != 0 {
                advance(server, &mut self.elapsed, action.server_ticks)?;
            }
            Ok(())
        })?;
        if live.is_none() {
            server.verify_clock(self.elapsed)?;
        }
        let status = match reply.status.as_str() {
            "PASS" => Status::Pass,
            "FAIL" => Status::Fail,
            "BLOCKED" => Status::Blocked,
            "MANUAL_REVIEW" => Status::ManualReview,
            _ => return Err("unrecognized client status".into()),
        };
        if status == Status::Pass {
            match command {
                "join" | "reconnect" => self.connected = true,
                "disconnect" => self.connected = false,
                _ => {}
            }
            record_metrics(metrics, command, &reply);
        }
        self.last = Some(reply.result.clone());
        Ok((
            status,
            Some(reply.result),
            reply
                .error
                .map(|error| format!("{}: {}", error.code, error.message)),
        ))
    }
}

fn map_client_ids(value: &mut Value, ids: &BTreeMap<String, String>) {
    match value {
        Value::String(value) => {
            if let Some(mapped) = ids.get(value) {
                value.clone_from(mapped);
            }
        }
        Value::Array(values) => {
            for value in values {
                map_client_ids(value, ids);
            }
        }
        Value::Object(values) => {
            for value in values.values_mut() {
                map_client_ids(value, ids);
            }
        }
        _ => {}
    }
}

/// The console teleport for the run's offline player, with the camera's exact rotation.
fn teleport_command(args: &Value, camera: bool) -> Result<String, String> {
    let number = |value: &Value, error: &str| {
        value
            .as_f64()
            .filter(|n| n.is_finite())
            .ok_or_else(|| error.to_owned())
    };
    let pos = args["pos"]
        .as_array()
        .filter(|pos| pos.len() == 3)
        .ok_or("teleport and camera require three coordinates")?
        .iter()
        .map(|value| number(value, "invalid teleport coordinate"))
        .collect::<Result<Vec<_>, _>>()?;
    // Minecraft centers bare integer X and Z arguments on a block. Client
    // assertions expect the exact coordinates, even at a block boundary.
    let horizontal = |n: f64| {
        if n.fract() == 0.0 {
            format!("{n:.1}")
        } else {
            n.to_string()
        }
    };
    let mut command = format!(
        "tp {USERNAME} {} {} {}",
        horizontal(pos[0]),
        pos[1],
        horizontal(pos[2])
    );
    if camera {
        let yaw = number(&args["yaw"], "camera requires a finite yaw")?;
        let pitch = number(&args["pitch"], "camera requires a finite pitch")?;
        if !(-90.0..=90.0).contains(&pitch) {
            return Err("camera pitch must be between -90 and 90".into());
        }
        command = format!("{command} {yaw} {pitch}");
    }
    Ok(command)
}

#[test]
fn teleport_keeps_exact_horizontal_boundaries() {
    let target = serde_json::json!({"pos": [0, 150, -2.0], "yaw": 30, "pitch": 0});
    assert_eq!(
        teleport_command(&target, true),
        Ok(format!("tp {USERNAME} 0.0 150 -2.0 30 0"))
    );
}

fn advance(server: &mut Server, elapsed: &mut u64, count: u32) -> Result<(), String> {
    server.verify_clock(*elapsed)?;
    server.begin_step(count)?;
    *elapsed += u64::from(count);
    server.finish_step(*elapsed, count)
}

fn record_metrics(metrics: &mut Metrics, command: &str, reply: &Reply) {
    if reply.status != "PASS" {
        return;
    }
    let value = &reply.result;
    match command {
        "frame_stats" => {
            metrics.frames = value["frames"].as_u64();
            metrics.p50_ms = value["p50_ms"].as_f64();
            metrics.p95_ms = value["p95_ms"].as_f64();
            metrics.p99_ms = value["p99_ms"].as_f64();
            metrics.fps = value["fps"].as_f64();
        }
        "jvm_stats" => {
            metrics.heap_used_bytes = value["heap_used_bytes"].as_u64();
            metrics.heap_committed_bytes = value["heap_committed_bytes"].as_u64();
            metrics.heap_max_bytes = value["heap_max_bytes"].as_u64();
        }
        _ => {}
    }
}

const MAX_FIXTURE_BYTES: u64 = 64 << 20;

fn resolve_fixtures(path: &Path, scenario: &mut Scenario) -> Result<(), String> {
    if scenario.server_fixtures.is_empty() && scenario.client_fixtures.is_empty() {
        return Ok(());
    }
    let canonical = |path: &Path| {
        path.canonicalize()
            .map_err(|error| format!("{}: {error}", path.display()))
    };
    let path = canonical(path)?;
    let scenario_dir = path.parent().ok_or("scenario has no directory")?;
    let root = scenario_dir
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "tests"))
        .ok_or("fixture needs the scenario inside a tests directory")?;
    for file in scenario
        .server_fixtures
        .iter_mut()
        .chain(&mut scenario.client_fixtures)
        .chain(
            scenario
                .steps
                .iter_mut()
                .filter_map(|step| match &mut step.action {
                    Action::UpdateConfig(file) => Some(file),
                    _ => None,
                }),
        )
    {
        let source = canonical(&scenario_dir.join(&file.source))?;
        let metadata = fs::metadata(&source).map_err(|error| error.to_string())?;
        if !source.starts_with(root) || !metadata.is_file() || metadata.len() > MAX_FIXTURE_BYTES {
            return Err(format!(
                "fixture {} must be a file of at most 64 MiB under {}",
                file.source.display(),
                root.display()
            ));
        }
        file.source = source;
    }
    Ok(())
}

// Only replace a regular, pre-staged file inside this runner's isolated server.
fn replace_config_fixture(server: &Path, file: &Fixture) -> Result<(), String> {
    let operation = || -> std::io::Result<()> {
        let root = server.canonicalize()?.join("config");
        let target = root.join(&file.dest);
        let resolved = target.canonicalize()?;
        let redirected = !resolved.starts_with(&root) || !fs::symlink_metadata(&target)?.is_file();
        if redirected {
            return Err(std::io::Error::other(
                "config target is not a regular staged file",
            ));
        }
        let parent = resolved
            .parent()
            .ok_or_else(|| std::io::Error::other("config has no parent"))?;
        let mut pending = tempfile::NamedTempFile::new_in(parent)?;
        let mut source = fs::File::open(&file.source)?;
        if source.metadata()?.len() > MAX_FIXTURE_BYTES {
            return Err(std::io::Error::other("config update exceeds 64 MiB"));
        }
        std::io::copy(&mut source, pending.as_file_mut())?;
        pending.persist(resolved)?;
        Ok(())
    };
    operation().map_err(|error| format!("updating config fixture {}: {error}", file.dest.display()))
}

fn stage_client_fixtures(
    scenario: &Scenario,
    client_directory: &Path,
) -> Result<Option<tempfile::TempDir>, String> {
    if scenario.client_fixtures.is_empty() {
        return Ok(None);
    }
    let parent = client_directory
        .parent()
        .ok_or("client directory has no parent")?;
    let dir = tempfile::Builder::new()
        .prefix("client-config-")
        .tempdir_in(parent)
        .map_err(|error| error.to_string())?;
    for file in &scenario.client_fixtures {
        let target = dir.path().join(&file.dest);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        fs::File::open(&file.source)
            .and_then(|mut source| std::io::copy(&mut source, &mut fs::File::create_new(&target)?))
            .map_err(|error| {
                format!("staging client fixture {}: {error}", file.source.display())
            })?;
    }
    Ok(Some(dir))
}

pub fn run(path: &Path, options: &Options) -> Result<ClientReport, String> {
    run_with_teardown(path, options, false).map(|(report, _)| report)
}

/// Standalone reports retain their existing semantics. A batch also needs
/// the internal owned-lifecycle result to decide whether another case is safe.
fn run_with_teardown(
    path: &Path,
    options: &Options,
    fresh_batch: bool,
) -> Result<(ClientReport, bool), String> {
    let source = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let mut scenario = scenario::parse_client(&source)?;
    resolve_fixtures(path, &mut scenario)?;
    let artifacts = RunArtifacts::new(path, &options.target, &options.cache)?;
    let mut report = ClientReport::new(path.to_path_buf(), artifacts.directory.clone());
    let slot = ClientSlot::acquire();
    let mut state = Run {
        options,
        scenario: &scenario,
        artifacts: &artifacts,
        server: None,
        client: None,
        peers: BTreeMap::new(),
        peer_logs: Vec::new(),
        elapsed: 0,
        restarts: 0,
        last: None,
        connected: false,
        live: None,
        warm_diagnostic: false,
        owned_teardown_uncertain: false,
    };
    let skip = slot.is_err();
    if let Err(error) = &slot {
        report.error = Some(error.clone());
    }
    run_steps(&scenario, &source, &mut state, &mut report, skip);
    finish_run(&artifacts, &mut state, &mut report, slot.is_ok(), fresh_batch)?;
    Ok((report, state.owned_teardown_uncertain))
}

/// A normal batch is just the ordinary fresh qualification path for each case.
/// The warm variant is explicitly diagnostic: disconnect does not reset all
/// client observations or caches, so a clean diagnostic cannot qualify a row.
pub fn run_batch(
    paths: &[PathBuf],
    options: &Options,
    warm_diagnostic: bool,
) -> Result<Vec<ClientReport>, String> {
    let ports = batch_ports(options.port, paths.len())?;
    if !warm_diagnostic {
        let mut reports = Vec::with_capacity(paths.len());
        for (path, port) in paths.iter().zip(ports) {
            let (mut report, uncertain) =
                run_with_teardown(path, &options_for_port(options, port), true)?;
            require_fresh_batch_terminal(&mut report, uncertain)?;
            reports.push(report);
        }
        return Ok(reports);
    }
    run_warm_batch(paths, ports, options)
}

const FRESH_ABORT: &str = "owned fresh-client lifecycle or teardown not verified: remaining batch aborted";

fn mark_fresh_batch_abort(report: &mut ClientReport) -> bool {
    if report
        .error
        .as_deref()
        .is_some_and(|error| error.split("; ").any(|reason| reason == FRESH_ABORT))
    {
        return false;
    }
    warm_error(report, FRESH_ABORT.into());
    true
}

fn require_fresh_batch_terminal(report: &mut ClientReport, uncertain: bool) -> Result<(), String> {
    if uncertain {
        // Normally marked before the first durable report. Keep a fail-closed
        // fallback without duplicating the marker or rewriting that report.
        if mark_fresh_batch_abort(report) {
            report.finalize();
            report.save()?;
        }
        return Err(format!(
            "{FRESH_ABORT}; saved report: {}",
            report.directory.join("report.json").display()
        ));
    }
    Ok(())
}

fn batch_port(base: u16, index: usize) -> Result<u16, String> {
    u16::try_from(index)
        .ok()
        .and_then(|offset| offset.checked_mul(2))
        .and_then(|offset| base.checked_add(offset))
        .filter(|port| (1024..=65534).contains(port))
        .ok_or_else(|| "client-batch server/resource-pack port range overflows".into())
}

fn batch_ports(base: u16, count: usize) -> Result<Vec<u16>, String> {
    let last = count.checked_sub(1).ok_or("missing client-batch scenario(s)")?;
    // Validate the whole range before starting even the first case.
    batch_port(base, last)?;
    (0..count).map(|index| batch_port(base, index)).collect()
}

fn options_for_port(options: &Options, port: u16) -> Options {
    Options {
        subject: options.subject.clone(),
        mods: options.mods.clone(),
        launcher: options.launcher.clone(),
        bot: options.bot.clone(),
        target: options.target.clone(),
        cache: options.cache.clone(),
        port,
        startup_timeout: options.startup_timeout,
        uncapped: options.uncapped,
    }
}

const WARM_DIAGNOSTIC: &str =
    "Warm JVM diagnostic only; cumulative client history and caches are not fresh qualification.";

fn warm_eligible(scenario: &Scenario) -> Result<(), String> {
    if !scenario.client_fixtures.is_empty() || scenario.one_tunnel_pack {
        return Err("warm diagnostic does not support client config or dead-HTTP fixtures".into());
    }
    let mut starts = 0;
    let mut stops = 0;
    let mut joins = 0;
    let mut disconnects = 0;
    for step in &scenario.steps {
        match &step.action {
            Action::Start => starts += 1,
            Action::Stop => stops += 1,
            Action::Restart => {
                return Err("use fresh client-batch for scenarios with a server restart".into());
            }
            Action::Client(action) => {
                match action.command.as_str() {
                    "join" => joins += 1,
                    "disconnect" => disconnects += 1,
                    // Only known ordinary, session-local actions; exclude
                    // persistent settings and positive history observations.
                    "wait_resource_pack"
                    | "wait_ticks"
                    | "wait_position"
                    | "look_at"
                    | "camera"
                    | "teleport"
                    | "wait_chunks"
                    | "move"
                    | "jump"
                    | "sneak"
                    | "use"
                    | "attack"
                    | "hotbar_select"
                    | "open_screen"
                    | "close_screen"
                    | "read_screen"
                    | "screen_key"
                    | "screen_click"
                    | "screen_move"
                    | "type_text"
                    | "slot_click"
                    | "slot_drag"
                    | "scroll"
                    | "screenshot"
                    | "assert_result"
                    | "assert_pick"
                    | "entity_bounds"
                    | "assert_model"
                    | "assert_block_part"
                    | "assert_item_context"
                    | "assert_item_mesh"
                    | "assert_item_tint"
                    | "assert_block_tooltip"
                    | "held_item_state"
                    | "assert_renderer"
                    | "frame_stats"
                    | "jvm_stats"
                    // A negative cumulative diagnostic may expose earlier
                    // errors but is never interpreted as per-case proof.
                    | "assert_no_render_errors" => {}
                    "key_press"
                        if matches!(
                            action.args["mapping"].as_str(),
                            Some("key.drop" | "key.swapOffhand")
                        ) => {}
                    _ => {
                        return Err(format!(
                            "warm diagnostic does not support client {}; use fresh client-batch",
                            action.command
                        ));
                    }
                }
                if action
                    .args
                    .get("phase")
                    .is_some_and(|phase| phase.as_str() != Some("tap"))
                {
                    return Err("warm diagnostic requires released client input taps".into());
                }
                if action.command == "wait_resource_pack"
                    && action.args["fixture_dead_http_offer"].as_bool() == Some(true)
                {
                    return Err("warm diagnostic does not support a dead-HTTP pack receipt".into());
                }
            }
            _ => {}
        }
    }
    if starts != 1 || stops != 1 || joins != 1 || disconnects > 1 {
        return Err("warm diagnostic requires one server boot and one client join".into());
    }
    Ok(())
}

struct WarmCase<'a> {
    path: &'a Path,
    source: String,
    scenario: Scenario,
    port: u16,
}

struct WarmSession {
    client: Client,
    directory: PathBuf,
    launcher_log: PathBuf,
}

fn run_warm_batch(
    paths: &[PathBuf],
    ports: Vec<u16>,
    options: &Options,
) -> Result<Vec<ClientReport>, String> {
    // Fail closed for an incompatible later case before opening any client.
    let mut cases = Vec::with_capacity(paths.len());
    for (path, port) in paths.iter().zip(ports) {
        let source = fs::read_to_string(path).map_err(|error| error.to_string())?;
        let mut scenario = scenario::parse_client(&source)?;
        warm_eligible(&scenario).map_err(|error| format!("{}: {error}", path.display()))?;
        resolve_fixtures(path, &mut scenario)?;
        cases.push(WarmCase {
            path,
            source,
            scenario,
            port,
        });
    }

    let slot = ClientSlot::acquire();
    let mut reports = Vec::with_capacity(cases.len());
    let mut shared = None;
    for (index, case) in cases.iter().enumerate() {
        let keep_alive = index + 1 < cases.len();
        match run_warm_item(case, options, keep_alive, slot.as_ref().err(), &mut shared) {
            Ok(report) => reports.push(report),
            Err(error) => {
                // A later artifact/setup failure must not abandon an owned
                // shared JVM. Keep its cache if we cannot publish diagnostics.
                return match stop_shared_warm(&mut shared) {
                    Ok(()) => Err(error),
                    Err(cleanup) => Err(format!("{error}; warm shutdown: {cleanup}")),
                };
            }
        }
    }
    if shared.is_some() {
        stop_shared_warm(&mut shared)?;
        return Err("unexpected remaining warm session after the batch".into());
    }
    Ok(reports)
}

fn stop_shared_warm(shared: &mut Option<WarmSession>) -> Result<(), String> {
    if let Some(mut session) = shared.take() {
        session.client.stop(&mut Metrics::default())?;
        // This exceptional path has no closing report. Retain its cache and
        // original launcher log for diagnosis rather than deleting evidence.
    }
    Ok(())
}

fn run_warm_item(
    case: &WarmCase<'_>,
    options: &Options,
    keep_alive: bool,
    slot_error: Option<&String>,
    shared: &mut Option<WarmSession>,
) -> Result<ClientReport, String> {
    let artifacts = RunArtifacts::new(case.path, &options.target, &options.cache)?;
    let mut report = ClientReport::new(case.path.to_path_buf(), artifacts.directory.clone());
    report.diagnostic = Some(WARM_DIAGNOSTIC.into());
    let (initial_client, active_client_dir, launcher_log) = if let Some(session) = shared.take() {
        (Some(session.client), session.directory, session.launcher_log)
    } else {
        (
            None,
            artifacts.client_directory.clone(),
            artifacts.client_directory.with_extension("warm-session-launcher.log"),
        )
    };
    let scenario_options = options_for_port(options, case.port);
    let mut state = Run {
        options: &scenario_options,
        scenario: &case.scenario,
        artifacts: &artifacts,
        server: None,
        client: initial_client,
        peers: BTreeMap::new(),
        peer_logs: Vec::new(),
        elapsed: 0,
        restarts: 0,
        last: None,
        connected: false,
        live: None,
        warm_diagnostic: true,
        owned_teardown_uncertain: false,
    };
    if let Some(error) = slot_error {
        report.error = Some(error.clone());
    }
    run_steps(
        &case.scenario,
        &case.source,
        &mut state,
        &mut report,
        slot_error.is_some(),
    );
    finish_warm_item(
        &artifacts,
        &active_client_dir,
        &launcher_log,
        &mut state,
        &mut report,
        keep_alive,
        shared,
    )?;
    Ok(report)
}

fn warm_steps_clean(report: &ClientReport) -> bool {
    report.error.is_none()
        && !report.steps.is_empty()
        && report.steps.iter().all(|step| step.status == Status::Pass)
}

fn warm_reusable(report: &ClientReport, keep_alive: bool, teardown_uncertain: bool) -> bool {
    keep_alive && !teardown_uncertain && warm_steps_clean(report)
}

const fn warm_originals_ready(
    report: &ClientReport,
    screenshots_complete: bool,
    teardown_uncertain: bool,
) -> bool {
    screenshots_complete && report.error.is_none() && !teardown_uncertain
}

const WARM_ABORT: &str = "owned warm lifecycle or teardown not verified; remaining cohort aborted";

fn require_warm_terminal(report: &ClientReport, uncertain: bool) -> Result<(), String> {
    if uncertain {
        return Err(format!(
            "{WARM_ABORT}; saved report: {}",
            report.directory.join("report.json").display()
        ));
    }
    Ok(())
}

fn warm_error(report: &mut ClientReport, error: String) {
    if let Some(prior) = &mut report.error {
        prior.push_str("; ");
        prior.push_str(&error);
    } else {
        report.error = Some(error);
    }
}

fn finish_warm_lifecycle(state: &mut Run<'_>, report: &mut ClientReport) {
    // Complete cleanup before deciding whether the JVM is reusable.
    // A successful terminal Stop already did this; these are failure paths.
    if state.live.take().is_some()
        && let Some(server) = state.server.as_mut()
        && let Err(error) = server.require("tick freeze", "The game is frozen")
    {
        warm_error(report, error);
    }
    if let Err(error) = state.stop_peers() {
        warm_error(report, error);
    }
    if let Err(error) = state.stop_owned_server() {
        warm_error(report, error);
    }

    if warm_steps_clean(report) {
        // Terminal Stop must have verified the real disconnected state.
        if state.connected {
            warm_error(report, "warm client remains connected".into());
        }
        if state.client.is_none() {
            state.owned_teardown_uncertain = true;
        }
        let alive = state
            .client
            .as_mut()
            .ok_or_else(|| "warm client is missing after Stop".to_owned())
            .and_then(|client| match client.launcher.exited() {
                Ok(None) => Ok(()),
                Ok(Some(status)) => Err(format!("warm client exited before handoff: {status}")),
                Err(error) => Err(format!("observing warm client: {error}")),
            });
        if let Err(error) = alive {
            warm_error(report, error);
        }
    }
}

fn close_warm_client(
    artifacts: &RunArtifacts,
    active_client_dir: &Path,
    launcher_log: &Path,
    state: &mut Run<'_>,
    report: &mut ClientReport,
    screenshots_complete: bool,
) -> bool {
    let Some(mut client) = state.client.take() else {
        return false;
    };
    match client.stop(&mut report.metrics) {
        Ok(()) => match artifacts.collect_warm_session(active_client_dir, launcher_log) {
            Ok(files) => {
                report.artifacts.extend(files);
                warm_originals_ready(report, screenshots_complete, state.owned_teardown_uncertain)
            }
            Err(error) => {
                warm_error(report, error);
                false
            }
        },
        Err(error) => {
            state.owned_teardown_uncertain = true;
            warm_error(report, error);
            false
        }
    }
}

fn finish_warm_item(
    artifacts: &RunArtifacts,
    active_client_dir: &Path,
    launcher_log: &Path,
    state: &mut Run<'_>,
    report: &mut ClientReport,
    keep_alive: bool,
    shared: &mut Option<WarmSession>,
) -> Result<(), String> {
    finish_warm_lifecycle(state, report);

    let mut screenshots_complete = match artifacts.collect_warm_screenshots(active_client_dir) {
        Ok(files) => {
            report.artifacts = files;
            true
        }
        Err(error) => {
            warm_error(report, error);
            false
        }
    };
    for step in &mut report.steps {
        if step.artifacts.iter().any(|path| !report.artifacts.contains(path)) {
            screenshots_complete = false;
            step.status = Status::Fail;
            step.detail = Some("expected screenshot was not collected".into());
        }
    }
    let can_keep = warm_reusable(report, keep_alive, state.owned_teardown_uncertain);
    let remove_session = !can_keep
        && close_warm_client(
            artifacts,
            active_client_dir,
            launcher_log,
            state,
            report,
            screenshots_complete,
        );
    for path in std::iter::once(PathBuf::from("server/console.log"))
        .chain(state.peer_logs.iter().cloned())
    {
        if artifacts.directory.join(&path).is_file() {
            report.artifacts.push(path);
        }
    }
    if state.owned_teardown_uncertain {
        warm_error(report, WARM_ABORT.into());
    }
    report.finalize();
    if let Err(error) = report.save() {
        if let Some(mut client) = state.client.take()
            && let Err(cleanup) = client.stop(&mut report.metrics)
        {
            return Err(format!("{error}; warm shutdown: {cleanup}"));
        }
        return Err(error);
    }
    // Do not clear even the copied screenshots until their case report is
    // durable. A failed isolation cleanup closes the client, preserves its
    // session evidence, and aborts instead of launching a successor.
    if can_keep
        && let Err(error) = RunArtifacts::clear_warm_screenshots(active_client_dir)
    {
        state.owned_teardown_uncertain = true;
        warm_error(report, error);
        close_warm_client(artifacts, active_client_dir, launcher_log, state, report, false);
        warm_error(report, WARM_ABORT.into());
        report.finalize();
        report.save()?;
    }
    // The saved diagnostic and its copied files now survive cache cleanup.
    // A failed cleanup updates the report and stops the cohort instead of
    // silently launching a successor.
    if remove_session
        && let Err(error) = RunArtifacts::remove_warm_session(active_client_dir, launcher_log)
    {
        state.owned_teardown_uncertain = true;
        warm_error(report, error);
        warm_error(report, WARM_ABORT.into());
        report.finalize();
        report.save()?;
    }
    require_warm_terminal(report, state.owned_teardown_uncertain)?;
    // Do not publish a reusable client until cleanup, screenshot isolation
    // and report publication have all succeeded. Diagnostic cases are not
    // pruned during the batch; the active launcher log lives in owned cache.
    if can_keep {
        let client = state.client.take().ok_or("warm handoff lost its client")?;
        *shared = Some(WarmSession {
            client,
            directory: active_client_dir.to_path_buf(),
            launcher_log: launcher_log.to_path_buf(),
        });
    }
    Ok(())
}

fn run_steps(
    scenario: &scenario::Scenario,
    source: &str,
    state: &mut Run<'_>,
    report: &mut ClientReport,
    mut skip: bool,
) {
    for step in &scenario.steps {
        let start = Instant::now();
        let (status, result, detail) = if skip {
            (Status::NotRun, None, None)
        } else {
            match state.step(&step.action, &mut report.metrics) {
                Ok(result) => result,
                Err(error) => {
                    if matches!(step.action, Action::Start) {
                        // Server or client startup can fail after spawning and
                        // before transferring its handle into Run.
                        state.owned_teardown_uncertain = true;
                    }
                    let status = if matches!(step.action, Action::Start) {
                        Status::Blocked
                    } else {
                        Status::Fail
                    };
                    (status, None, Some(error))
                }
            }
        };
        if matches!(status, Status::Fail | Status::Blocked) {
            skip = true;
        }
        let mut step_artifacts = Vec::new();
        if let Action::Client(action) = &step.action
            && action.command == "screenshot"
            && status == Status::Pass
            && let Some(name) = action.args["name"].as_str()
            && !name.is_empty()
            && name.len() <= 80
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            step_artifacts.push(PathBuf::from(format!("client/screenshots/{name}.png")));
        }
        report.steps.push(StepReport {
            line: step.line,
            step: source
                .lines()
                .nth(step.line - 1)
                .unwrap_or_default()
                .trim()
                .into(),
            status,
            detail,
            elapsed_ms: start.elapsed().as_millis() as u64,
            result,
            artifacts: step_artifacts,
        });
    }
}

fn finish_run(
    artifacts: &RunArtifacts,
    state: &mut Run<'_>,
    report: &mut ClientReport,
    prune: bool,
    fresh_batch: bool,
) -> Result<(), String> {
    finish_run_with_client_dir(
        artifacts,
        &artifacts.client_directory,
        state,
        report,
        prune,
        true,
        fresh_batch,
    )
}

const fn preserve_fresh_batch_cache(fresh_batch: bool, teardown_uncertain: bool) -> bool {
    fresh_batch && teardown_uncertain
}

fn finish_run_with_client_dir(
    artifacts: &RunArtifacts,
    client_directory: &Path,
    state: &mut Run<'_>,
    report: &mut ClientReport,
    prune: bool,
    remove_client_dir: bool,
    fresh_batch: bool,
) -> Result<(), String> {
    if state.live.take().is_some()
        && let Some(server) = state.server.as_mut()
        && let Err(error) = server.require("tick freeze", "The game is frozen")
    {
        report.error = Some(error);
    }
    if let Err(error) = state.stop_peers() {
        report.error = Some(error);
    }
    let client_stopped = if let Some(mut client) = state.client.take() {
        match client.stop(&mut report.metrics) {
            Ok(()) => true,
            Err(error) => {
                state.owned_teardown_uncertain = true;
                report.error = Some(error);
                false
            }
        }
    } else {
        true
    };
    if let Err(error) = state.stop_owned_server() {
        report.error = Some(error);
    }
    match artifacts.collect_client_from(client_directory) {
        Ok(files) => {
            report.artifacts = files;
            if remove_client_dir
                && client_stopped
                && !preserve_fresh_batch_cache(fresh_batch, state.owned_teardown_uncertain)
                && let Err(error) = artifacts.remove_client_directory()
            {
                report.error = Some(error);
            }
        }
        Err(error) => report.error = Some(error),
    }
    for step in &mut report.steps {
        if step
            .artifacts
            .iter()
            .any(|path| !report.artifacts.contains(path))
        {
            step.status = Status::Fail;
            step.detail = Some("expected screenshot was not collected".into());
        }
    }
    for path in std::iter::once(PathBuf::from("launcher.log"))
        .chain(std::iter::once(PathBuf::from("server/console.log")))
        .chain((1..=state.restarts).map(|n| PathBuf::from(format!("server/console-{n}.log"))))
        .chain(state.peer_logs.iter().cloned())
    {
        if artifacts.directory.join(&path).is_file() {
            report.artifacts.push(path);
        }
    }
    // Publish the batch abort marker and nonpass status even if a later
    // report consumer or pruning operation cannot complete.
    if fresh_batch && state.owned_teardown_uncertain {
        mark_fresh_batch_abort(report);
    }
    report.finalize();
    report.save()?;
    if prune {
        artifacts.prune()?;
    }
    Ok(())
}

#[cfg(test)]
mod warm_batch_tests {
    use super::*;

    #[test]
    fn fresh_batch_aborts_after_saving_uncertain_owned_teardown() -> Result<(), String> {
        let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
        let mut report =
            ClientReport::new(PathBuf::from("case"), directory.path().to_path_buf());
        report.steps.push(StepReport {
            line: 1,
            step: "ordinary action".into(),
            status: Status::Fail,
            detail: None,
            elapsed_ms: 0,
            result: None,
            artifacts: Vec::new(),
        });
        report.finalize();
        assert_eq!(report.status, Status::Fail);
        require_fresh_batch_terminal(&mut report, false)?;
        report.steps[0].status = Status::Pass;
        // The first publication is already nonpass, even if pruning fails
        // before the fresh-batch continuation gate can be reached.
        assert!(mark_fresh_batch_abort(&mut report));
        report.finalize();
        report.save()?;
        let report_path = directory.path().join("report.json");
        let first = fs::read(&report_path).map_err(|error| error.to_string())?;
        let saved: Value = serde_json::from_slice(&first).map_err(|error| error.to_string())?;
        assert_eq!(saved["status"], "BLOCKED");
        assert_eq!(saved["error"], FRESH_ABORT);
        assert!(saved.get("diagnostic").is_none());
        assert!(!mark_fresh_batch_abort(&mut report));
        assert!(require_fresh_batch_terminal(&mut report, true).is_err());
        assert_eq!(
            fs::read(report_path).map_err(|error| error.to_string())?,
            first
        );
        assert!(preserve_fresh_batch_cache(true, true));
        assert!(!preserve_fresh_batch_cache(true, false));
        assert!(!preserve_fresh_batch_cache(false, true));
        Ok(())
    }

    #[test]
    fn rejects_port_overflow_before_opening_any_case() -> Result<(), String> {
        assert_eq!(batch_ports(25660, 3)?, vec![25660, 25662, 25664]);
        assert_eq!(batch_ports(65532, 2)?, vec![65532, 65534]);
        assert_eq!(batch_ports(65534, 1)?, vec![65534]);
        assert!(batch_ports(65534, 2).is_err());
        assert!(batch_ports(65533, 2).is_err());
        assert!(batch_ports(25660, 0).is_err());
        assert!(batch_ports(25660, usize::MAX).is_err());
        Ok(())
    }

    #[test]
    fn warm_mode_rejects_cold_and_history_dependent_cases() -> Result<(), String> {
        let smoke = "area 0 0 0 1 1 1\nstart\nclient join\nclient assert_no_render_errors\nstop";
        warm_eligible(&scenario::parse_client(smoke)?)?;
        let cold = smoke.replace(
            "client assert_no_render_errors",
            "client disconnect\nrestart\nclient reconnect\nclient assert_no_render_errors",
        );
        assert!(warm_eligible(&scenario::parse_client(&cold)?).is_err());
        let reconnect = smoke.replace(
            "client assert_no_render_errors",
            "client disconnect\nclient reconnect\nclient assert_no_render_errors",
        );
        assert!(warm_eligible(&scenario::parse_client(&reconnect)?).is_err());
        let history = smoke.replace(
            "client assert_no_render_errors",
            "client assert_sound {\"id\":\"minecraft:entity.cow.ambient\",\"since_tick\":0}",
        );
        assert!(warm_eligible(&scenario::parse_client(&history)?).is_err());
        let setting = smoke.replace(
            "client assert_no_render_errors",
            "client bind_key {\"mapping\":\"Charge\",\"key\":\"key.keyboard.g\"}\nclient assert_no_render_errors",
        );
        assert!(warm_eligible(&scenario::parse_client(&setting)?).is_err());
        let fixture = smoke.replace("start", "client-config-file cfg.toml options.txt\nstart");
        assert!(warm_eligible(&scenario::parse_client(&fixture)?).is_err());
        Ok(())
    }

    #[test]
    fn uncertain_owned_teardown_aborts_and_failed_evidence_retains_originals() {
        let mut report = ClientReport::new(PathBuf::from("case"), PathBuf::from("out"));
        report.steps.push(StepReport {
            line: 1,
            step: "recorded action".into(),
            status: Status::Pass,
            detail: None,
            elapsed_ms: 0,
            result: None,
            artifacts: Vec::new(),
        });
        assert!(warm_reusable(&report, true, false));
        assert!(!warm_reusable(&report, true, true));
        assert!(warm_originals_ready(&report, true, false));
        assert!(!warm_originals_ready(&report, false, false));
        assert!(!warm_originals_ready(&report, true, true));
        assert!(require_warm_terminal(&report, true).is_err());
        // A product/action failure with verified owned cleanup cannot reuse
        // the client, but can allow a later genuinely fresh diagnostic case.
        report.steps[0].status = Status::Fail;
        assert!(!warm_reusable(&report, true, false));
        assert!(require_warm_terminal(&report, false).is_ok());
        report.error = Some("artifact cleanup failed".into());
        assert!(!warm_originals_ready(&report, true, false));
    }

    #[test]
    fn warm_handoff_requires_exact_disconnected_receipt() {
        let reply = |status: &str, result: Value| Reply {
            id: "1".into(),
            status: status.into(),
            result,
            error: None,
        };
        let disconnected = json!({"connected":false,"dimension":null,"username":USERNAME});
        assert!(warm_disconnect_confirmed(&reply("PASS", disconnected.clone())));
        assert!(!warm_disconnect_confirmed(&reply("FAIL", disconnected.clone())));
        assert!(!warm_disconnect_confirmed(&reply(
            "PASS", json!({"connected":true,"dimension":null,"username":USERNAME})
        )));
        assert!(!warm_disconnect_confirmed(&reply(
            "PASS", json!({"connected":false,"username":USERNAME})
        )));
        assert!(!warm_disconnect_confirmed(&reply(
            "PASS", json!({"connected":false,"dimension":null,"username":"Other"})
        )));
        assert!(!warm_disconnect_confirmed(&reply("PASS", json!({}))));
    }
}
