use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    oracle::{self, Oracle},
    scenario::{Scenario, StateFeedback, StatePredicate, queued_goals_kind, stock_info_payload},
};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(45);
const BOOT_TIMEOUT: Duration = Duration::from_secs(180);
const PACK_BOOT_TIMEOUT: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_millis(25);
const STORAGE: &str = "moddedmc_harness:sync";

#[derive(Clone, PartialEq, Eq)]
pub enum ServerProgram {
    Vanilla(PathBuf),
    Oracle(Oracle),
    Pumpkin(PathBuf),
}

impl ServerProgram {
    pub fn parse(value: &str) -> Result<Self, String> {
        if let Some(jar) = value.strip_prefix("vanilla:") {
            Ok(Self::Vanilla(file(jar)?))
        } else if let Some(descriptor) = value.strip_prefix("oracle:") {
            Ok(Self::Oracle(Oracle::read(&file(descriptor)?)?))
        } else {
            Ok(Self::Pumpkin(file(value)?))
        }
    }

    pub const fn is_vanilla(&self) -> bool {
        matches!(self, Self::Vanilla(_))
    }

    pub fn prepare_bundler(&self) -> Result<(), String> {
        if let Self::Vanilla(jar) = self {
            let cache = jar.with_file_name("META-INF");
            fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
            let lock = File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(cache.join("moddedmc-harness.lock"))
                .map_err(|e| e.to_string())?;
            lock.lock().map_err(|e| e.to_string())?;
            let mut command = vanilla_java(jar, true);
            command.current_dir(&cache);
            #[cfg(windows)]
            hide_window(&mut command);
            let output = command
                .output()
                .map_err(|e| format!("starting Java: {e}"))?;
            if !output.status.success()
                || !String::from_utf8_lossy(&output.stdout)
                    .contains("Empty main class specified, exiting")
            {
                return Err(format!(
                    "preparing {}: {}{}",
                    jar.display(),
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
        }
        Ok(())
    }

    fn command(&self) -> Command {
        match self {
            Self::Vanilla(jar) => vanilla_java(jar, false),
            Self::Oracle(oracle) => {
                let exe = oracle.java.as_deref().unwrap_or_else(|| Path::new("java"));
                let mut command = java(exe);
                command.args(&oracle.args).arg("nogui");
                command
            }
            Self::Pumpkin(exe) => {
                let mut command = Command::new(exe);
                command
                    .env("RAYON_NUM_THREADS", "2")
                    .env("TOKIO_WORKER_THREADS", "2");
                command
            }
        }
    }
}

fn java(exe: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(exe);
    command.args([
        "-Xmx1G",
        "-XX:ActiveProcessorCount=2",
        "-Duser.language=en",
        "-Duser.country=US",
        "-Dfile.encoding=UTF-8",
    ]);
    command
}

fn vanilla_java(jar: &Path, extract_only: bool) -> Command {
    let mut command = java("java");
    let mut cache = std::ffi::OsString::from("-DbundlerRepoDir=");
    cache.push(jar.with_file_name("META-INF"));
    command.arg(cache);
    if extract_only {
        command.arg("-DbundlerMainClass=");
    }
    command.arg("-jar").arg(jar).arg("nogui");
    command
}

pub fn file(path: impl AsRef<Path>) -> Result<PathBuf, String> {
    let path = path.as_ref();
    let full = std::path::absolute(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if !full.is_file() {
        return Err(format!("{} is not a file", full.display()));
    }
    Ok(full)
}

pub struct Process {
    child: Child,
    stdin: ChildStdin,
    events: Receiver<String>,
    reader: Option<JoinHandle<io::Result<()>>>,
    log: PathBuf,
}

impl Process {
    pub fn spawn(mut command: Command, dir: &Path, name: &str) -> Result<Self, String> {
        let log = dir.join(format!("{name}.log"));
        let mut output = File::create(&log).map_err(|e| format!("{}: {e}", log.display()))?;
        let (source, sink) = io::pipe().map_err(|e| e.to_string())?;
        command
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(sink.try_clone().map_err(|e| e.to_string())?)
            .stderr(sink);
        #[cfg(windows)]
        hide_window(&mut command);
        let mut child = command
            .spawn()
            .map_err(|e| format!("starting {name}: {e}"))?;
        let (send, events) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut incoming = BufReader::new(source);
            let mut bytes = Vec::new();
            while incoming.read_until(b'\n', &mut bytes)? != 0 {
                output.write_all(&bytes)?;
                let text = String::from_utf8_lossy(&bytes);
                let _ = send.send(text.trim_end_matches(['\r', '\n']).into());
                bytes.clear();
            }
            Ok(())
        });
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{name} has no stdin"));
        };
        Ok(Self {
            child,
            stdin,
            events,
            reader: Some(reader),
            log,
        })
    }

    pub fn send(&mut self, line: &str) -> Result<(), String> {
        writeln!(self.stdin, "{line}")
            .and_then(|()| self.stdin.flush())
            .map_err(|e| format!("writing {}: {e}", self.log.display()))
    }

    pub fn until(
        &self,
        label: &str,
        timeout: Duration,
        done: impl FnMut(&str) -> bool,
    ) -> Result<Vec<String>, String> {
        until_log(&self.events, &self.log, label, timeout, done)
    }

    fn until_before(
        &self,
        label: &str,
        deadline: Instant,
        done: impl FnMut(&str) -> bool,
    ) -> Result<Vec<String>, String> {
        until_log_before(&self.events, &self.log, label, deadline, done)
    }

    fn finish(&mut self) -> Result<(), String> {
        self.finish_with_timeout(BOOT_TIMEOUT)
    }

    pub fn finish_with_timeout(&mut self, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().map_err(|e| e.to_string())?
                && self.reader.as_ref().is_none_or(JoinHandle::is_finished)
            {
                if let Some(reader) = self.reader.take() {
                    reader
                        .join()
                        .map_err(|_| "log reader panicked")?
                        .map_err(|e| e.to_string())?;
                }
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("{} exited with {status}", self.log.display()))
                };
            }
            if Instant::now() >= deadline {
                return Err(format!("shutdown timed out: {}", self.log.display()));
            }
            thread::sleep(POLL);
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None) | Err(_)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        // Windows descendants can retain a redirected pipe after a forced kill.
        // Only join the reader on the bounded, graceful shutdown path.
    }
}

fn until_log(
    events: &Receiver<String>,
    log: &Path,
    label: &str,
    timeout: Duration,
    mut done: impl FnMut(&str) -> bool,
) -> Result<Vec<String>, String> {
    let deadline = Instant::now() + timeout;
    let mut lines = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let line = events
            .recv_timeout(remaining)
            .map_err(|e| format!("waiting for {label} in {}: {e}", log.display()))?;
        if done(&line) {
            return Ok(lines);
        }
        lines.push(line);
    }
}

// The ordinary reader uses a relative timeout per receive. A busy event
// queue can still supply a value at zero remaining time. The explicitly
// deadline-bound paid observer must stop independently of queue activity.
fn until_log_before(
    events: &Receiver<String>,
    log: &Path,
    label: &str,
    deadline: Instant,
    mut done: impl FnMut(&str) -> bool,
) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    loop {
        let line = events
            .recv_timeout(state_remaining(deadline)?)
            .map_err(|e| format!("waiting for {label} in {}: {e}", log.display()))?;
        state_remaining(deadline)?;
        let matched = done(&line);
        state_remaining(deadline)?;
        if matched {
            return Ok(lines);
        }
        lines.push(line);
    }
}

fn wait_for_server_ready(
    events: &Receiver<String>,
    log: &Path,
    timeout: Duration,
    vanilla: bool,
    windows_client: bool,
) -> Result<Vec<String>, String> {
    const WORLD_OPEN_MISSING: &str =
        "Could not open world content: The system cannot find the path specified. (os error 3)";
    let mut world_open_missing = false;
    until_log(events, log, "server ready", timeout, |line| {
        world_open_missing |=
            windows_client && !vanilla && line.trim_end().ends_with(WORLD_OPEN_MISSING);
        if vanilla {
            line.contains("Done (") && line.contains("For help")
        } else {
            line.contains("Started server; took")
        }
    })
    .map_err(|mut error| {
        if world_open_missing {
            error.push_str(
                "; the server reported a missing path while opening world content. If the run directory is deeply nested, retry with a shorter isolated --run-root.",
            );
        }
        error
    })
}

