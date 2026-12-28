//! Graphical scenario execution against a native subject or a Java oracle.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use moddedmc_harness::{
    client_disconnect::{disconnect_for_reuse, require_disconnected},
    client_process::{OwnedLauncher, ProcessSample, gpu_metrics},
    client_run::{
        ClientBundlePins, ClientReport, ClientSlot, Metrics, RunArtifacts, Status, StepReport,
        drain_owned_client, prepare_warm_client_reuse,
    },
    client_shutdown::shutdown_owned_client,
    client_wire::{Reply, Wire},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    oracle,
    process::{Server, ServerProgram},
    runner::{Bot, expect, rejection},
    scenario::{self, Action, ClientAction, Fixture, LogRejection, Scenario, StatePredicate},
};

const USERNAME: &str = "TestClient";
const PENDING_LOG_REJECTION: &str = "pending complete owned server console assertion";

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
    launcher_log: PathBuf,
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
        let bundle = ClientBundlePins::from_environment()?;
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
        let launcher_log = artifacts.directory.join("launcher.log");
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
        if let Some(bundle) = bundle {
            bundle.verify(&artifacts.client_directory)?;
        }
        let mut wire = Wire::connect(ready.port, Duration::from_secs(3))?;
        wire.hello(&token)?;
        Ok(Self {
            launcher,
            launcher_log,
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
        // Keep deliberate frame_stats/jvm_stats samples from scenario actions.
        // Another optional wire request here could invalidate the stream during resource reload.
        shutdown_owned_client(&mut self.launcher, &mut self.wire)
    }
}

#[derive(Clone)]
struct ClientOrigin {
    launcher_log: PathBuf,
    game_pid: u32,
    reused: bool,
}

impl ClientOrigin {
    fn from_client(client: &Client, reused: bool) -> Self {
        Self {
            launcher_log: client.launcher_log.clone(),
            game_pid: client.pid,
            reused,
        }
    }

    fn retain(&self, report: &mut ClientReport) -> Result<(), String> {
        let relative = PathBuf::from("client/warm-origin.json");
        fs::create_dir_all(report.directory.join("client")).map_err(|error| error.to_string())?;
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(report.directory.join(&relative))
            .map_err(|error| error.to_string())?;
        serde_json::to_writer(
            file,
            &json!({
                "schema": 2,
                "origin_launcher_log": self.launcher_log,
                "game_pid": self.game_pid,
                "reused": self.reused,
            }),
        )
        .map_err(|error| error.to_string())?;
        report.artifacts.push(relative);
        Ok(())
    }
}

struct Run<'a> {
    options: &'a Options,
    scenario: &'a Scenario,
    artifacts: &'a RunArtifacts,
    server: Option<Server>,
    client: Option<Client>,
    // Captured only from the authenticated, live client at this case's Start.
    // Its ownership evidence survives normal final Stop taking the client.
    client_origin: Option<ClientOrigin>,
    peers: BTreeMap<String, Bot>,
    peer_logs: Vec<PathBuf>,
    elapsed: u64,
    restarts: usize,
    last: Option<Value>,
    connected: bool,
    live: Option<Instant>,
    keep_client_alive: bool,
    client_teardown_failed: bool,
    client_shutdown_failed: bool,
}

