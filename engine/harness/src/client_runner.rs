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
    scenario::{self, Action, ClientAction, Scenario},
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
    ) -> Result<Self, String> {
        // Three independently generated UUIDs provide more than 256 random bits.
        let token = format!(
            "{}{}{}",
            Uuid::new_v4().simple(),
            Uuid::new_v4().simple(),
            Uuid::new_v4().simple()
        );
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
        let mut launcher =
            OwnedLauncher::spawn(command, &artifacts.directory.join("launcher.log"))?;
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
}

impl Run<'_> {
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
                self.client = Some(Client::start(self.options, self.artifacts, self.scenario)?);
                None
            }
            Action::Stop => {
                self.stop_peers()?;
                if let Some(mut client) = self.client.take() {
                    client.stop(metrics)?;
                    self.connected = false;
                }
                if let Some(mut server) = self.server.take() {
                    server.request_stop()?;
                    server.finish_stop()?;
                }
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
                self.server = Some(server.restart_client(&self.options.subject, self.restarts)?);
                self.elapsed = 0;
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
        let peer = Bot::join(&self.options.bot, server, name, false, &log)?;
        self.peers.insert(key, peer);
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

    fn stop_peers(&mut self) -> Result<(), String> {
        let mut result = Ok(());
        for (_, peer) in std::mem::take(&mut self.peers) {
            result = result.and(peer.stop());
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
    let mut command = format!("tp {USERNAME} {} {} {}", pos[0], pos[1], pos[2]);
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
    };
    let skip = slot.is_err();
    if let Err(error) = &slot {
        report.error = Some(error.clone());
    }
    run_steps(&scenario, &source, &mut state, &mut report, skip);
    finish_run(&artifacts, &mut state, &mut report, slot.is_ok())?;
    Ok(report)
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
                report.error = Some(error);
                false
            }
        }
    } else {
        true
    };
    if let Some(mut server) = state.server.take()
        && let Err(error) = server.request_stop().and_then(|()| server.finish_stop())
    {
        report.error = Some(error);
    }
    match artifacts.collect_client() {
        Ok(files) => {
            report.artifacts = files;
            if client_stopped && let Err(error) = artifacts.remove_client_directory() {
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
    report.finalize();
    report.save()?;
    if prune {
        artifacts.prune()?;
    }
    Ok(())
}

#[cfg(test)]
mod id_tests {
    use super::*;

    #[test]
    fn maps_exact_reference_ids_in_client_values_only() {
        let ids = BTreeMap::from([("create:native".into(), "create:original".into())]);
        let mut args = json!({"expected":"create:native", "create:native":["create:native", "create:native_extra", 2]});
        map_client_ids(&mut args, &ids);
        assert_eq!(
            args,
            json!({"expected":"create:original", "create:native":["create:original", "create:native_extra", 2]})
        );
    }
}

#[cfg(test)]
mod fixture_tests {
    use super::*;

    #[test]
    fn fixtures_resolve_under_tests_from_nested_scenarios() -> Result<(), Box<dyn std::error::Error>>
    {
        let temp = tempfile::tempdir()?;
        let tests = temp.path().join("tests");
        let scenario_dir = tests.join("client/nested");
        fs::create_dir_all(&scenario_dir)?;
        let path = scenario_dir.join("scenario.txt");
        fs::write(&path, "")?;
        fs::write(temp.path().join("outside.toml"), "")?;
        let fixture = tests.join("fixture.toml");
        let fixture_file = fs::File::create(&fixture)?;
        fixture_file.set_len(MAX_FIXTURE_BYTES)?;
        let parse = |verb, source| {
            scenario::parse_client(&format!(
                "area 0 -64 0 0 319 0\n{verb} {source} probe.toml\nstart\nprobe time query gametime\nstop\n"
            ))
        };

        let mut scenario = parse("config-file", "../../fixture.toml")?;
        resolve_fixtures(&path, &mut scenario)?;
        assert_eq!(scenario.server_fixtures[0].source, fixture.canonicalize()?);
        let mut client = parse("client-config-file", "../../fixture.toml")?;
        resolve_fixtures(&path, &mut client)?;
        assert_eq!(client.client_fixtures[0].source, fixture.canonicalize()?);

        fixture_file.set_len(MAX_FIXTURE_BYTES + 1)?;
        for verb in ["config-file", "client-config-file"] {
            for rejected in ["../../fixture.toml", "../../../outside.toml", ".."] {
                let error = resolve_fixtures(&path, &mut parse(verb, rejected)?).err();
                assert!(
                    error.is_some_and(|error| error.contains("file of at most 64 MiB")),
                    "{verb} {rejected}"
                );
            }
        }

        let outside_scenario = temp.path().join("outside.txt");
        fs::write(&outside_scenario, "")?;
        assert!(
            resolve_fixtures(
                &outside_scenario,
                &mut parse("config-file", "outside.toml")?
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn client_config_stage_is_fresh_and_does_not_modify_source()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let fixture = temp.path().join("fixture.properties");
        fs::write(&fixture, b"enabled=false\n")?;
        let mut scenario = scenario::parse_client(
            "area 0 0 0 0 0 0\nclient-config-file fixture.properties mod/settings.properties\nstart\nprobe time query gametime\nstop\n",
        )?;
        scenario.client_fixtures[0].source = fixture.clone();
        let run = temp.path().join("run");
        let staged = stage_client_fixtures(&scenario, &run)?.ok_or("missing fixture stage")?;
        let target = staged.path().join("mod/settings.properties");
        assert_eq!(fs::read(&target)?, b"enabled=false\n");
        assert!(!run.exists());
        fs::write(&target, b"enabled=true\n")?;
        let another = stage_client_fixtures(&scenario, &run)?.ok_or("missing second stage")?;
        assert_eq!(
            fs::read(another.path().join("mod/settings.properties"))?,
            b"enabled=false\n"
        );
        assert_eq!(fs::read(&fixture)?, b"enabled=false\n");
        assert_ne!(staged.path(), another.path());
        Ok(())
    }
}