#[cfg(windows)]
fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt as _;
    command.creation_flags(0x0800_0000);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PackFixture {
    Standard,
    RefusedLoopback,
}

struct QueuedGoalsObservation {
    start: usize,
    kind: String,
    deadline: Instant,
}

#[derive(Debug)]
pub struct StateReceipt {
    pub game_time: u64,
    pub before_receipt: i32,
    pub after_receipt: i32,
    pub attempts: u32,
    pub response: String,
}

pub struct Server {
    boot_timeout: Duration,
    pack_fixture: PackFixture,
    process: Process,
    vanilla: bool,
    legacy_commands: bool,
    legacy_console: bool,
    pub dir: PathBuf,
    pub port: u16,
    pub origin: u64,
    fence: u64,
    pub history: Vec<String>,
    pub expect_cursor: usize,
    startup_end: usize,
    startup_expect_cursor: usize,
    queued_goals: Option<QueuedGoalsObservation>,
}

impl Server {
    pub fn start(
        program: &ServerProgram,
        scenario: &Scenario,
        dir: PathBuf,
        subject_mods: Option<&Path>,
    ) -> Result<Self, String> {
        Self::start_at(program, scenario, dir, subject_mods, None)
    }

    pub fn start_at(
        program: &ServerProgram,
        scenario: &Scenario,
        dir: PathBuf,
        subject_mods: Option<&Path>,
        requested_port: Option<u16>,
    ) -> Result<Self, String> {
        let socket = TcpListener::bind(("127.0.0.1", requested_port.unwrap_or(0)))
            .map_err(|error| format!("reserving isolated server port: {error}"))?;
        let port = socket
            .local_addr()
            .map_err(|error| error.to_string())?
            .port();
        #[cfg(windows)]
        if requested_port.is_some()
            && matches!(program, ServerProgram::Pumpkin(_))
            && scenario
                .properties
                .get("save-player-data")
                .is_some_and(|value| value == "true")
        {
            check_client_player_save(&dir)?;
        }
        fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let advertised_java = match program {
            ServerProgram::Vanilla(_) => Some("26.4.1"),
            ServerProgram::Oracle(oracle) => Some(oracle.minecraft.as_str()),
            ServerProgram::Pumpkin(_) => None,
        };
        configure(
            scenario,
            &dir,
            port,
            advertised_java.is_some(),
            requested_port.is_none(),
            subject_mods.is_some(),
        )?;
        if let ServerProgram::Oracle(oracle) = program {
            oracle.mount(&dir)?;
        }
        if let Some(mods) = subject_mods {
            oracle::stage_subject_mods(mods, &dir)?;
        }
        for file in &scenario.server_fixtures {
            let target = dir.join(file.root).join(&file.dest);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            File::open(&file.source)
                .and_then(|mut source| io::copy(&mut source, &mut File::create_new(&target)?))
                .map_err(|e| {
                    format!(
                        "staging server fixture {} at {}: {e}",
                        file.source.display(),
                        target.display()
                    )
                })?;
        }
        scenario.stage_datapacks(&dir)?;
        let pack_fixture = if scenario.one_tunnel_pack {
            PackFixture::RefusedLoopback
        } else {
            PackFixture::Standard
        };
        let pack_socket = if pack_fixture == PackFixture::Standard
            && requested_port.is_some()
            && matches!(program, ServerProgram::Pumpkin(_))
        {
            Some(
                TcpListener::bind((
                    "127.0.0.1",
                    port.checked_add(1).ok_or("no resource-pack port")?,
                ))
                .map_err(|error| format!("reserving isolated resource-pack port: {error}"))?,
            )
        } else {
            None
        };
        drop(socket);
        drop(pack_socket);
        let boot_timeout = if subject_mods.is_some() {
            PACK_BOOT_TIMEOUT
        } else {
            BOOT_TIMEOUT
        };
        Self::boot(
            program,
            dir,
            port,
            requested_port.is_some(),
            boot_timeout,
            pack_fixture,
        )
    }

    pub fn restart_client(mut self, program: &ServerProgram, index: usize) -> Result<Self, String> {
        self.request_stop()?;
        self.finish_stop()?;
        let dir = self.dir.clone();
        let port = self.port;
        let boot_timeout = self.boot_timeout;
        let pack_fixture = self.pack_fixture;
        drop(self);
        fs::rename(
            dir.join("console.log"),
            dir.join(format!("console-{index}.log")),
        )
        .map_err(|error| error.to_string())?;
        Self::boot(program, dir, port, true, boot_timeout, pack_fixture)
    }

    fn boot(
        program: &ServerProgram,
        dir: PathBuf,
        port: u16,
        isolated_client: bool,
        boot_timeout: Duration,
        pack_fixture: PackFixture,
    ) -> Result<Self, String> {
        let advertised_java = match program {
            ServerProgram::Vanilla(_) => Some("26.4.1"),
            ServerProgram::Oracle(oracle) => Some(oracle.minecraft.as_str()),
            ServerProgram::Pumpkin(_) => None,
        };
        let mut command = program.command();
        if matches!(program, ServerProgram::Pumpkin(_)) {
            // Console freeze can arrive after the ticker has already admitted a game tick.
            command.env("MODDEDMC_HARNESS_START_FROZEN", "1");
            if !isolated_client && std::env::var_os("MODDEDMC_PACK_BIND").is_none() {
                // The OS only assigns the game port. Its neighbor may already be in use.
                command.env("MODDEDMC_PACK_BIND", "127.0.0.1:0");
            }
        }
        if isolated_client {
            command
                .env_remove("MODDEDMC_PACK_URL")
                .env_remove("MODDEDMC_PACK_BIND");
        }
        if pack_fixture == PackFixture::RefusedLoopback {
            if !isolated_client || !matches!(program, ServerProgram::Pumpkin(_)) {
                return Err("one-tunnel-pack requires an isolated native client scenario".into());
            }
            // Never inherit an arbitrary external URL and never pretend a reachable
            // endpoint is down. The client also observes this exact offer after reload.
            let refused = std::net::SocketAddr::from(([127, 0, 0, 1], 1));
            if std::net::TcpStream::connect_timeout(&refused, Duration::from_secs(3)).is_ok() {
                return Err("The fixed local one-tunnel HTTP witness is reachable".into());
            }
            command
                // The fixture's cold/warm proof reads debug-level per-connection counters.
                // An inherited RUST_LOG can override pumpkin.toml even in an isolated run.
                .env("RUST_LOG", "debug")
                .env("MODDEDMC_PACK_TRANSPORT", "game")
                .env(
                    "MODDEDMC_PACK_URL",
                    "http://127.0.0.1:1/unreachable-pack.zip",
                )
                .env("MODDEDMC_PACK_BIND", "127.0.0.1:0");
        }
        let process = Process::spawn(command, &dir, "console")?;
        let mut server = Self {
            boot_timeout,
            pack_fixture,
            process,
            vanilla: advertised_java.is_some(),
            legacy_console: advertised_java.is_some_and(uses_legacy_console),
            legacy_commands: matches!(program, ServerProgram::Oracle(oracle) if oracle.legacy_commands),
            dir,
            port,
            origin: 0,
            fence: 0,
            history: Vec::new(),
            expect_cursor: 0,
            startup_end: 0,
            startup_expect_cursor: 0,
            queued_goals: None,
        };
        server.history = wait_for_server_ready(
            &server.process.events,
            &server.process.log,
            boot_timeout,
            server.vanilla,
            cfg!(windows) && isolated_client,
        )?;
        // Only the current process's pre-ready console belongs to startup receipts.
        server.startup_end = server.history.len();
        let version_line =
            advertised_java.map(|version| format!("Starting minecraft server version {version}"));
        if !server.history.iter().any(|line| {
            version_line.as_deref().map_or_else(
                || line.contains("Java Minecraft (Protocol 779)"),
                |expected| line.ends_with(expected),
            )
        }) {
            return Err(format!(
                "{} did not advertise Java {} at startup",
                server.dir.display(),
                advertised_java.unwrap_or("26.4.1")
            ));
        }
        server.require("tick freeze", "The game is frozen")?;
        server.origin = server.settled_frozen_clock()?;
        Ok(server)
    }