impl Run<'_> {
    fn disconnect_before_reuse(&mut self) -> Result<(), String> {
        if self.client_teardown_failed {
            return Err("earlier client teardown failed; refusing warm reuse".into());
        }
        if self.connected {
            self.client_teardown_failed = true;
            let client = self.client.as_mut().ok_or("connected client is missing")?;
            disconnect_for_reuse(&mut client.wire)?;
            self.connected = false;
            self.client_teardown_failed = false;
        }
        Ok(())
    }

    fn stop_or_disconnect_client(&mut self, metrics: &mut Metrics) -> Result<(), String> {
        if self.keep_client_alive {
            self.disconnect_before_reuse()?;
        } else if let Some(mut client) = self.client.take() {
            self.client_teardown_failed = true;
            self.client_shutdown_failed = true;
            client.stop(metrics)?;
            self.connected = false;
            self.client_teardown_failed = false;
            self.client_shutdown_failed = false;
        }
        Ok(())
    }

    fn start_case_client(&mut self) -> Result<(), String> {
        if let Some(client) = self.client.as_mut() {
            if let Some(status) = client.launcher.exited()? {
                return Err(format!(
                    "warm client launcher exited before case start: {status}"
                ));
            }
            self.client_origin = Some(ClientOrigin::from_client(client, true));
        } else {
            let client = Client::start(self.options, self.artifacts, self.scenario)?;
            self.client_origin = Some(ClientOrigin::from_client(&client, false));
            self.client = Some(client);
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
                self.start_case_client()?;
                None
            }
            Action::Stop => {
                self.stop_peers()?;
                self.stop_or_disconnect_client(metrics)?;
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
            Action::UpdateConfig(file) => {
                self.server.as_ref().ok_or("server is not running")?;
                replace_config_fixture(&self.artifacts.directory.join("server"), file)?;
                None
            }
            Action::Command(command) | Action::Probe(command) => {
                return self.command_receipt(command);
            }
            Action::Expect(regex) => return self.console_receipt(regex),
            Action::ExpectStartup(regex) => return self.startup_receipt(regex),
            Action::QueuedGoals {
                command,
                kind,
                timeout_ms,
            } => Some(self.queued_goals_receipt(command, kind, *timeout_ms)?),
            Action::AwaitConsole(regex) => Some(self.await_console_receipt(regex)?),
            Action::AwaitState {
                timeout_ms,
                predicate,
            } => Some(self.await_state_receipt(predicate.as_ref(), *timeout_ms)?),
            Action::RejectLog(_) => {
                // Do not claim success from a live partial console or history.
                // Keep executing through the authored normal disconnect/stop.
                return Ok((Status::NotRun, None, Some(PENDING_LOG_REJECTION.into())));
            }
            Action::SaveCheckpoint => Some(self.save_checkpoint()?),
            Action::CompletedClock => Some(self.completed_clock()?),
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

    fn command_receipt(
        &mut self,
        command: &str,
    ) -> Result<(Status, Option<Value>, Option<String>), String> {
        let command = if matches!(self.options.subject, ServerProgram::Oracle(_)) {
            oracle::rewrite(command, &self.scenario.ids, true)
        } else {
            command.to_owned()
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
        Ok((Status::Pass, Some(json!({"output":output})), None))
    }

    fn console_receipt(
        &mut self,
        regex: &regex::Regex,
    ) -> Result<(Status, Option<Value>, Option<String>), String> {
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
        Ok((Status::Pass, Some(json!({"line":found})), None))
    }

    fn queued_goals_receipt(
        &mut self,
        command: &str,
        kind: &str,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        if self.live.is_some() || !matches!(self.options.subject, ServerProgram::Pumpkin(_)) {
            return Err("await-console requires a frozen native goals query".into());
        }
        let server = self.server.as_mut().ok_or("server is not running")?;
        let age = server.verify_queued_goals_clock(self.elapsed)?;
        let fence = server.queue_goals_observation(command, kind, timeout_ms)?;
        Ok(json!({"command_sent":true,"queued_console_fence":fence,"frozen_game_time":age}))
    }

    fn await_console_receipt(&mut self, regex: &regex::Regex) -> Result<Value, String> {
        let server = self.server.as_mut().ok_or("server is not running")?;
        let line = server.await_goals_observation(regex)?;
        let age = server.verify_queued_goals_clock(self.elapsed)?;
        Ok(json!({"line":line,"frozen_game_time":age}))
    }

    fn await_state_receipt(
        &mut self,
        predicate: Option<&StatePredicate>,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        if self.live.is_some()
            || !self.connected
            || !matches!(self.options.subject, ServerProgram::Pumpkin(_))
        {
            return Err("await-state requires an active authenticated stock actor and frozen native subject".into());
        }
        let predicate = predicate.ok_or("unbound paid state predicate")?;
        let server = self.server.as_mut().ok_or("server is not running")?;
        let receipt = server.await_paid_state(predicate, self.elapsed, timeout_ms)?;
        Ok(json!({
            "predicate": predicate.query(),
            "marker": predicate.marker(),
            "frozen_game_time": receipt.game_time,
            "before_completed_receipt": receipt.before_receipt,
            "after_completed_receipt": receipt.after_receipt,
            "attempts": receipt.attempts,
            "response": receipt.response,
        }))
    }

    fn save_checkpoint(&mut self) -> Result<Value, String> {
        let server = self.server.as_mut().ok_or("server is not running")?;
        server.flush()?;
        Ok(json!({"saved": true}))
    }

    fn completed_clock(&mut self) -> Result<Value, String> {
        if self.live.is_some() || !matches!(self.options.subject, ServerProgram::Pumpkin(_)) {
            return Err("completed-clock requires a frozen native subject".into());
        }
        let server = self.server.as_mut().ok_or("server is not running")?;
        let (game_time, receipt) = server.await_completed_clock(self.elapsed)?;
        Ok(json!({"completed_game_time":game_time,"receipt":receipt}))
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

    fn assert_client_result(
        &self,
        args: &Value,
    ) -> Result<(Status, Option<Value>, Option<String>), String> {
        let pointer = args["pointer"]
            .as_str()
            .ok_or("assert_result requires a JSON pointer")?;
        let expected = args.get("equals").ok_or("assert_result requires equals")?;
        let actual = self.last.as_ref().and_then(|value| value.pointer(pointer));
        Ok(if actual == Some(expected) {
            (Status::Pass, actual.cloned(), None)
        } else {
            (
                Status::Fail,
                actual.cloned(),
                Some(format!(
                    "assert_result {pointer}: expected {expected}, observed {actual:?}"
                )),
            )
        })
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
            return self.assert_client_result(&args);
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
        if command == "disconnect" {
            self.client_teardown_failed = true;
        }
        let action_deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let reply = client.wire.request_with(command, &args, timeout_ms, || {
            if action.server_ticks != 0 {
                advance(server, &mut self.elapsed, action.server_ticks)?;
            }
            Ok(())
        })?;
        if live.is_none() {
            server.verify_clock(self.elapsed)?;
        }
        let status = client_reply_status(&reply)?;
        if command == "disconnect" && status == Status::ManualReview {
            return Err("client did not acknowledge a disconnected state".into());
        }
        if status == Status::Pass
            && command == "hotbar_select"
            && matches!(self.options.subject, ServerProgram::Pumpkin(_))
        {
            require_native_hotbar_receipt(server, &args, &reply, self.connected, action_deadline)?;
            if live.is_none() {
                server.verify_clock(self.elapsed)?;
            }
        }
        if status == Status::Pass {
            match command {
                "join" | "reconnect" => self.connected = true,
                "disconnect" => {
                    require_disconnected(&reply)?;
                    self.connected = false;
                    self.client_teardown_failed = false;
                }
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

fn client_reply_status(reply: &Reply) -> Result<Status, String> {
    Ok(match reply.status.as_str() {
        "PASS" => Status::Pass,
        "FAIL" => Status::Fail,
        "BLOCKED" => Status::Blocked,
        "MANUAL_REVIEW" => Status::ManualReview,
        _ => return Err("unrecognized client status".into()),
    })
}

fn require_native_hotbar_receipt(
    server: &mut Server,
    args: &Value,
    reply: &Reply,
    connected: bool,
    action_deadline: Instant,
) -> Result<(), String> {
    let slot = args["slot"]
        .as_u64()
        .and_then(|slot| u8::try_from(slot).ok())
        .filter(|slot| *slot <= 8)
        .ok_or("invalid stock hotbar slot")?;
    if !connected || reply.result["slot"].as_u64() != Some(u64::from(slot)) {
        return Err("stock hotbar local receipt or active actor did not match the request".into());
    }
    let deadline = action_deadline.min(Instant::now() + Duration::from_secs(5));
    // A real key selection and its outbound client sync are not a native
    // acknowledgement. Wait only for the actual read-only server receipt,
    // without advancing a frozen scenario's game clock.
    server.await_selected_hotbar(USERNAME, slot, deadline)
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

#[test]
fn batch_ports_reserve_every_pair_without_wrapping() {
    assert_eq!(batch_port(40000, 0), Ok(40000));
    assert_eq!(batch_port(40000, 6), Ok(40012));
    assert_eq!(batch_port(65532, 1), Ok(65534));
    assert!(batch_port(65532, 2).is_err());
}

#[test]
fn final_reused_case_retains_captured_origin_after_client_stop()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    fs::create_dir(&first)?;
    fs::create_dir(&second)?;
    // These are independent per-case report owners, not a live process test.
    // The snapshot exists independently of the Client taken by final Stop.
    let origin = ClientOrigin {
        launcher_log: first.join("launcher.log"),
        game_pid: 4242,
        reused: false,
    };
    let mut first_report = ClientReport::new(PathBuf::from("first.txt"), first);
    origin.retain(&mut first_report)?;
    let reused = ClientOrigin {
        reused: true,
        ..origin
    };
    let mut final_report = ClientReport::new(PathBuf::from("last.txt"), second.clone());
    reused.retain(&mut final_report)?;
    let retained: Value =
        serde_json::from_slice(&fs::read(second.join("client/warm-origin.json"))?)?;
    assert_eq!(retained["schema"], 2);
    assert_eq!(retained["game_pid"], 4242);
    assert_eq!(retained["reused"], true);
    assert_eq!(retained["origin_launcher_log"], json!(reused.launcher_log));
    assert_eq!(
        final_report.artifacts,
        vec![PathBuf::from("client/warm-origin.json")]
    );
    assert!(reused.retain(&mut final_report).is_err());
    Ok(())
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

#[cfg(test)]
#[test]
fn client_preflight_uses_actual_parser_and_fixtures() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("tests/client");
    fs::create_dir_all(&dir)?;
    let path = dir.join("fixture.txt");
    let setup = "area 0 0 0 1 1 1\n";
    let valid = "start\nexpect ready\nstop\n";
    fs::write(&path, format!("{setup}{valid}"))?;
    validate(&path)?;
    for (invalid, diagnostic) in [
        ("start\nexpect (?=ready)\nstop\n", "look-around"),
        (
            "start\nfreeze\nexpect ready\nstop\n",
            "invalid step 'freeze'",
        ),
        (
            "start\nlive 120000\nclient-step 10 wait_ticks\nexpect ready\nstop\n",
            "freeze the live visual window",
        ),
        (
            "start\nconfig-update missing.toml demo.toml\nexpect ready\nstop\n",
            "destination staged by config-file",
        ),
    ] {
        fs::write(&path, format!("{setup}{invalid}"))?;
        assert!(
            validate(&path)
                .err()
                .is_some_and(|error| error.contains(diagnostic))
        );
    }
    fs::write(
        &path,
        format!("{setup}config-file fixture.toml demo.toml\n{valid}"),
    )?;
    assert!(validate(&path).is_err());
    fs::write(dir.join("fixture.toml"), "value = 1\n")?;
    validate(&path)?;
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

fn load_client_scenario(path: &Path) -> Result<(String, Scenario), String> {
    let source = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let mut scenario = scenario::parse_client(&source)?;
    resolve_fixtures(path, &mut scenario)?;
    Ok((source, scenario))
}

/// Parser and fixture resolution only: no server preparation, client slot or artifacts.
pub fn validate(path: &Path) -> Result<(), String> {
    load_client_scenario(path).map(|_| ())
}

pub fn run(path: &Path, options: &Options) -> Result<ClientReport, String> {
    let (source, scenario) = load_client_scenario(path)?;
    let artifacts = RunArtifacts::new(path, &options.target, &options.cache)?;
    let mut report = ClientReport::new(path.to_path_buf(), artifacts.directory.clone());
    let slot = ClientSlot::acquire();
    let mut state = Run {
        options,
        scenario: &scenario,
        artifacts: &artifacts,
        server: None,
        client: None,
        client_origin: None,
        peers: BTreeMap::new(),
        peer_logs: Vec::new(),
        elapsed: 0,
        restarts: 0,
        last: None,
        connected: false,
        live: None,
        keep_client_alive: false,
        client_teardown_failed: false,
        client_shutdown_failed: false,
    };
    let skip = slot.is_err();
    if let Err(error) = &slot {
        report.error = Some(error.clone());
    }
    run_steps(&scenario, &source, &mut state, &mut report, skip);
    finish_run(&artifacts, &mut state, &mut report, slot.is_ok())?;
    Ok(report)
}

/// Run multiple graphical client scenarios sequentially while reusing one warm
/// Minecraft Fabric JVM across consecutive scenarios that have no custom client
/// config fixtures. Eliminates repeated ~25-40s JVM cold boots across a batch.
fn batch_port(base: u16, index: usize) -> Result<u16, String> {
    u16::try_from(index)
        .ok()
        .and_then(|index| index.checked_mul(2))
        .and_then(|offset| base.checked_add(offset))
        .filter(|port| *port < u16::MAX)
        .ok_or_else(|| "client batch port pairs exceed 65535".into())
}

pub fn run_batch(paths: &[PathBuf], options: &Options) -> Result<Vec<ClientReport>, String> {
    if let Some(last) = paths.len().checked_sub(1) {
        batch_port(options.port, last)?;
    }
    let slot = ClientSlot::acquire();
    let mut reports = Vec::with_capacity(paths.len());
    let mut shared: Option<(Client, PathBuf)> = None;
    for (index, path) in paths.iter().enumerate() {
        let is_last = index + 1 == paths.len();
        match run_batch_item(
            path,
            index,
            is_last,
            options,
            slot.as_ref().err(),
            &mut shared,
        ) {
            Ok(report) => reports.push(report),
            Err(error) => {
                if let Err(cleanup) = drain_shared_client(&mut shared, &options.cache) {
                    return Err(format!("{error}; {cleanup}"));
                }
                return Err(error);
            }
        }
    }
    drain_shared_client(&mut shared, &options.cache)?;
    Ok(reports)
}

fn drain_shared_client(shared: &mut Option<(Client, PathBuf)>, cache: &Path) -> Result<(), String> {
    drain_owned_client(shared, cache, |client| {
        let mut scratch = Metrics::default();
        client.stop(&mut scratch)
    })
}

fn run_batch_item(
    path: &Path,
    index: usize,
    is_last: bool,
    options: &Options,
    slot_error: Option<&String>,
    shared: &mut Option<(Client, PathBuf)>,
) -> Result<ClientReport, String> {
    let (source, scenario) = load_client_scenario(path)?;
    let reusable = scenario.client_fixtures.is_empty();
    if !reusable {
        drain_shared_client(shared, &options.cache)?;
    }
    let artifacts = RunArtifacts::new(path, &options.target, &options.cache)?;
    let mut report = ClientReport::new(path.to_path_buf(), artifacts.directory.clone());
    let (initial_client, active_client_dir) = if reusable && let Some((c, dir)) = shared.take() {
        (Some(c), dir)
    } else {
        (None, artifacts.client_directory.clone())
    };
    let offset_port = batch_port(options.port, index)?;
    let scenario_options = Options {
        subject: options.subject.clone(),
        mods: options.mods.clone(),
        launcher: options.launcher.clone(),
        bot: options.bot.clone(),
        target: options.target.clone(),
        cache: options.cache.clone(),
        port: offset_port,
        startup_timeout: options.startup_timeout,
        uncapped: options.uncapped,
    };
    let keep_alive = reusable && !is_last;
    let mut state = Run {
        options: &scenario_options,
        scenario: &scenario,
        artifacts: &artifacts,
        server: None,
        client: initial_client,
        client_origin: None,
        peers: BTreeMap::new(),
        peer_logs: Vec::new(),
        elapsed: 0,
        restarts: 0,
        last: None,
        connected: false,
        live: None,
        keep_client_alive: keep_alive,
        client_teardown_failed: false,
        client_shutdown_failed: false,
    };
    if let Some(error) = slot_error {
        report.error = Some(error.clone());
    }
    run_steps(
        &scenario,
        &source,
        &mut state,
        &mut report,
        slot_error.is_some(),
    );
    finish_batch_item(
        &artifacts,
        &active_client_dir,
        &mut state,
        &mut report,
        slot_error.is_none(),
        keep_alive,
        shared,
    )?;
    Ok(report)
}

fn finish_batch_item(
    artifacts: &RunArtifacts,
    active_client_dir: &Path,
    state: &mut Run<'_>,
    report: &mut ClientReport,
    prune: bool,
    keep_alive: bool,
    shared: &mut Option<(Client, PathBuf)>,
) -> Result<(), String> {
    let warm_origin = state.client_origin.clone();
    let mut can_keep = keep_alive
        && !state.client_teardown_failed
        && report.error.is_none()
        && !report
            .steps
            .iter()
            .any(|s| matches!(s.status, Status::Fail | Status::Blocked))
        && state
            .client
            .as_mut()
            .is_some_and(|c| matches!(c.launcher.exited(), Ok(None)));
    if can_keep && let Err(error) = state.disconnect_before_reuse() {
        report.error = Some(error);
        can_keep = false;
    }
    if can_keep {
        let mut client = state.client.take().ok_or("warm client is missing")?;
        if let Err(error) = finish_run_with_client_dir(
            artifacts,
            active_client_dir,
            warm_origin.as_ref(),
            state,
            report,
            prune,
            false,
        ) {
            return match client.stop(&mut report.metrics) {
                Ok(()) => Err(error),
                Err(cleanup) => Err(format!("{error}; client shutdown failed: {cleanup}")),
            };
        }
        match prepare_warm_client_reuse(report, &state.options.cache, active_client_dir) {
            Ok(true) => {
                *shared = Some((client, active_client_dir.to_path_buf()));
                return Ok(());
            }
            Ok(false) => {}
            Err(error) => append_cleanup_error(report, error),
        }
        // A failed evidence/teardown report cannot qualify another scenario.
        // Stop the owned client but retain its source files, including screenshots.
        let stopped = client.stop(&mut report.metrics);
        if let Err(error) = &stopped {
            append_cleanup_error(report, error.clone());
        }
        report.finalize();
        report.save()?;
        stopped?;
    } else {
        finish_run_with_client_dir(
            artifacts,
            active_client_dir,
            warm_origin.as_ref(),
            state,
            report,
            prune,
            true,
        )?;
        if state.client_shutdown_failed {
            return Err("client shutdown failed; batch stopped and owned cache retained".into());
        }
    }
    Ok(())
}

fn paid_tap_observed(steps: &[StepReport]) -> bool {
    let Some(last) = steps.last() else {
        return false;
    };
    let tap = if last.step.starts_with("client read_screen ") {
        if last.status != Status::Pass
            || !last
                .result
                .as_ref()
                .is_some_and(|value| value.get("class").is_some_and(Value::is_null))
        {
            return false;
        }
        steps.get(steps.len().saturating_sub(2))
    } else {
        Some(last)
    };
    tap.is_some_and(|step| {
        step.status == Status::Pass
            && step.result.as_ref().is_some_and(|value| {
                value["mapping"] == "key.use" && value["phase"] == "tap" && value["ticks"] == 1
            })
    })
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
        } else if matches!(step.action, Action::AwaitState { .. })
            && !paid_tap_observed(&report.steps)
        {
            (
                Status::Fail,
                None,
                Some("await-state needs an actual successful current use tap receipt".into()),
            )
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
    finish_run_with_client_dir(
        artifacts,
        &artifacts.client_directory,
        None,
        state,
        report,
        prune,
        true,
    )
}

// Stable Unix ownership only; a multiply linked file cannot establish a
// distinct complete boot-console record. This is not a path-race guarantee.
#[cfg(unix)]
fn exclusive_console_file(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    metadata.is_file() && metadata.nlink() == 1
}

#[test]
fn paid_state_requires_real_current_use_tap_and_optional_exact_closed_screen_receipt() {
    let report_step = |step: &str, status, result| StepReport {
        line: 1,
        step: step.into(),
        status,
        detail: None,
        elapsed_ms: 0,
        result,
        artifacts: Vec::new(),
    };
    let use_tap = || {
        report_step(
            r#"client use {"phase":"tap"}"#,
            Status::Pass,
            Some(json!({"mapping":"key.use","phase":"tap","ticks":1})),
        )
    };
    let read = || {
        report_step(
            r#"client read_screen {"expected_class":null}"#,
            Status::Pass,
            Some(json!({"class":null})),
        )
    };
    assert!(paid_tap_observed(&[use_tap()]));
    assert!(paid_tap_observed(&[use_tap(), read()]));
    assert!(!paid_tap_observed(&[]));
    assert!(!paid_tap_observed(&[read()]));
    assert!(!paid_tap_observed(&[
        use_tap(),
        report_step("tick 1", Status::Pass, None)
    ]));
    assert!(!paid_tap_observed(&[report_step(
        "client use",
        Status::ManualReview,
        Some(json!({"mapping":"key.use","phase":"tap","ticks":1}))
    )]));
    assert!(!paid_tap_observed(&[report_step(
        "client use",
        Status::Pass,
        Some(json!({"mapping":"key.attack","phase":"tap","ticks":1}))
    )]));
    assert!(!paid_tap_observed(&[
        use_tap(),
        report_step(
            r#"client read_screen {"expected_class":null}"#,
            Status::Pass,
            Some(json!({"class":"Screen"}))
        )
    ]));
}

fn reject_complete_console(
    directory: &Path,
    restarts: usize,
    rejection: &LogRejection,
) -> Result<Vec<String>, String> {
    let server = directory.join("server");
    if !fs::symlink_metadata(&server)
        .map_err(|error| error.to_string())?
        .is_dir()
    {
        return Err("missing or linked owned server console directory".into());
    }
    let names: Vec<_> = (1..=restarts)
        .map(|index| format!("console-{index}.log"))
        .chain(std::iter::once("console.log".into()))
        .collect();
    let expected: BTreeSet<_> = names.iter().cloned().collect();
    let mut actual = BTreeSet::new();
    for entry in fs::read_dir(&server).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == "console.log" || (name.starts_with("console-") && name.ends_with(".log")) {
            actual.insert(name.into_owned());
        }
    }
    if actual != expected {
        return Err("incomplete or unexpected owned per-boot server console logs".into());
    }
    for name in &names {
        let path = server.join(name);
        let metadata = fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
        if !metadata.is_file() {
            return Err(format!("missing or linked owned server console: {name}"));
        }
        #[cfg(unix)]
        if !exclusive_console_file(&metadata) {
            return Err(format!("hardlinked owned server console: {name}"));
        }
        let file = fs::File::open(&path).map_err(|error| format!("reading {name}: {error}"))?;
        #[cfg(unix)]
        {
            let opened = file
                .metadata()
                .map_err(|error| format!("reading {name}: {error}"))?;
            if !exclusive_console_file(&opened) {
                return Err(format!(
                    "invalid or hardlinked opened server console: {name}"
                ));
            }
        }
        let mut nonempty = false;
        for (index, line) in BufReader::new(file).lines().enumerate() {
            let line = line.map_err(|error| format!("reading {name}: {error}"))?;
            nonempty = true;
            if rejection.rejects(&line) {
                return Err(format!(
                    "{name}:{} matched rejected server console pattern {}",
                    index + 1,
                    rejection.pattern()
                ));
            }
        }
        if !nonempty {
            return Err(format!("empty owned server console: {name}"));
        }
    }
    Ok(names)
}

fn finalize_log_rejections(scenario: &Scenario, report: &mut ClientReport, restarts: usize) {
    if !scenario
        .steps
        .iter()
        .any(|step| matches!(step.action, Action::RejectLog(_)))
    {
        return;
    }
    if report.steps.len() != scenario.steps.len() {
        append_cleanup_error(report, "incomplete terminal console assertion steps".into());
        return;
    }
    let stopped = scenario
        .steps
        .iter()
        .zip(&report.steps)
        .all(|(authored, observed)| {
            authored.line == observed.line
                && (!matches!(
                    authored.action,
                    Action::Start | Action::Restart | Action::Stop
                ) || observed.status == Status::Pass)
        });
    for (authored, observed) in scenario.steps.iter().zip(&mut report.steps) {
        let Action::RejectLog(rejection) = &authored.action else {
            continue;
        };
        if observed.status == Status::NotRun && observed.detail.is_none() {
            continue; // An earlier failure truly skipped this authored step.
        }
        let start = Instant::now();
        let checked = if observed.status == Status::NotRun
            && observed.detail.as_deref() == Some(PENDING_LOG_REJECTION)
            && stopped
        {
            reject_complete_console(&report.directory, restarts, rejection)
        } else {
            Err("terminal console assertion requires all authored normal stops".into())
        };
        match checked {
            Ok(logs) => {
                observed.status = Status::Pass;
                observed.detail = None;
                observed.result = Some(json!({"checked_server_console_logs": logs}));
            }
            Err(error) => {
                observed.status = Status::Fail;
                observed.detail = Some(error);
                observed.result = None;
            }
        }
        observed.elapsed_ms += start.elapsed().as_millis() as u64;
    }
}

#[cfg(test)]
fn stock_log_guard_report(scenario: &Scenario, source: &str, directory: &Path) -> ClientReport {
    let mut report = ClientReport::new(PathBuf::from("fixture.txt"), directory.to_path_buf());
    for authored in &scenario.steps {
        let pending = matches!(authored.action, Action::RejectLog(_));
        report.steps.push(StepReport {
            line: authored.line,
            step: source
                .lines()
                .nth(authored.line - 1)
                .unwrap_or_default()
                .into(),
            status: if pending {
                Status::NotRun
            } else {
                Status::Pass
            },
            detail: pending.then(|| PENDING_LOG_REJECTION.into()),
            elapsed_ms: 0,
            result: None,
            artifacts: Vec::new(),
        });
    }
    report
}

#[cfg(all(test, unix))]
fn assert_linked_console_is_rejected(
    scenario: &Scenario,
    make_report: &dyn Fn() -> ClientReport,
    first: &Path,
    last: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    fs::remove_file(first)?;
    std::os::unix::fs::symlink(last, first)?;
    let mut linked = make_report();
    finalize_log_rejections(scenario, &mut linked, 1);
    linked.finalize();
    assert_eq!(linked.status, Status::Fail);
    fs::remove_file(first)?;
    fs::write(first, "ordinary\n")?;
    Ok(())
}

#[test]
fn reached_stock_log_rejection_checks_all_complete_boot_logs_before_report_pass()
-> Result<(), Box<dyn std::error::Error>> {
    let source = concat!(
        "area 0 0 0 1 1 1\nstart\nexpect ordinary\nrestart\n",
        r#"reject-log {"pattern":"(?i)panicked|trapped|carrier slots exhausted","ignore_registered_info":["moddedmc: registered content block quark:trapped_acacia_chest (24 states)"]}"#,
        "\nstop"
    );
    let scenario = scenario::parse_client(source)?;
    let temp = tempfile::tempdir()?;
    let server = temp.path().join("server");
    fs::create_dir(&server)?;
    let first = server.join("console-1.log");
    let last = server.join("console.log");
    let make_report = || stock_log_guard_report(&scenario, source, temp.path());
    fs::write(
        &first,
        "20:26:25  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states)\nordinary first boot\n",
    )?;
    fs::write(&last, "ordinary final stop\n")?;
    let mut report = make_report();
    report.finalize();
    assert_eq!(report.status, Status::NotRun);
    finalize_log_rejections(&scenario, &mut report, 1);
    report.finalize();
    assert_eq!(report.status, Status::Pass);
    assert_eq!(
        report.steps[3].result,
        Some(json!({
            "checked_server_console_logs": ["console-1.log", "console.log"]
        }))
    );
    for (path, bytes) in [
        (&first, b"native hook trapped\n".as_slice()),
        (&last, b"ordinary\ncarrier slots exhausted\n".as_slice()),
        (&last, b"20:26:25 ERROR moddedmc: registered content block quark:trapped_acacia_chest (24 states)\n".as_slice()),
        (&last, b"".as_slice()),
        (&last, b"\xff\n".as_slice()),
    ] {
        fs::write(path, bytes)?;
        let mut report = make_report();
        finalize_log_rejections(&scenario, &mut report, 1);
        report.finalize();
        assert_eq!(report.status, Status::Fail);
        assert_eq!(report.steps[3].status, Status::Fail);
        fs::write(path, "ordinary\n")?;
    }
    fs::remove_file(&first)?;
    let mut missing = make_report();
    finalize_log_rejections(&scenario, &mut missing, 1);
    missing.finalize();
    assert_eq!(missing.status, Status::Fail);
    fs::write(&first, "ordinary\n")?;
    let extra = server.join("console-2.log");
    fs::write(&extra, "ordinary\n")?;
    let mut extra_report = make_report();
    finalize_log_rejections(&scenario, &mut extra_report, 1);
    extra_report.finalize();
    assert_eq!(extra_report.status, Status::Fail);
    fs::remove_file(extra)?;
    #[cfg(unix)]
    assert_linked_console_is_rejected(&scenario, &make_report, &first, &last)?;
    let mut no_stop = make_report();
    no_stop.steps[4].status = Status::NotRun;
    finalize_log_rejections(&scenario, &mut no_stop, 1);
    no_stop.finalize();
    assert_eq!(no_stop.status, Status::Fail);
    let mut skipped = make_report();
    skipped.steps[3].detail = None;
    finalize_log_rejections(&scenario, &mut skipped, 1);
    skipped.finalize();
    assert_eq!(skipped.status, Status::NotRun);
    Ok(())
}

#[cfg(unix)]
#[test]
fn stock_log_rejection_requires_distinct_single_link_boot_files()
-> Result<(), Box<dyn std::error::Error>> {
    let source = "area 0 0 0 1 1 1\nstart\nexpect ordinary\nrestart\nreject-log panicked\nstop";
    let scenario = scenario::parse_client(source)?;
    let temp = tempfile::tempdir()?;
    let server = temp.path().join("server");
    fs::create_dir(&server)?;
    let first = server.join("console-1.log");
    let last = server.join("console.log");
    let outside = temp.path().join("outside-fixture.txt");
    fs::write(&outside, "ordinary unrelated synthetic text\n")?;
    fs::hard_link(&outside, &first)?;
    fs::write(&last, "ordinary final boot\n")?;
    let make_report = || stock_log_guard_report(&scenario, source, temp.path());
    let verify_refusal = || {
        let mut linked = make_report();
        finalize_log_rejections(&scenario, &mut linked, 1);
        linked.finalize();
        assert_eq!(linked.status, Status::Fail);
        assert_eq!(linked.steps[3].status, Status::Fail);
        assert!(linked.steps[3].result.is_none());
        assert!(
            linked.steps[3]
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("hardlinked owned server console"))
        );
    };
    verify_refusal();
    assert_eq!(
        fs::read_to_string(&outside)?,
        "ordinary unrelated synthetic text\n"
    );
    fs::remove_file(&first)?;
    fs::write(&first, "ordinary first boot\n")?;
    fs::remove_file(&last)?;
    // The expected names exist, but sharing the inode cannot establish two
    // distinct owned boot files.
    fs::hard_link(&first, &last)?;
    verify_refusal();
    assert_eq!(fs::read_to_string(&first)?, "ordinary first boot\n");

    fs::remove_file(&last)?;
    fs::write(&last, "ordinary final boot\n")?;
    let mut ordinary = make_report();
    finalize_log_rejections(&scenario, &mut ordinary, 1);
    ordinary.finalize();
    assert_eq!(ordinary.status, Status::Pass);
    assert_eq!(
        ordinary.steps[3].result,
        Some(json!({
            "checked_server_console_logs": ["console-1.log", "console.log"]
        }))
    );
    assert_eq!(
        fs::read_to_string(&outside)?,
        "ordinary unrelated synthetic text\n"
    );
    Ok(())
}

fn append_cleanup_error(report: &mut ClientReport, error: String) {
    if let Some(previous) = report.error.as_mut() {
        previous.push_str("; cleanup: ");
        previous.push_str(&error);
    } else {
        report.error = Some(error);
    }
}

fn finish_run_with_client_dir(
    artifacts: &RunArtifacts,
    client_directory: &Path,
    warm_origin: Option<&ClientOrigin>,
    state: &mut Run<'_>,
    report: &mut ClientReport,
    prune: bool,
    remove_client_dir: bool,
) -> Result<(), String> {
    if state.live.take().is_some()
        && let Some(server) = state.server.as_mut()
        && let Err(error) = server.require("tick freeze", "The game is frozen")
    {
        append_cleanup_error(report, error);
    }
    if let Err(error) = state.stop_peers() {
        append_cleanup_error(report, error);
    }
    let client_stopped = if let Some(mut client) = state.client.take() {
        match client.stop(&mut report.metrics) {
            Ok(()) => true,
            Err(error) => {
                state.client_teardown_failed = true;
                state.client_shutdown_failed = true;
                append_cleanup_error(report, error);
                false
            }
        }
    } else {
        !state.client_teardown_failed
    };
    if let Some(mut server) = state.server.take()
        && let Err(error) = server.request_stop().and_then(|()| server.finish_stop())
    {
        append_cleanup_error(report, error);
    }
    match artifacts.collect_client_from(client_directory) {
        Ok(files) => report.artifacts = files,
        Err(error) => append_cleanup_error(report, error),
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
    if let Some(origin) = warm_origin
        && let Err(error) = origin.retain(report)
    {
        append_cleanup_error(report, format!("writing client origin receipt: {error}"));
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
    // Stop/restart joined the raw console writers; scan before any success,
    // evidence publication, cleanup or warm-client reuse can be authorized.
    finalize_log_rejections(state.scenario, report, state.restarts);
    report.finalize();
    report.save()?;
    // Preserve source evidence until the report is finalized and saved successfully.
    if remove_client_dir
        && client_stopped
        && !state.client_teardown_failed
        && report.status == Status::Pass
        && let Err(error) = artifacts.remove_client_directory_from(client_directory)
    {
        append_cleanup_error(report, error);
        report.finalize();
        report.save()?;
    }
    if prune {
        artifacts.prune()?;
    }
    Ok(())
}