    pub fn prepare(&mut self, scenario: &Scenario) -> Result<(), String> {
        let rules = if self.legacy_commands {
            [
                ("doMobSpawning", "false"),
                ("doDaylightCycle", "false"),
                ("doWeatherCycle", "false"),
                ("randomTickSpeed", "0"),
                ("spawnRadius", "0"),
            ]
        } else {
            [
                ("minecraft:spawn_mobs", "false"),
                ("minecraft:advance_time", "false"),
                ("minecraft:advance_weather", "false"),
                ("minecraft:random_tick_speed", "0"),
                ("minecraft:respawn_radius", "0"),
            ]
        };
        for (rule, value) in rules {
            let command = format!("gamerule {rule} {value}");
            let feedback = self.command(&command)?;
            if !feedback.iter().any(|line| {
                line.rsplit_once(" is now set to")
                    .is_some_and(|(_, output)| output.trim_start_matches(':').trim_start() == value)
            }) {
                return Err(format!(
                    "{} rejected {command:?}: {feedback:?}",
                    self.dir.display()
                ));
            }
        }
        self.require("setworldspawn 0 150 0", "Set the world spawn point")?;
        let [min_x, _, min_z] = scenario.area.min;
        let [max_x, _, max_z] = scenario.area.max;
        self.require(
            &format!("forceload add {min_x} {min_z} {max_x} {max_z}"),
            "force loaded",
        )?;
        let deadline = Instant::now() + BOOT_TIMEOUT;
        for (chunk_x, chunk_z) in scenario.area.chunks() {
            let query = format!("execute if loaded {} 0 {}", chunk_x * 16, chunk_z * 16);
            loop {
                let out = self.command(&query)?;
                if out.iter().any(|s| s.starts_with("Test passed")) {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(format!(
                        "{query} did not succeed in {}: {out:?}",
                        self.dir.display()
                    ));
                }
                thread::sleep(POLL);
            }
        }
        self.verify_clock(0)?;
        self.expect_cursor = self.history.len();
        Ok(())
    }

    /// Consume a receipt from this boot, independently of the scenario console cursor.
    pub fn expect_startup(&mut self, regex: &regex::Regex) -> Option<String> {
        consume_startup(
            &self.history,
            self.startup_end,
            &mut self.startup_expect_cursor,
            regex,
        )
    }

    pub fn command(&mut self, command: &str) -> Result<Vec<String>, String> {
        self.command_with_timeout(command, COMMAND_TIMEOUT)
    }

    fn command_with_timeout(
        &mut self,
        command: &str,
        timeout: Duration,
    ) -> Result<Vec<String>, String> {
        self.command_fenced(command, timeout, None)
    }

    fn command_before(&mut self, command: &str, deadline: Instant) -> Result<Vec<String>, String> {
        self.command_fenced(command, state_remaining(deadline)?, Some(deadline))
    }

    fn command_fenced(
        &mut self,
        command: &str,
        timeout: Duration,
        deadline: Option<Instant>,
    ) -> Result<Vec<String>, String> {
        self.fence += 1;
        let marker = format!("harness_fence_{}", self.fence);
        self.process.send(command)?;
        self.process
            .send(&format!("data get storage {STORAGE} {marker}"))?;
        let marker = format!("Found no elements matching {marker}");
        let vanilla = self.vanilla;
        let legacy_console = self.legacy_console;
        let done =
            |line: &str| feedback(line, vanilla, legacy_console).is_some_and(|text| text == marker);
        let raw = if let Some(deadline) = deadline {
            self.process.until_before(command, deadline, done)?
        } else {
            self.process.until(command, timeout, done)?
        };
        let mut output = Vec::new();
        let mut continuation = false;
        for line in raw {
            if let Some(text) = feedback(&line, vanilla, legacy_console) {
                output.push(text.into());
                continuation = vanilla;
            } else if continuation && !line.starts_with('[') {
                output.push(line.trim().into());
            } else {
                continuation = false;
            }
            self.history.push(line);
        }
        Ok(output)
    }

    /// Verify that the exact authored frozen age is still the real native
    /// clock. This adds only read-only queries, never a world tick or sleep.
    pub fn verify_queued_goals_clock(&mut self, elapsed: u64) -> Result<u64, String> {
        if self.vanilla
            || !self
                .command("tick query")?
                .iter()
                .any(|line| line == "The game is frozen")
        {
            return Err("await-console requires the frozen native server".into());
        }
        let age = self
            .origin
            .checked_add(elapsed)
            .ok_or("game clock overflow")?;
        self.verify_clock(elapsed)?;
        Ok(age)
    }

    fn wait_scoped_console(
        &mut self,
        start: usize,
        deadline: Instant,
        label: &str,
        mut accepts: impl FnMut(&str) -> bool,
    ) -> Result<(usize, String), String> {
        console_remaining(deadline)?;
        if start > self.history.len() {
            return Err("invalid queued console cursor".into());
        }
        if let Some(found) = scoped_console_line(&self.history, start, &mut accepts) {
            return Ok(found);
        }
        let (raw, line) = capture_console_line(
            &self.process.events,
            &self.process.log,
            label,
            deadline,
            accepts,
        )?;
        self.history.extend(raw);
        let index = self.history.len();
        self.history.push(line.clone());
        Ok((index, line))
    }

    /// The Host's existing goals queue is FIFO at `ServerTickStart`, even while
    /// frozen. An exact fresh unknown-kind sentinel drains all older requests;
    /// a synchronous vanilla command fence alone cannot establish this scope.
    pub fn queue_goals_observation(
        &mut self,
        command: &str,
        kind: &str,
        timeout_ms: u64,
    ) -> Result<String, String> {
        if self.queued_goals.is_some()
            || self.vanilla
            || queued_goals_kind(command) != Some(kind)
            || !(1..=30000).contains(&timeout_ms)
        {
            return Err("invalid or pending queued native goals observation".into());
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        self.fence = self
            .fence
            .checked_add(1)
            .ok_or("queued console fence overflow")?;
        let marker = format!("moddedmc_harness:console_fence_{}", self.fence);
        let receipt = format!("goals {marker} no loaded mobs");
        let before = self.history.len();
        console_remaining(deadline)?;
        self.process.send(&format!("moddedmc goals {marker}"))?;
        let (index, _) =
            self.wait_scoped_console(before, deadline, "queued goals fence", |line| {
                stock_info_payload(line) == Some(receipt.as_str())
            })?;
        // The actual sentinel stays in the raw log but must not satisfy a
        // later authored history pattern. All prior queue output is behind it.
        self.history.remove(index);
        self.expect_cursor = self.history.len();
        let start = self.history.len();
        console_remaining(deadline)?;
        // The authored query itself is issued exactly once. Its asynchronous
        // result, not an empty synchronous feedback list, is the next proof.
        self.process.send(command)?;
        self.queued_goals = Some(QueuedGoalsObservation {
            start,
            kind: kind.into(),
            deadline,
        });
        Ok(marker)
    }

    /// Observe only this one already-issued request's actual INFO output. No
    /// reissue, implicit retry, arbitrary command, or stale previous cursor.
    pub fn await_goals_observation(&mut self, regex: &regex::Regex) -> Result<String, String> {
        let pending = self
            .queued_goals
            .take()
            .ok_or("no queued goals observation")?;
        let prefix = format!("goals {} ", pending.kind);
        let (index, line) = self.wait_scoped_console(
            pending.start,
            pending.deadline,
            "queued goals observation",
            |line| matches_goal_info(line, &prefix, regex),
        )?;
        self.expect_cursor = index + 1;
        Ok(line)
    }

    /// Observe the actual selected slot for this run's authenticated stock
    /// actor. The native server dispatches packets even with game time frozen.
    /// Each read uses the existing serial, uniquely fenced console command.
    pub fn await_selected_hotbar(
        &mut self,
        username: &str,
        slot: u8,
        deadline: Instant,
    ) -> Result<(), String> {
        if slot > 8
            || username.is_empty()
            || username.len() > 16
            || !username
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return Err("invalid stock actor or hotbar slot".into());
        }
        let query = format!("data get entity {username} SelectedItemSlot");
        let mut latest = "no fenced selected-slot response".to_owned();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "{username} did not select hotbar slot {slot} before deadline; last: {latest}"
                ));
            }
            let start = self.history.len();
            let output = self
                .command_with_timeout(&query, remaining)
                .map_err(|error| {
                    format!("{username} selected-slot observation failed: {error}; last: {latest}")
                })?;
            // A real data get generates its own single response or an error.
            // Never take one matching line from an ambiguous console window.
            let [receipt] = output.as_slice() else {
                return Err(format!("ambiguous selected-slot response: {output:?}"));
            };
            let Some(observed) = selected_hotbar_response(&output, username) else {
                return Err(format!("invalid selected-slot response: {output:?}"));
            };
            latest.clone_from(receipt);
            // The complete process log already contains the raw observation.
            // Do not let this internal probe satisfy a future authored expect.
            hide_owned_slot_feedback(
                &mut self.history,
                start,
                receipt,
                self.vanilla,
                self.legacy_console,
            );
            if Instant::now() >= deadline {
                return Err(format!(
                    "{username} did not select hotbar slot {slot} before deadline; last: {latest}"
                ));
            }
            if observed == slot {
                return Ok(());
            }
            thread::sleep(POLL.min(deadline.saturating_duration_since(Instant::now())));
        }
    }

    /// Opt-in, read-only native receipt for the real end of all blocking tick-end
    /// handlers. The owner echoes a unique request number in its one response.
    /// No separate console marker can overtake this command's asynchronous reply.
    pub fn await_completed_clock(&mut self, elapsed: u64) -> Result<(u64, i32), String> {
        self.await_completed_clock_scoped(elapsed, None)
    }

    fn await_completed_clock_until(
        &mut self,
        elapsed: u64,
        deadline: Instant,
    ) -> Result<(u64, i32), String> {
        self.await_completed_clock_scoped(elapsed, Some(deadline))
    }

    fn await_completed_clock_scoped(
        &mut self,
        elapsed: u64,
        strict_deadline: Option<Instant>,
    ) -> Result<(u64, i32), String> {
        if self.vanilla {
            return Err("completed-clock requires a native server".into());
        }
        let expected = self
            .origin
            .checked_add(elapsed)
            .ok_or("game clock overflow")?;
        let deadline = strict_deadline.unwrap_or_else(|| Instant::now() + COMMAND_TIMEOUT);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "completed-clock timed out at expected game time {expected}"
                ));
            }
            self.fence = self
                .fence
                .checked_add(1)
                .ok_or("console receipt counter overflow")?;
            let receipt =
                i32::try_from(self.fence).map_err(|_| "completed-clock receipt overflow")?;
            let prefix = format!("Completed overworld game time {receipt}: ");
            self.process
                .send(&format!("tick query completed {receipt}"))?;
            let mut observed = None;
            let legacy_console = self.legacy_console;
            let done = |line: &str| {
                let Some(text) = feedback(line, false, legacy_console) else {
                    return false;
                };
                if !text.starts_with(prefix.as_str()) {
                    return false;
                }
                observed = completed_clock_response(text, receipt);
                true
            };
            let raw = if strict_deadline.is_some() {
                self.process
                    .until_before("completed-clock", deadline, done)?
            } else {
                self.process.until(
                    "completed-clock",
                    deadline.saturating_duration_since(Instant::now()),
                    done,
                )?
            };
            // The matched receipt remains in the actual process log but is not
            // a candidate for later unrelated authored history assertions.
            self.history.extend(raw);
            if Instant::now() >= deadline {
                return Err(format!(
                    "completed-clock timed out at expected game time {expected}"
                ));
            }
            match observed.ok_or("invalid completed-clock receipt")? {
                CompletedClockResponse::Pending => {
                    thread::sleep(POLL.min(deadline.saturating_duration_since(Instant::now())));
                }
                CompletedClockResponse::Ready(game_time) if game_time == expected => {
                    return Ok((game_time, receipt));
                }
                CompletedClockResponse::Ready(game_time) => {
                    return Err(format!(
                        "completed-clock: expected {expected}, observed {game_time}"
                    ));
                }
            }
        }
    }

    fn verify_state_clock(
        &mut self,
        elapsed: u64,
        deadline: Instant,
    ) -> Result<(u64, i32), String> {
        let status = self.command_before("tick query", deadline)?;
        if status.first().map(String::as_str) != Some("The game is frozen") {
            return Err(format!(
                "await-state requires a frozen native clock: {status:?}"
            ));
        }
        let (age, receipt) = self.await_completed_clock_until(elapsed, deadline)?;
        let output = self.command_before("time query gametime", deadline)?;
        if !state_raw_clock_matches(&output, age) {
            return Err(format!(
                "await-state raw game age must be {age}: {output:?}"
            ));
        }
        state_remaining(deadline)?;
        Ok((age, receipt))
    }

    /// Explicit, read-only paid-state observation after one actual use tap.
    /// The original marker command is not run here and is never retried.
    pub fn await_paid_state(
        &mut self,
        predicate: &StatePredicate,
        elapsed: u64,
        timeout_ms: u64,
    ) -> Result<StateReceipt, String> {
        if self.vanilla || !(1..=30000).contains(&timeout_ms) {
            return Err("invalid or non-native paid state observation".into());
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let (age, before_receipt) = self.verify_state_clock(elapsed, deadline)?;
        let mut attempts = 0;
        loop {
            let output = self.command_before(predicate.query(), deadline)?;
            attempts += 1;
            let matched = state_condition_reply(&output, predicate.feedback())?;
            // Only this newly fenced query can prove readiness. Internal
            // feedback remains in complete raw log, not in a later expect scope.
            self.expect_cursor = self.history.len();
            state_remaining(deadline)?;
            if matched {
                let (after, after_receipt) = self.verify_state_clock(elapsed, deadline)?;
                if after != age {
                    return Err("paid state observation advanced the frozen game clock".into());
                }
                self.expect_cursor = self.history.len();
                return Ok(StateReceipt {
                    game_time: age,
                    before_receipt,
                    after_receipt,
                    attempts,
                    response: output
                        .into_iter()
                        .next()
                        .ok_or("missing paid state reply")?,
                });
            }
            thread::sleep(POLL.min(state_remaining(deadline)?));
        }
    }

    pub fn require(&mut self, command: &str, expected: &str) -> Result<(), String> {
        let output = self.command(command)?;
        if !output.iter().any(|line| line.contains(expected)) {
            return Err(format!(
                "{} rejected {command:?}: {output:?}",
                self.dir.display()
            ));
        }
        Ok(())
    }

    fn clock(&mut self) -> Result<u64, String> {
        self.command("time query gametime")?
            .iter()
            .find_map(|line| {
                line.strip_prefix("The game time is ")
                    .and_then(|clock| clock.strip_suffix(" tick(s)"))
                    .or_else(|| line.strip_prefix("The time is "))?
                    .parse()
                    .ok()
            })
            .ok_or_else(|| format!("game clock missing in {}", self.dir.display()))
    }

    /// A freeze acknowledgement may precede the end of an in-flight tick.
    /// Establish the boundary before counting any explicit scenario ticks.
    pub fn settled_frozen_clock(&mut self) -> Result<u64, String> {
        self.require("tick query", "The game is frozen")?;
        let initial = self.clock()?;
        thread::sleep(Duration::from_millis(100));
        let next = self.clock()?;
        if next == initial {
            return Ok(next);
        }
        if next == initial + 1 {
            thread::sleep(Duration::from_millis(100));
            self.require("tick query", "The game is frozen")?;
            if self.clock()? == next {
                return Ok(next);
            }
        }
        Err(format!(
            "{} clock did not settle after freeze",
            self.dir.display()
        ))
    }

    pub fn verify_clock(&mut self, elapsed: u64) -> Result<(), String> {
        let observed = self.clock()?;
        if self.origin + elapsed != observed {
            return Err(format!(
                "{} game clock: expected {} ({}+{elapsed}), observed {observed}",
                self.dir.display(),
                self.origin + elapsed,
                self.origin
            ));
        }
        Ok(())
    }

    pub fn begin_step(&mut self, count: u32) -> Result<(), String> {
        self.require(
            &format!("tick step {count}"),
            &format!("Stepping {count} tick(s)"),
        )
    }

    pub fn finish_step(&mut self, elapsed: u64, count: u32) -> Result<(), String> {
        let expected = self.origin + elapsed;
        let deadline =
            Instant::now() + Duration::from_millis(u64::from(count) * 125) + COMMAND_TIMEOUT;
        loop {
            self.require("tick query", "The game is frozen")?;
            let observed = self.clock()?;
            match observed.cmp(&expected) {
                std::cmp::Ordering::Equal => return Ok(()),
                std::cmp::Ordering::Greater => {
                    return Err(format!(
                        "{} stepped beyond {expected} to {observed}",
                        self.dir.display()
                    ));
                }
                std::cmp::Ordering::Less if Instant::now() >= deadline => {
                    return Err(format!(
                        "{} stopped advancing at {observed}, expected {expected}",
                        self.dir.display()
                    ));
                }
                std::cmp::Ordering::Less => thread::sleep(POLL),
            }
        }
    }

    pub fn flush(&mut self) -> Result<(), String> {
        self.process.send("save-all flush")?;
        let raw = wait_for_save_confirmation(
            &self.process.events,
            &self.process.log,
            &self.dir,
            BOOT_TIMEOUT,
            self.vanilla,
            self.legacy_console,
        )?;
        self.history.extend(raw);
        Ok(())
    }

    pub fn request_stop(&mut self) -> Result<(), String> {
        self.process.send("stop")
    }

    pub fn finish_stop(&mut self) -> Result<(), String> {
        self.process.finish()?;
        let log = fs::read_to_string(&self.process.log).map_err(|e| e.to_string())?;
        if log.lines().any(|line| {
            line.contains("Failed to save")
                || line.contains("Failed to flush")
                || line.contains("Failed to write chunk")
                || line.contains("Failed to write region")
        }) {
            return Err(format!(
                "save or flush failed in {}",
                self.process.log.display()
            ));
        }
        Ok(())
    }

    pub const fn is_vanilla(&self) -> bool {
        self.vanilla
    }
}

fn consume_startup(
    history: &[String],
    startup_end: usize,
    cursor: &mut usize,
    regex: &regex::Regex,
) -> Option<String> {
    let startup = history.get(..startup_end)?;
    let result = startup
        .iter()
        .enumerate()
        .skip(*cursor)
        .find(|(_, line)| regex.is_match(line))
        .map(|(index, line)| (index, line.clone()));
    *cursor = result
        .as_ref()
        .map_or(startup.len(), |(index, _)| index + 1);
    result.map(|(_, line)| line)
}

// 26.1 uses modern command names but still prints command replies directly
// through MinecraftServer, without the newer "System chat: " prefix.
fn state_remaining(deadline: Instant) -> Result<Duration, String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err("paid state observation deadline exceeded".into());
    }
    Ok(remaining)
}

fn positive_state_count(line: &str, prefix: &str) -> bool {
    line.strip_prefix(prefix).is_some_and(|value| {
        value
            .parse::<i32>()
            .is_ok_and(|n| n > 0 && n.to_string() == value)
    })
}

fn state_condition_reply(output: &[String], feedback: StateFeedback) -> Result<bool, String> {
    // A failed earlier condition forks to no recipients, so the unique
    // completed console fence may carry zero normal response lines.
    match output {
        [] => Ok(false),
        [line] => match feedback {
            StateFeedback::Boolean | StateFeedback::NoEntityCount if line == "Test passed" => {
                Ok(true)
            }
            StateFeedback::Boolean | StateFeedback::EntityCount if line == "Test failed" => {
                Ok(false)
            }
            StateFeedback::EntityCount if positive_state_count(line, "Test passed. Count: ") => {
                Ok(true)
            }
            StateFeedback::NoEntityCount if positive_state_count(line, "Test failed. Count: ") => {
                Ok(false)
            }
            _ => Err(format!("unexpected paid state response: {output:?}")),
        },
        _ => Err(format!("ambiguous paid state response: {output:?}")),
    }
}

fn state_raw_clock_matches(output: &[String], age: u64) -> bool {
    matches!(output, [line] if line == &format!("The game time is {age} tick(s)"))
}

fn console_remaining(deadline: Instant) -> Result<Duration, String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err("queued console observation deadline exceeded".into());
    }
    Ok(remaining)
}

fn scoped_console_line(
    history: &[String],
    start: usize,
    mut accepts: impl FnMut(&str) -> bool,
) -> Option<(usize, String)> {
    history
        .iter()
        .enumerate()
        .skip(start)
        .find(|(_, line)| accepts(line))
        .map(|(index, line)| (index, line.clone()))
}

fn matches_goal_info(line: &str, prefix: &str, regex: &regex::Regex) -> bool {
    stock_info_payload(line).is_some_and(|payload| payload.starts_with(prefix))
        && regex.is_match(line)
}

fn capture_console_line(
    events: &Receiver<String>,
    log: &Path,
    label: &str,
    deadline: Instant,
    mut accepts: impl FnMut(&str) -> bool,
) -> Result<(Vec<String>, String), String> {
    let mut found = None;
    let remaining = console_remaining(deadline)?;
    let raw = until_log(events, log, label, remaining, |line| {
        // A continuously populated event channel must not extend the explicit
        // wait. Stop even if an apparently matching line arrives after expiry.
        if Instant::now() >= deadline {
            true
        } else if accepts(line) {
            found = Some(line.to_owned());
            true
        } else {
            false
        }
    })?;
    Ok((
        raw,
        found.ok_or("queued console observation deadline exceeded")?,
    ))
}

fn wait_for_save_confirmation(
    events: &Receiver<String>,
    log: &Path,
    directory: &Path,
    timeout: Duration,
    vanilla: bool,
    legacy_console: bool,
) -> Result<Vec<String>, String> {
    let mut saved = false;
    let raw = until_log(events, log, "save-all flush", timeout, |line| {
        let Some(text) = feedback(line, vanilla, legacy_console) else {
            return false;
        };
        saved = text == "Saved the game";
        saved || text == "Saving failed"
    })?;
    if !saved || raw.iter().any(|line| line.contains("Failed to save")) {
        return Err(format!("save failed in {}", directory.display()));
    }
    Ok(raw)
}

fn uses_legacy_console(version: &str) -> bool {
    version.starts_with("1.") || version == "26.1" || version.starts_with("26.1.")
}

fn feedback(line: &str, vanilla: bool, legacy_console: bool) -> Option<&str> {
    if vanilla {
        let (prefix, text) = line.split_once("]: ")?;
        if let Some(reply) = text.strip_prefix("System chat: ") {
            return Some(reply);
        }
        if legacy_console {
            let server = prefix.ends_with("[Server thread/INFO")
                || (prefix.contains("[Server thread/INFO] ")
                    && prefix.ends_with("[minecraft/MinecraftServer"));
            server.then_some(text)
        } else {
            None
        }
    } else if line.as_bytes().get(2) == Some(&b':')
        || line.starts_with('[') && line.contains(" INFO ")
    {
        None
    } else {
        Some(line.trim())
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CompletedClockResponse {
    Pending,
    Ready(u64),
}

fn completed_clock_response(line: &str, receipt: i32) -> Option<CompletedClockResponse> {
    let value = line.strip_prefix(format!("Completed overworld game time {receipt}: ").as_str())?;
    if value == "pending" {
        return Some(CompletedClockResponse::Pending);
    }
    let age = value.strip_suffix(" tick(s)")?;
    let parsed = age.parse::<u64>().ok()?;
    (parsed.to_string() == age).then_some(CompletedClockResponse::Ready(parsed))
}

fn selected_hotbar_response(output: &[String], username: &str) -> Option<u8> {
    let [line] = output else {
        return None;
    };
    let prefix = format!("{username} has the following entity data: ");
    let [digit] = line.strip_prefix(prefix.as_str())?.as_bytes() else {
        return None;
    };
    (b'0'..=b'8').contains(digit).then(|| *digit - b'0')
}

fn hide_owned_slot_feedback(
    history: &mut Vec<String>,
    start: usize,
    receipt: &str,
    vanilla: bool,
    legacy_console: bool,
) {
    let tail = history.split_off(start);
    history.extend(
        tail.into_iter()
            .filter(|line| feedback(line, vanilla, legacy_console) != Some(receipt)),
    );
}

#[cfg(windows)]
fn check_client_player_save(server: &Path) -> Result<(), String> {
    use std::{
        os::windows::ffi::OsStrExt as _,
        path::{Component, Prefix},
    };

    // Pumpkin passes a path relative to the server's working directory to MoveFileExW.
    // That path is subject to MAX_PATH even when the harness can use extended paths.
    const MAX_PATH_UNITS: usize = 259; // The terminating NUL takes the last unit.
    let destination = server.join("world\\players\\data\\00000000-0000-0000-0000-000000000000.dat");
    let prefix_units = match destination.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(_) => 4,
            Prefix::VerbatimUNC(_, _) => 6,
            _ => 0,
        },
        _ => 0,
    };
    let units = destination.as_os_str().encode_wide().count() - prefix_units;
    if units > MAX_PATH_UNITS {
        return Err(format!(
            "Windows player-save path is too long ({units} UTF-16 units, limit {MAX_PATH_UNITS}): {}. Use a shorter --run-root.",
            destination.display()
        ));
    }
    Ok(())
}

fn configure(
    scenario: &Scenario,
    dir: &Path,
    port: u16,
    vanilla: bool,
    persist_player_data: bool,
    compression: bool,
) -> Result<(), String> {
    let get = |key: &str, fallback: &'static str| {
        scenario
            .properties
            .get(key)
            .map_or(fallback, String::as_str)
    };
    let seed = scenario.seed;
    let difficulty = get("difficulty", "normal");
    let gamemode = get("gamemode", "survival");
    let hardcore = get("hardcore", "false");
    let view = get("view-distance", "3");
    let simulation = get("simulation-distance", "3");
    let protection = get("spawn-protection", "0");
    let players = get("max-players", "20");
    let persist_player_data = get(
        "save-player-data",
        if persist_player_data { "true" } else { "false" },
    );
    let files = if vanilla {
        vec![
            ("eula.txt", "eula=true\n".into()),
            (
                "server.properties",
                format!(
                    "\
server-ip=127.0.0.1\nserver-port={port}\nlevel-name=world\nlevel-seed={seed}\n\
difficulty={difficulty}\ngamemode={gamemode}\nhardcore={hardcore}\nview-distance={view}\n\
simulation-distance={simulation}\nspawn-protection={protection}\nmax-players={players}\n\
online-mode=false\nnetwork-compression-threshold=-1\npause-when-empty-seconds=-1\n\
white-list=false\nenforce-whitelist=false\nenable-rcon=false\nenable-query=false\n"
                ),
            ),
        ]
    } else {
        let difficulty = upper_first(difficulty);
        let gamemode = upper_first(gamemode);
        vec![(
            "pumpkin.toml",
            format!(
                "\
seed = \"{seed}\"\ndefault_difficulty = \"{difficulty}\"\ndefault_gamemode = \"{gamemode}\"\n\
hardcore = {hardcore}\nspawn_protection = {protection}\nwhite_list = false\nenforce_whitelist = false\n[logging]\ncolor = false\n\
[world]\nautosave_ticks = 0\n[world.chunk]\ntype = \"anvil\"\n\
[networking.java]\naddress = \"127.0.0.1:{port}\"\nonline_mode = false\nencryption = false\n\
view_distance = {view}\nsimulation_distance = {simulation}\nmax_players = {players}\n\
[networking.java.compression]\nenabled = {compression}\n[networking.bedrock]\nenabled = false\n\
[telemetry]\nenabled = false\n\
[player_data]\nsave_player_data = {persist_player_data}\n"
            ),
        )]
    };
    for (name, content) in files {
        fs::write(dir.join(name), content)
            .map_err(|e| format!("writing {name} in {}: {e}", dir.display()))?;
    }
    Ok(())
}

fn upper_first(text: &str) -> String {
    let mut value = text.to_owned();
    if let Some(first) = value.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    value
}

#[cfg(test)]
mod tests {
    use super::{
        CompletedClockResponse, StateFeedback, capture_console_line, completed_clock_response,
        consume_startup, feedback, hide_owned_slot_feedback, matches_goal_info,
        scoped_console_line, selected_hotbar_response, state_condition_reply,
        state_raw_clock_matches, state_remaining, stock_info_payload, until_log, until_log_before,
        uses_legacy_console, wait_for_save_confirmation, wait_for_server_ready,
    };
    use std::{
        path::Path,
        sync::mpsc,
        time::{Duration, Instant},
    };

    #[test]
    fn paid_state_reply_is_exact_typed_and_fails_closed_on_ambiguous_or_invalid_output()
    -> Result<(), String> {
        use StateFeedback::{Boolean, EntityCount, NoEntityCount};
        let response = |line: &str, kind| state_condition_reply(&[line.to_owned()], kind);
        assert!(!state_condition_reply(&[], Boolean)?);
        assert!(response("Test passed", Boolean)?);
        assert!(!response("Test failed", Boolean)?);
        // Actual Blaze/Chain single-entity predicate wording.
        assert!(response("Test passed. Count: 1", EntityCount)?);
        assert!(!response("Test failed", EntityCount)?);
        assert!(response("Test passed", NoEntityCount)?);
        assert!(!response("Test failed. Count: 1", NoEntityCount)?);
        for (line, kind) in [
            ("Test passed. Count: 1", Boolean),
            ("Test passed", EntityCount),
            ("Test passed. Count: 0", EntityCount),
            ("Test passed. Count: 01", EntityCount),
            ("Test failed. Count: -1", NoEntityCount),
            ("Test passed.", NoEntityCount),
            ("No entity was found", NoEntityCount),
            ("That position is not loaded", Boolean),
            ("Incorrect argument for command", Boolean),
            ("Test passed\nTest failed", Boolean),
        ] {
            assert!(response(line, kind).is_err(), "{line}");
        }
        assert!(
            state_condition_reply(&["Test passed".into(), "Test failed".into()], Boolean).is_err()
        );
        assert!(state_raw_clock_matches(
            &["The game time is 1191 tick(s)".into()],
            1191
        ));
        assert!(!state_raw_clock_matches(
            &["The game time is 1190 tick(s)".into()],
            1191
        ));
        assert!(!state_raw_clock_matches(
            &[
                "The game time is 1191 tick(s)".into(),
                "The game time is 1190 tick(s)".into()
            ],
            1191
        ));
        assert!(state_remaining(Instant::now()).is_err());
        Ok(())
    }

    #[test]
    fn paid_state_absolute_deadline_refuses_buffered_events_after_expiry() -> Result<(), String> {
        let (send, events) = mpsc::channel();
        for line in ["unrelated first", "unrelated second", "matching late"] {
            send.send(line.to_owned())
                .map_err(|error| error.to_string())?;
        }
        let deadline = Instant::now() + Duration::from_millis(250);
        let mut observed_first = false;
        let result = until_log_before(
            &events,
            Path::new("console.log"),
            "paid state",
            deadline,
            |line| {
                assert_eq!(line, "unrelated first");
                observed_first = true;
                std::thread::sleep(
                    deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(2),
                );
                false
            },
        );
        assert!(result.is_err());
        // The current reply was already buffered; zero-time receive must
        // never keep draining it (nor any continuous unrelated input).
        let next = events.try_recv().map_err(|error| error.to_string())?;
        if observed_first || next != "unrelated first" {
            assert_eq!(next, "unrelated second");
        } else {
            // A heavily descheduled test may expire before the first read.
            assert_eq!(
                events.try_recv().map_err(|error| error.to_string())?,
                "unrelated second"
            );
        }
        assert!(
            until_log_before(
                &events,
                Path::new("console.log"),
                "expired paid state",
                Instant::now(),
                |line| line == "matching late"
            )
            .is_err()
        );
        assert_eq!(
            events.try_recv().map_err(|error| error.to_string())?,
            "matching late"
        );
        Ok(())
    }

    #[test]
    fn paid_state_observation_uses_fresh_fence_and_never_accepts_stale_positive()
    -> Result<(), String> {
        let (send, events) = mpsc::channel();
        let stale = "Test passed";
        let fence1 = "Found no elements matching harness_fence_1";
        let fence2 = "Found no elements matching harness_fence_2";
        let fence3 = "Found no elements matching harness_fence_3";
        for line in [stale, fence1, fence2, "Test passed", fence3] {
            send.send(line.to_owned())
                .map_err(|error| error.to_string())?;
        }
        drop(send);
        let read = |end: &str| {
            until_log(
                &events,
                Path::new("console.log"),
                "paid state fence",
                Duration::from_secs(1),
                |line| line == end,
            )
        };
        let previous = read(fence1)?;
        assert!(state_condition_reply(
            &previous,
            StateFeedback::NoEntityCount
        )?);
        let missing = read(fence2)?;
        assert!(!state_condition_reply(
            &missing,
            StateFeedback::NoEntityCount
        )?);
        let current = read(fence3)?;
        assert!(state_condition_reply(
            &current,
            StateFeedback::NoEntityCount
        )?);
        assert!(read("Found no elements matching harness_fence_4").is_err());
        Ok(())
    }

    #[test]
    fn queued_console_fence_and_observer_refuse_stale_or_wrong_kind_info() -> Result<(), String> {
        let marker = "goals moddedmc_harness:console_fence_610 no loaded mobs";
        let sentinel = format!("00:50:52  INFO {marker}");
        // Near/far are the exact late current Stock Fall logger replies.
        // Stale and wrong-kind controls are synthetic one-field variants.
        let stale = "00:50:51  INFO goals alexscaves:grottoceratops id=234 at=1071,150,1033 last=0,0,0 wanted=false running=[] grounded=false navigating=false destination=none";
        let near = "00:50:52  INFO goals alexscaves:grottoceratops id=235 at=1071,150,1033 last=0,0,0 wanted=false running=[] grounded=false navigating=false destination=none";
        let far = "00:50:52  INFO goals alexscaves:grottoceratops id=237 at=1115,150,1033 last=0,0,0 wanted=false running=[] grounded=false navigating=false destination=none";
        let wrong = "00:50:52  INFO goals alexscaves:vallumraptor id=235 at=1071,150,1033 last=0,0,0 wanted=false running=[] grounded=false navigating=false destination=none";
        let regex = regex::Regex::new(r"goals alexscaves:grottoceratops id=\d+ at=(?:106[89]|107[0-4]),150,(?:102[89]|103[0-6]) last=-?[0-9.eE+]+,-?[0-9.eE+]+,-?[0-9.eE+]+ wanted=(?:true|false) running=\[(?:(?:find_water|swim|random_swimming|wander|follow_parent|breed|tempt|panic|baby_panic|look_at|look_around|custom:3754181481852685236)(?:,(?:find_water|swim|random_swimming|wander|follow_parent|breed|tempt|panic|baby_panic|look_at|look_around|custom:3754181481852685236))*)?\] grounded=(?:true|false) navigating=(?:true|false) destination=(?:none|-?\d+,-?\d+,-?\d+)$")
            .map_err(|error| error.to_string())?;
        let prefix = "goals alexscaves:grottoceratops ";
        let accepts = |line: &str| matches_goal_info(line, prefix, &regex);
        let mut history = vec![stale.to_owned(), "The game time is 16 tick(s)".into()];
        let start = history.len();
        assert!(scoped_console_line(&history, start, accepts).is_none());
        history.extend([far.to_owned(), near.to_owned()]);
        assert_eq!(
            scoped_console_line(&history, start, accepts),
            Some((start + 1, near.into()))
        );
        assert!(!accepts(wrong));
        let permissive = regex::Regex::new("id=23[0-9]").map_err(|error| error.to_string())?;
        assert!(permissive.is_match(wrong));
        assert!(!matches_goal_info(wrong, prefix, &permissive));
        assert!(!accepts(&near.replace("  INFO ", " ERROR ")));
        assert!(!accepts(&near.replace("00:50:52", "99:50:52")));
        let (send, events) = mpsc::channel();
        for line in [stale, sentinel.as_str(), wrong, far, near] {
            send.send(line.to_owned())
                .map_err(|error| error.to_string())?;
        }
        drop(send);
        let (older, observed) = capture_console_line(
            &events,
            Path::new("console.log"),
            "queued fence",
            Instant::now() + Duration::from_secs(1),
            |line| stock_info_payload(line) == Some(marker),
        )?;
        assert_eq!(older, vec![stale.to_owned()]);
        assert_eq!(observed, sentinel);
        let (skipped, observed) = capture_console_line(
            &events,
            Path::new("console.log"),
            "queued goals",
            Instant::now() + Duration::from_secs(1),
            accepts,
        )?;
        assert_eq!(skipped, vec![wrong.to_owned(), far.to_owned()]);
        assert_eq!(observed, near);
        let (send, events) = mpsc::channel();
        send.send(stale.to_owned())
            .map_err(|error| error.to_string())?;
        send.send(sentinel).map_err(|error| error.to_string())?;
        drop(send);
        capture_console_line(
            &events,
            Path::new("console.log"),
            "queued fence",
            Instant::now() + Duration::from_secs(1),
            |line| stock_info_payload(line) == Some(marker),
        )?;
        assert!(
            capture_console_line(
                &events,
                Path::new("console.log"),
                "queued goals",
                Instant::now() + Duration::from_secs(1),
                accepts
            )
            .is_err()
        );
        let (send, events) = mpsc::channel();
        send.send(near.to_owned())
            .map_err(|error| error.to_string())?;
        assert!(
            capture_console_line(
                &events,
                Path::new("console.log"),
                "expired queued goals",
                Instant::now(),
                accepts
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn owned_save_checkpoint_requires_exact_success_and_no_save_failure() -> Result<(), String> {
        let receive = |lines: &[&str], vanilla, legacy| {
            let (send, events) = mpsc::channel();
            for line in lines {
                send.send((*line).into())
                    .map_err(|error| error.to_string())?;
            }
            drop(send);
            wait_for_save_confirmation(
                &events,
                Path::new("console.log"),
                Path::new("server"),
                Duration::ZERO,
                vanilla,
                legacy,
            )
        };
        assert_eq!(
            receive(&["Saving the game", "Saved the game"], false, false)?,
            vec!["Saving the game".to_owned()]
        );
        for invalid in [
            vec!["Saving failed"],
            vec!["Failed to save chunk", "Saved the game"],
            vec!["20:26:25  INFO Saved the game"],
            vec!["Saved the game with warnings"],
            vec![],
        ] {
            assert!(receive(&invalid, false, false).is_err(), "{invalid:?}");
        }
        assert!(
            receive(
                &["[17:23:59] [Server thread/INFO]: Saved the game"],
                true,
                true
            )
            .is_ok()
        );
        Ok(())
    }

    #[test]
    fn completed_clock_reply_checks_exact_request_and_age() {
        let pending = "Completed overworld game time 12: pending";
        let ready = "Completed overworld game time 12: 123 tick(s)";
        assert_eq!(
            completed_clock_response(pending, 12),
            Some(CompletedClockResponse::Pending)
        );
        assert_eq!(
            completed_clock_response(ready, 12),
            Some(CompletedClockResponse::Ready(123))
        );
        assert_eq!(completed_clock_response(ready, 11), None);
        for invalid in [
            "Completed overworld game time 12: 0123 tick(s)",
            "Completed overworld game time 12: +123 tick(s)",
            "Completed overworld game time 12: -1 tick(s)",
            "Completed overworld game time 12: 123",
            "Completed overworld game time 12: pending now",
            "The game time is 123 tick(s)",
        ] {
            assert_eq!(completed_clock_response(invalid, 12), None);
        }
    }

    #[test]
    fn completed_clock_ignores_older_request_on_the_same_stream() -> Result<(), String> {
        let (send, events) = mpsc::channel();
        let old = "Completed overworld game time 11: 123 tick(s)";
        let current = "Completed overworld game time 12: pending";
        for line in [old, current] {
            send.send(line.to_owned())
                .map_err(|error| error.to_string())?;
        }
        let mut observed = None;
        let prior = until_log(
            &events,
            Path::new("stock"),
            "completed-clock",
            Duration::from_secs(1),
            |line| {
                let Some(reply) = completed_clock_response(line, 12) else {
                    return false;
                };
                observed = Some(reply);
                true
            },
        )?;
        assert_eq!(prior, [old]);
        assert_eq!(observed, Some(CompletedClockResponse::Pending));
        Ok(())
    }

    #[test]
    fn selected_hotbar_uses_single_exact_current_fenced_receipt() -> Result<(), String> {
        let (send, events) = mpsc::channel();
        let stale = "TestClient has the following entity data: 1";
        let current = "TestClient has the following entity data: 0";
        let end_old = "Found no elements matching harness_fence_1";
        let end_current = "Found no elements matching harness_fence_2";
        for line in [stale, end_old, current, end_current] {
            send.send(line.to_owned())
                .map_err(|error| error.to_string())?;
        }
        let old = until_log(
            &events,
            Path::new("stock"),
            "old",
            Duration::from_secs(1),
            |line| line == end_old,
        )?;
        let fresh = until_log(
            &events,
            Path::new("stock"),
            "current",
            Duration::from_secs(1),
            |line| line == end_current,
        )?;
        assert_eq!(selected_hotbar_response(&old, "TestClient"), Some(1));
        assert_eq!(selected_hotbar_response(&fresh, "TestClient"), Some(0));
        let eight = ["TestClient has the following entity data: 8".to_owned()];
        assert_eq!(selected_hotbar_response(&eight, "TestClient"), Some(8));
        for invalid in [
            Vec::new(),
            vec![current.to_owned(), stale.to_owned()],
            vec![current.to_owned(), current.to_owned()],
            vec!["Other has the following entity data: 0".to_owned()],
            vec!["TestClient has the following entity data: 0b".to_owned()],
            vec!["TestClient has the following entity data: 00".to_owned()],
            vec!["TestClient has the following entity data: 9".to_owned()],
            vec!["TestClient has the following entity data: -1".to_owned()],
            vec!["TestClient has the following entity data: /".to_owned()],
            vec!["TestClient has the following entity data: ".to_owned()],
            vec!["No entity was found".to_owned()],
        ] {
            assert_eq!(selected_hotbar_response(&invalid, "TestClient"), None);
        }
        let mut history = vec![current.to_owned(), "prior authored line".to_owned()];
        let start = history.len();
        history.extend([current.to_owned(), "20:10:00 WARN other event".to_owned()]);
        hide_owned_slot_feedback(&mut history, start, current, false, false);
        assert_eq!(
            history,
            [current, "prior authored line", "20:10:00 WARN other event"]
        );
        Ok(())
    }

    #[test]
    fn startup_receipts_are_pre_ready_current_boot_and_consumed_once() -> Result<(), String> {
        let loaded =
            "18:30:11 INFO moddedmc: loaded refinedstorage 0.1.0 from mods/refinedstorage.mmc";
        let regex = regex::Regex::new(
            r"\bmoddedmc: loaded refinedstorage 0\.1\.0 from mods/refinedstorage\.mmc$",
        )
        .map_err(|error| error.to_string())?;
        let collect = |lines: &[&str]| {
            let (send, events) = mpsc::channel();
            for line in lines {
                assert!(send.send((*line).into()).is_ok());
            }
            drop(send);
            wait_for_server_ready(
                &events,
                Path::new("console.log"),
                Duration::ZERO,
                false,
                false,
            )
        };
        let mut history = collect(&[loaded, "Started server; took 1s"])?;
        let startup_end = history.len();
        history.push("gamerule was prepared".into());
        history.push(loaded.into());
        let mut cursor = 0;
        assert_eq!(
            consume_startup(&history, startup_end, &mut cursor, &regex).as_deref(),
            Some(loaded)
        );
        assert_eq!(cursor, startup_end);
        assert!(consume_startup(&history, startup_end, &mut cursor, &regex).is_none());

        // A fresh process that did not load the mod cannot reuse the prior receipt
        // or a matching line appended after the ready boundary.
        let mut restarted = collect(&["other startup", "Started server; took 1s"])?;
        let restarted_end = restarted.len();
        restarted.push(loaded.into());
        let mut restarted_cursor = 0;
        assert!(
            consume_startup(&restarted, restarted_end, &mut restarted_cursor, &regex).is_none()
        );
        assert_eq!(restarted_cursor, restarted_end);
        let fresh = collect(&[loaded, "Started server; took 1s"])?;
        let mut fresh_cursor = 0;
        assert_eq!(
            consume_startup(&fresh, fresh.len(), &mut fresh_cursor, &regex).as_deref(),
            Some(loaded)
        );
        Ok(())
    }

    #[test]
    fn world_open_hint_requires_windows_client_failure() -> Result<(), &'static str> {
        let world_open = concat!(
            "07:42:03 ERROR Could not open world content: ",
            "The system cannot find the path specified. (os error 3)"
        );
        let run = |lines: &[&str], vanilla, windows_client| {
            let (send, events) = mpsc::channel();
            for line in lines {
                assert!(send.send((*line).into()).is_ok());
            }
            drop(send);
            wait_for_server_ready(
                &events,
                Path::new("console.log"),
                Duration::ZERO,
                vanilla,
                windows_client,
            )
        };
        let failure = |lines: &[&str], vanilla, windows_client| {
            run(lines, vanilla, windows_client)
                .err()
                .ok_or("server unexpectedly became ready")
        };
        let generic = failure(&["registering content"], false, true)?;
        assert!(generic.starts_with("waiting for server ready in console.log:"));
        let diagnostic = failure(&["registering content", world_open], false, true)?;
        assert!(diagnostic.starts_with(&generic));
        assert!(diagnostic.ends_with("retry with a shorter isolated --run-root."));
        assert_eq!(failure(&[world_open], false, false)?, generic);
        assert_eq!(failure(&[world_open], true, true)?, generic);
        assert_eq!(
            failure(&["ERROR opening another file (os error 3)"], false, true)?,
            generic
        );
        assert_eq!(
            failure(
                &["ERROR Could not open world content: denied (os error 5)"],
                false,
                true,
            )?,
            generic
        );
        assert!(run(&[world_open, "Started server; took 1s"], false, true).is_ok());
        Ok(())
    }

    #[test]
    fn deep_client_run_has_world_open_hint() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let scenario = root.path().join("scenario.txt");
        std::fs::write(&scenario, "# synthetic startup diagnostic\n")?;
        let path_length = |path: &Path| path.to_string_lossy().chars().count();
        let mut target = root.path().join("nested-checkout");
        while path_length(&target) < 120 {
            target.push("owned-worktree");
        }
        let artifacts = moddedmc_harness::client_run::RunArtifacts::new(
            &scenario,
            &target,
            &root.path().join("client-cache"),
        )?;
        let server = artifacts.directory.join("server");
        let world = server.join("world");
        std::fs::create_dir(&server)?;
        std::fs::create_dir(&world)?;
        // The reported original world directory was 215 characters. Exercise
        // the real generated paths, but do not start a game or load any save.
        assert!(world.starts_with(root.path()));
        assert!(path_length(&world) >= 215);
        let log = server.join("console.log");
        let failure = concat!(
            "registering content\n",
            "07:42:03 ERROR Could not open world content: ",
            "The system cannot find the path specified. (os error 3)\n"
        );
        let receive = |windows_client| {
            let text = std::fs::read_to_string(&log).map_err(|error| error.to_string())?;
            let (send, events) = mpsc::channel();
            for line in text.lines() {
                send.send(line.to_owned())
                    .map_err(|error| error.to_string())?;
            }
            drop(send);
            wait_for_server_ready(&events, &log, Duration::ZERO, false, windows_client)
        };

        std::fs::write(&log, failure)?;
        let diagnostic = receive(true).err().ok_or("unexpected readiness")?;
        let prefix = format!("waiting for server ready in {}:", log.display());
        assert!(diagnostic.starts_with(&prefix));
        assert!(diagnostic.ends_with("retry with a shorter isolated --run-root."));
        let ordinary = receive(false).err().ok_or("unexpected readiness")?;
        assert!(ordinary.starts_with(&prefix));
        assert!(!ordinary.contains("--run-root"));

        std::fs::write(&log, format!("{failure}Started server; took 1s\n"))?;
        let history = receive(true)?;
        let expected = failure.lines().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(history, expected);
        Ok(())
    }

    #[test]
    fn neoforge_26_1_fence_comes_from_the_server_logger() {
        let reply = "[17:23:59] [Server thread/INFO] [minecraft/MinecraftServer]: Found no elements matching harness_fence_1";
        for version in ["1.21.1", "26.1", "26.1.2"] {
            let legacy = uses_legacy_console(version);
            assert_eq!(
                feedback(reply, true, legacy),
                Some("Found no elements matching harness_fence_1")
            );
            assert_eq!(
                feedback(
                    &reply.replace("minecraft/MinecraftServer", "mod/Other"),
                    true,
                    legacy
                ),
                None
            );
        }
        for version in ["26.3", "26.10"] {
            let legacy = uses_legacy_console(version);
            assert_eq!(feedback(reply, true, legacy), None);
            assert_eq!(
                feedback(
                    "[Server thread/INFO]: System chat: The game is frozen",
                    true,
                    legacy
                ),
                Some("The game is frozen")
            );
        }
    }
}
