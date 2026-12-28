use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

use glob::Pattern;
use regex::Regex;

use crate::oracle;

mod datapack;

pub type Position = [i32; 3];

#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub min: Position,
    pub max: Position,
}

impl Area {
    pub fn contains(self, pos: Position) -> bool {
        (0..3).all(|i| (self.min[i]..=self.max[i]).contains(&pos[i]))
    }

    pub fn contains_entity(self, pos: [f64; 3]) -> bool {
        (0..3).all(|i| pos[i] >= f64::from(self.min[i]) && pos[i] < f64::from(self.max[i]) + 1.0)
    }

    pub fn chunks(self) -> impl Iterator<Item = (i32, i32)> {
        (self.min[0] >> 4..=self.max[0] >> 4)
            .flat_map(move |x| (self.min[2] >> 4..=self.max[2] >> 4).map(move |z| (x, z)))
    }
}

#[derive(Debug)]
pub enum Action {
    Start,
    Command(String),
    Tick(u32),
    Join(String),
    Bot {
        name: String,
        input: String,
    },
    Snapshot {
        name: String,
        packets: bool,
    },
    Expect(Regex),
    ExpectStartup(Regex),
    RejectLog(LogRejection),
    QueuedGoals {
        command: String,
        kind: String,
        timeout_ms: u64,
    },
    AwaitConsole(Regex),
    SaveCheckpoint,
    CompletedClock,
    Probe(String),
    Client(ClientAction),
    Live(u64),
    Freeze,
    Restart,
    UpdateConfig(Fixture),
    Stop,
}

#[derive(Debug)]
pub struct LogRejection {
    pattern: Regex,
    // Literal, reviewed registration INFO payloads; never a general ignore regex.
    ignored_info: BTreeSet<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LogRejectionOptions {
    pattern: String,
    #[serde(default)]
    ignore_registered_info: Vec<String>,
}

impl LogRejection {
    fn parse(text: &str) -> Result<Self, String> {
        let options = if text.starts_with('{') {
            serde_json::from_str::<LogRejectionOptions>(text).map_err(|error| error.to_string())?
        } else {
            LogRejectionOptions {
                pattern: text.into(),
                ignore_registered_info: Vec::new(),
            }
        };
        if options.pattern.trim().is_empty() || options.ignore_registered_info.len() > 64 {
            return Err(
                "reject-log requires a nonempty pattern and at most 64 exact INFO exclusions"
                    .into(),
            );
        }
        let allowed = Regex::new(r"\Amoddedmc: registered content block [a-z0-9_.-]+:[a-z0-9_./-]+ \([1-9][0-9]{0,5} states\)\z")
            .map_err(|error| error.to_string())?;
        let mut ignored_info = BTreeSet::new();
        for info in options.ignore_registered_info {
            if info.len() > 256 || !allowed.is_match(&info) || !ignored_info.insert(info) {
                return Err(
                    "reject-log INFO exclusions must be unique literal registered block messages"
                        .into(),
                );
            }
        }
        Ok(Self {
            pattern: Regex::new(&options.pattern).map_err(|error| error.to_string())?,
            ignored_info,
        })
    }

    pub(crate) fn rejects(&self, line: &str) -> bool {
        if !self.pattern.is_match(line) {
            return false;
        }
        // The owned stock server sets logging.color=false. Exclude only a
        // complete exact INFO message with the normal HH:MM:SS padded level
        // envelope; different IDs, counts, severities or extra text still fail.
        !stock_info_payload(line).is_some_and(|message| self.ignored_info.contains(message))
    }

    pub(crate) fn pattern(&self) -> &str {
        self.pattern.as_str()
    }
}

/// Exact owned, plaintext native console INFO envelope shared by the scoped
/// queued-goals observer and the literal registered-block false-positive guard.
pub fn stock_info_payload(line: &str) -> Option<&str> {
    let time = line.as_bytes().get(..8)?;
    if time[2] != b':'
        || time[5] != b':'
        || ![0, 1, 3, 4, 6, 7].iter().all(|&i| time[i].is_ascii_digit())
    {
        return None;
    }
    let pair = |i: usize| (time[i] - b'0') * 10 + time[i + 1] - b'0';
    if pair(0) > 23 || pair(3) > 59 || pair(6) > 59 {
        return None;
    }
    line.get(8..)?.strip_prefix("  INFO ")
}

#[derive(Debug)]
pub struct ClientAction {
    pub command: String,
    pub args: serde_json::Value,
    pub timeout_ms: u64,
    pub server_ticks: u32,
}

#[derive(Debug)]
pub struct Step {
    pub line: usize,
    pub action: Action,
}

pub struct Allow {
    pub pattern: Pattern,
    pub reason: String,
    pub line: usize,
}

/// A test fixture copied into an isolated game directory.
#[derive(Debug)]
pub struct Fixture {
    /// Relative to the scenario file until the runner resolves it.
    pub source: PathBuf,
    pub root: &'static str,
    /// Relative to the fixture's world or config directory.
    pub dest: PathBuf,
}

const MAX_FIXTURES: usize = 16;

pub struct Scenario {
    pub seed: i64,
    pub one_tunnel_pack: bool,
    pub area: Area,
    pub properties: BTreeMap<String, String>,
    pub ids: BTreeMap<String, String>,
    pub server_fixtures: Vec<Fixture>,
    pub client_fixtures: Vec<Fixture>,
    datapack_fixtures: Vec<datapack::DatapackFixture>,
    pub steps: Vec<Step>,
    pub allows: Vec<Allow>,
}

#[derive(Default)]
struct Parser {
    client_mode: bool,
    one_tunnel_pack: bool,
    seed: Option<i64>,
    area: Option<Area>,
    properties: BTreeMap<String, String>,
    ids: BTreeMap<String, String>,
    server_fixtures: Vec<Fixture>,
    client_fixtures: Vec<Fixture>,
    datapack_fixtures: Vec<datapack::DatapackFixture>,
    explicit_rules: bool,
    started: bool,
    stopped: bool,
    live: bool,
    bots: BTreeSet<String>,
    snapshots: BTreeSet<String>,
    steps: Vec<Step>,
    allows: Vec<Allow>,
}

pub fn parse(text: &str) -> Result<Scenario, String> {
    parse_mode(text, false)
}

pub fn parse_client(text: &str) -> Result<Scenario, String> {
    parse_mode(text, true)
}

fn parse_mode(text: &str, client_mode: bool) -> Result<Scenario, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut parser = Parser {
        client_mode,
        ..Parser::default()
    };
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let (code, comment) = uncomment(raw);
        if !code.is_empty() {
            parser
                .line(code, comment, line)
                .map_err(|error| format!("line {line}: {error}"))?;
        }
    }
    if !parser.stopped {
        return Err("scenario must end with stop".into());
    }
    if !parser.steps.iter().any(|step| match &step.action {
        Action::Snapshot { .. }
        | Action::Probe(_)
        | Action::Expect(_)
        | Action::ExpectStartup(_)
        | Action::AwaitConsole(_) => true,
        Action::Bot { input, .. } => input.starts_with("expect "),
        Action::Client(action) => action.command.starts_with("assert_"),
        _ => false,
    }) {
        return Err("scenario must contain at least one snapshot, probe, or assertion".into());
    }
    datapack::validate_layout(&parser.datapack_fixtures)?;
    Ok(Scenario {
        seed: parser.seed.unwrap_or(12345),
        area: parser.area.ok_or("scenario requires an area")?,
        properties: parser.properties,
        one_tunnel_pack: parser.one_tunnel_pack,
        ids: parser.ids,
        server_fixtures: parser.server_fixtures,
        client_fixtures: parser.client_fixtures,
        datapack_fixtures: parser.datapack_fixtures,
        steps: parser.steps,
        allows: parser.allows,
    })
}

fn requires_frozen(verb: &str) -> bool {
    matches!(
        verb,
        "live"
            | "tick"
            | "client-step"
            | "restart"
            | "config-update"
            | "stop"
            | "completed-clock"
            | "save-checkpoint"
            | "await-console"
    )
}

impl Parser {
    fn line(&mut self, code: &str, comment: &str, line: usize) -> Result<(), String> {
        if self.stopped {
            return Err("step after stop".into());
        }
        let (verb, rest) = split(code);
        if verb == "allow" {
            if comment.is_empty() || rest.is_empty() {
                return Err("allow needs a field glob and an inline reason".into());
            }
            self.allows.push(Allow {
                pattern: Pattern::new(rest).map_err(|error| error.to_string())?,
                reason: comment.into(),
                line,
            });
            return Ok(());
        }
        if !self.started && verb != "start" {
            return self.setup(verb, rest);
        }
        if self.live && requires_frozen(verb) {
            return Err("freeze the live visual window before this step".into());
        }
        let action = match verb {
            "start" if !self.started && rest.is_empty() => {
                if self.area.is_none() {
                    return Err("define area before start".into());
                }
                self.started = true;
                Action::Start
            }
            "stop" if rest.is_empty() => {
                self.stopped = true;
                Action::Stop
            }
            "cmd" => Action::Command(command(rest)?),
            "probe" => Action::Probe(probe(rest)?),
            "tick" => Action::Tick(
                rest.parse::<u32>()
                    .ok()
                    .filter(|n| (1..=10_000).contains(n))
                    .ok_or("tick requires an integer from 1 to 10000")?,
            ),
            "expect" if !rest.is_empty() => {
                Action::Expect(Regex::new(rest).map_err(|error| error.to_string())?)
            }
            "expect-startup" if self.client_mode && !rest.is_empty() => {
                Action::ExpectStartup(Regex::new(rest).map_err(|error| error.to_string())?)
            }
            "reject-log" if self.client_mode && !rest.is_empty() => {
                Action::RejectLog(LogRejection::parse(rest)?)
            }
            "save-checkpoint" if self.client_mode && rest.is_empty() => Action::SaveCheckpoint,
            "await-console" if self.client_mode => self.await_console(rest)?,
            "completed-clock" if self.client_mode && rest.is_empty() => Action::CompletedClock,
            "snapshot" => self.snapshot(rest)?,
            "bot" => self.bot(rest)?,
            "client" if self.client_mode => Action::Client(client_action(rest, 0)?),
            "live" if self.client_mode => {
                let timeout = rest
                    .parse::<u64>()
                    .ok()
                    .filter(|n| (1..=120_000).contains(n))
                    .ok_or("live requires a timeout of 1 to 120000 milliseconds")?;
                self.live = true;
                Action::Live(timeout)
            }
            "freeze" if self.client_mode && self.live && rest.is_empty() => {
                self.live = false;
                Action::Freeze
            }
            "client-step" if self.client_mode => {
                let (count, action) = split(rest);
                let count = count
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (1..=10_000).contains(n))
                    .ok_or("client-step requires 1 to 10000 server ticks")?;
                Action::Client(client_action(action, count)?)
            }
            "config-update" if self.client_mode => self.config_update(rest)?,
            "restart" if self.client_mode && rest.is_empty() => {
                self.bots.clear();
                Action::Restart
            }
            _ => return Err(format!("invalid step '{code}'")),
        };
        self.steps.push(Step { line, action });
        Ok(())
    }

    fn await_console(&mut self, rest: &str) -> Result<Action, String> {
        let (timeout, pattern) = split(rest);
        let timeout_ms = timeout
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=30000).contains(n))
            .ok_or("await-console requires 1 to 30000 milliseconds")?;
        if pattern.is_empty() {
            return Err("await-console requires a regex".into());
        }
        let regex = Regex::new(pattern).map_err(|error| error.to_string())?;
        let prior = self
            .steps
            .last_mut()
            .ok_or("await-console requires an adjacent queued goals command")?;
        let Action::Command(command) = &prior.action else {
            return Err("await-console requires an adjacent queued goals command".into());
        };
        let kind = queued_goals_kind(command)
            .ok_or("await-console supports only exact read-only moddedmc goals <kind>")?
            .to_owned();
        prior.action = Action::QueuedGoals {
            command: command.clone(),
            kind,
            timeout_ms,
        };
        Ok(Action::AwaitConsole(regex))
    }

    fn snapshot(&mut self, rest: &str) -> Result<Action, String> {
        let (name, suffix) = split(rest);
        if !identifier(name)
            || !matches!(suffix, "" | "packets")
            || !self.snapshots.insert(name.into())
        {
            return Err("snapshot requires a unique name and optional 'packets'".into());
        }
        Ok(Action::Snapshot {
            name: name.into(),
            packets: suffix == "packets",
        })
    }

    fn config_update(&self, args: &str) -> Result<Action, String> {
        let mut update = fixture("config-update", args, "config")?;
        let staged = self
            .server_fixtures
            .iter()
            .find(|file| same_fixture_destination(file, &update))
            .ok_or("config-update requires a destination staged by config-file")?;
        update.dest.clone_from(&staged.dest);
        Ok(Action::UpdateConfig(update))
    }

    fn setup(&mut self, verb: &str, rest: &str) -> Result<(), String> {
        match verb {
            "seed" if self.seed.is_none() => {
                self.seed = Some(
                    rest.parse()
                        .map_err(|_| "seed must be a signed 64-bit integer")?,
                );
            }
            "one-tunnel-pack" if self.client_mode && rest.is_empty() && !self.one_tunnel_pack => {
                self.one_tunnel_pack = true;
            }
            "area" if self.area.is_none() => self.area = Some(parse_area(rest)?),
            "gamerules" if rest == "deterministic" && !self.explicit_rules => {
                self.explicit_rules = true;
            }
            "idmap" => {
                let (subject, reference) = split(rest);
                if !oracle::resource_id(subject) || !oracle::resource_id(reference) {
                    return Err("idmap requires subject and reference resource IDs".into());
                }
                if self.ids.contains_key(subject) || self.ids.values().any(|old| old == reference) {
                    return Err("idmap entries must be one to one".into());
                }
                self.ids.insert(subject.into(), reference.into());
            }
            "datapack-file" if !self.client_mode => {
                datapack::add(&mut self.datapack_fixtures, rest)?;
            }
            "world-file" | "config-file" | "client-config-file" if self.client_mode => {
                let root = if verb == "world-file" {
                    "world"
                } else {
                    "config"
                };
                let file = fixture(verb, rest, root)?;
                if self.server_fixtures.len() + self.client_fixtures.len() == MAX_FIXTURES {
                    return Err(format!(
                        "a scenario may stage at most {MAX_FIXTURES} fixture files"
                    ));
                }
                let files = if verb == "client-config-file" {
                    &mut self.client_fixtures
                } else {
                    &mut self.server_fixtures
                };
                if files
                    .iter()
                    .any(|other| same_fixture_destination(other, &file))
                {
                    return Err(format!(
                        "{verb} has a duplicate destination: {}",
                        file.dest.display()
                    ));
                }
                files.push(file);
            }
            "properties" => {
                let (key, value) = rest
                    .split_once('=')
                    .ok_or("properties requires key=value")?;
                let (key, value) = (key.trim(), value.trim());
                if !valid_property(key, value)
                    || self.properties.insert(key.into(), value.into()).is_some()
                {
                    return Err(format!(
                        "unsupported, invalid, or repeated property '{key}'"
                    ));
                }
            }
            _ => return Err(format!("invalid or repeated setup directive '{verb}'")),
        }
        Ok(())
    }

    fn bot(&mut self, rest: &str) -> Result<Action, String> {
        let (name, input) = split(rest);
        if name == "join" {
            if !identifier(input)
                || input.contains('-')
                || input.len() > 16
                || (self.client_mode && input.eq_ignore_ascii_case("TestClient"))
                || !self.bots.insert(input.to_ascii_lowercase())
            {
                return Err("bot join requires a unique Java name of up to 16 characters".into());
            }
            return Ok(Action::Join(input.into()));
        }
        if !self.bots.contains(&name.to_ascii_lowercase())
            || input.is_empty()
            || split(input).0 == "quit"
        {
            return Err("bot action requires a joined name and an action other than quit".into());
        }
        let (verb, arguments) = split(input);
        if !valid_bot_action(verb, arguments) {
            return Err(format!("invalid arguments for bot action '{verb}'"));
        }
        Ok(Action::Bot {
            name: name.into(),
            input: input.into(),
        })
    }
}

fn client_action(rest: &str, server_ticks: u32) -> Result<ClientAction, String> {
    let (command, rest) = split(rest);
    if command.is_empty()
        || !command.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        || matches!(command, "hello" | "shutdown")
    {
        return Err("invalid or reserved client command".into());
    }
    let mut args = if rest.is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(rest).map_err(|error| format!("invalid client JSON: {error}"))?
    };
    let object = args
        .as_object_mut()
        .ok_or("client arguments must be a JSON object")?;
    if object.contains_key("token") {
        return Err("client authentication is managed by the harness".into());
    }
    // Terrain-ready captures on a cold client routinely take longer than 10 s.
    let default_timeout = if matches!(
        command,
        "join"
            | "reconnect"
            | "wait_resource_pack"
            | "reload_resources"
            | "camera"
            | "wait_chunks"
            | "screenshot"
    ) {
        60_000
    } else {
        10_000
    };
    let timeout_ms = object
        .remove("timeout_ms")
        .map_or(Ok(default_timeout), |value| {
            value
                .as_u64()
                .filter(|n| (1..=300_000).contains(n))
                .ok_or("timeout_ms must be an integer from 1 to 300000")
        })?;
    if command == "join" && !object.is_empty() {
        return Err("join uses the isolated server address supplied by the harness".into());
    }
    if server_ticks != 0
        && matches!(
            command,
            "join" | "reconnect" | "teleport" | "camera" | "assert_result"
        )
    {
        return Err("this harness command cannot use client-step".into());
    }
    Ok(ClientAction {
        command: command.into(),
        args,
        timeout_ms,
        server_ticks,
    })
}

fn valid_bot_action(verb: &str, arguments: &str) -> bool {
    let args = arguments.split_whitespace().collect::<Vec<_>>();
    let block = |coords: &[&str]| coords.iter().all(|word| word.parse::<i32>().is_ok());
    let face = |value| matches!(value, "up" | "down" | "north" | "south" | "east" | "west");
    let hand = |value| matches!(value, "main" | "off");
    let hotbar = |value: &str| value.parse::<u8>().is_ok_and(|slot| slot <= 8);
    match (verb, args.as_slice()) {
        (
            "await-teleport" | "inventory-close" | "release-item" | "particles-clear" | "respawn",
            [],
        )
        | ("physics", ["off" | "manual"])
        | ("fly", ["on" | "off"])
        | ("input", ["none"])
        | ("dig", ["finish" | "abort"]) => true,
        ("input", keys) => {
            !keys.is_empty()
                && keys.iter().all(|key| {
                    matches!(
                        *key,
                        "forward" | "back" | "left" | "right" | "jump" | "sneak" | "sprint"
                    )
                })
        }
        ("physics-tick", [count]) => count.parse::<u16>().is_ok_and(|n| (1..=1200).contains(&n)),
        ("expect", args) => valid_bot_expectation(args),
        ("use" | "place" | "break", xyz @ [_, _, _]) => block(xyz),
        ("use" | "place", [x, y, z, direction]) | ("dig", ["start", x, y, z, direction]) => {
            block(&[x, y, z]) && face(direction)
        }
        ("use" | "place", [x, y, z, direction, which]) => {
            block(&[x, y, z]) && face(direction) && hand(which)
        }
        ("use-item", [which]) => hand(which),
        ("hotbar", [index]) => hotbar(index),
        ("move" | "look-at", position) => coords(position),
        ("look", [yaw, pitch]) => {
            yaw.parse::<f32>().is_ok_and(f32::is_finite)
                && pitch
                    .parse::<f32>()
                    .is_ok_and(|pitch| (-90.0..=90.0).contains(&pitch))
        }
        ("attack", [entity, position @ ..]) => {
            pumpkin_data::entity::EntityType::from_name(entity).is_some() && coords(position)
        }
        ("attack-dragon-part", [part, position @ ..]) => {
            part.parse::<u8>().is_ok_and(|part| (1..=8).contains(&part)) && coords(position)
        }
        ("interact", [entity, x, y, z, which]) => {
            pumpkin_data::entity::EntityType::from_name(entity).is_some()
                && coords(&[x, y, z])
                && hand(which)
        }
        ("inventory-click", [slot, button]) => {
            slot_index(slot)
                && (matches!(
                    *button,
                    "left"
                        | "right"
                        | "shift-left"
                        | "shift-right"
                        | "double"
                        | "drop"
                        | "drop-stack"
                        | "swap-offhand"
                ) || button.strip_prefix("swap-").is_some_and(hotbar))
        }
        _ => false,
    }
}

fn coords(words: &[&str]) -> bool {
    words.len() == 3
        && words
            .iter()
            .all(|word| word.parse::<f64>().is_ok_and(f64::is_finite))
}

fn slot_index(value: &str) -> bool {
    value
        .parse::<i16>()
        .is_ok_and(|slot| (0..4096).contains(&slot))
}

fn valid_bot_expectation(args: &[&str]) -> bool {
    let item = |name, count: &str| {
        pumpkin_data::item::Item::from_registry_key(name).is_some() && count.parse::<u8>().is_ok()
    };
    let within = |x, y, z, radius: &str| {
        coords(&[x, y, z])
            && radius
                .parse::<f64>()
                .is_ok_and(|d| d.is_finite() && d >= 0.0)
    };
    let nearby = |name, x, y, z, radius| {
        pumpkin_data::entity::EntityType::from_name(name).is_some() && within(x, y, z, radius)
    };
    match args {
        [
            "particle",
            id,
            "near",
            x,
            y,
            z,
            "within",
            radius,
            "count",
            count,
            rest @ ..,
        ] => {
            let id = id.parse::<i32>().is_ok_and(|n| n >= 0)
                || pumpkin_data::particle::Particle::from_name(
                    id.strip_prefix("minecraft:").unwrap_or(id),
                )
                .is_some();
            id && within(x, y, z, radius)
                && count.parse::<i32>().is_ok_and(|n| n >= 0)
                && valid_particle_suffix(rest)
        }
        ["inventory-within", seconds, check @ ..] => {
            // Leave headroom within the runner's existing 75-second bot deadline.
            if !seconds.parse::<u64>().is_ok_and(|n| (1..=60).contains(&n)) {
                return false;
            }
            let stack = |name: &str, count: &str| {
                (pumpkin_data::item::Item::from_registry_key(name).is_some()
                    || (!name.starts_with("minecraft:") && oracle::resource_id(name)))
                    && count.parse::<u8>().is_ok()
            };
            match check {
                ["menu", count] => count.parse::<i16>().is_ok_and(|n| (1..=4096).contains(&n)),
                ["slot", slot, name, count] => slot_index(slot) && stack(name, count),
                ["cursor", name, count] => stack(name, count),
                _ => false,
            }
        }
        ["pos" | "vel", x, y, z, "within", tolerance] => within(x, y, z, tolerance),
        ["slot", slot, name, count] => slot_index(slot) && item(name, count),
        ["cursor", name, count] => item(name, count),
        ["riding", vehicle] => {
            *vehicle == "none" || pumpkin_data::entity::EntityType::from_name(vehicle).is_some()
        }
        ["entity", name, "near", x, y, z, "within", radius] => nearby(name, x, y, z, radius),
        [
            "entity",
            name,
            "near",
            x,
            y,
            z,
            "within",
            radius,
            "count",
            count,
        ] => nearby(name, x, y, z, radius) && count.parse::<usize>().is_ok(),
        ["block", x, y, z, state] => {
            let name = state.split_once('[').map_or(*state, |(name, _)| name);
            [x, y, z].iter().all(|word| word.parse::<i32>().is_ok())
                && pumpkin_data::Block::from_name(name).is_some()
        }
        _ => false,
    }
}

fn valid_particle_suffix(args: &[&str]) -> bool {
    let rest = match args {
        ["offset", x, y, z, "speed", a, b, c, "within", d, rest @ ..] => {
            if !coords(&[x, y, z])
                || !coords(&[a, b, c])
                || !d.parse::<f64>().is_ok_and(|n| n.is_finite() && n >= 0.0)
            {
                return false;
            }
            rest
        }
        _ => args,
    };
    match rest {
        [] => true,
        ["packets", n] => n.parse::<usize>().is_ok(),
        _ => false,
    }
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn valid_property(key: &str, value: &str) -> bool {
    match key {
        "difficulty" => matches!(value, "peaceful" | "easy" | "normal" | "hard"),
        "gamemode" => matches!(value, "survival" | "creative" | "adventure" | "spectator"),
        "hardcore" | "save-player-data" => matches!(value, "true" | "false"),
        "view-distance" | "simulation-distance" => {
            value.parse::<u8>().is_ok_and(|v| (3..=32).contains(&v))
        }
        "spawn-protection" => value.parse::<u16>().is_ok_and(|v| v <= 64),
        "max-players" => value.parse::<u16>().is_ok_and(|v| (1..=1024).contains(&v)),
        _ => false,
    }
}

pub fn parse_area(rest: &str) -> Result<Area, String> {
    let coords = rest
        .split_whitespace()
        .map(str::parse::<i32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "area needs six integer coordinates")?;
    let [x0, y0, z0, x1, y1, z1] = coords.as_slice() else {
        return Err("area needs six integer coordinates".into());
    };
    let area = Area {
        min: [*x0, *y0, *z0],
        max: [*x1, *y1, *z1],
    };
    let lengths = (0..3).map(|i| i64::from(area.max[i]) - i64::from(area.min[i]) + 1);
    if !area
        .min
        .into_iter()
        .chain(area.max)
        .all(|x| (-29_999_984..=29_999_984).contains(&x))
        || !(-64..320).contains(y0)
        || !(-64..320).contains(y1)
        || !lengths.clone().all(|n| n > 0)
        || lengths.product::<i64>() > 1_048_576
        || area.chunks().take(257).count() > 256
    {
        return Err("area must be ordered, in the overworld build bounds and at most 1048576 blocks and 256 chunks".into());
    }
    Ok(area)
}

pub fn queued_goals_kind(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace();
    if words.next()? != "moddedmc" || words.next()? != "goals" {
        return None;
    }
    let kind = words.next()?;
    if words.next().is_some() || kind.len() > 256 {
        return None;
    }
    let (namespace, path) = kind.split_once(':')?;
    let valid = |text: &str, slash: bool| {
        !text.is_empty()
            && text.bytes().all(|ch| {
                ch.is_ascii_lowercase()
                    || ch.is_ascii_digit()
                    || b"_.-".contains(&ch)
                    || (slash && ch == b'/')
            })
    };
    (namespace != "moddedmc_harness" && valid(namespace, false) && valid(path, true))
        .then_some(kind)
}

fn command(rest: &str) -> Result<String, String> {
    let text = rest.strip_prefix('/').unwrap_or(rest);
    if text.is_empty() || text.chars().any(char::is_control) {
        return Err("missing or invalid command".into());
    }
    // Token checks also cover execute run and namespaced commands.
    if text.split_whitespace().any(|word| {
        matches!(
            word.trim_start_matches("minecraft:"),
            "tick" | "stop" | "save-off" | "save-on" | "save-all" | "reload"
        ) || word.contains("moddedmc_harness:")
    }) {
        return Err("command cannot change harness tick control, saves or lifecycle".into());
    }
    Ok(text.into())
}

fn probe(rest: &str) -> Result<String, String> {
    let text = command(rest)?;
    let mut words = text.split_whitespace();
    let head = words
        .next()
        .unwrap_or_default()
        .trim_start_matches("minecraft:");
    let read_only = match head {
        "seed" | "list" | "difficulty" => words.next().is_none(),
        "data" => words.next() == Some("get"),
        "time" => words.next() == Some("query"),
        "gamerule" => words.count() == 1,
        "scoreboard" => words.next() == Some("players") && words.next() == Some("get"),
        "execute" => {
            let mut condition = words.next();
            if condition == Some("positioned") {
                let coordinates = words
                    .by_ref()
                    .take(3)
                    .all(|word| word.parse::<f64>().is_ok_and(f64::is_finite));
                condition = coordinates.then(|| words.next()).flatten();
            }
            matches!(condition, Some("if" | "unless"))
                && !words.any(|word| matches!(word, "run" | "store"))
        }
        _ => false,
    };
    if !read_only {
        return Err("probe requires a supported read-only console query".into());
    }
    Ok(text)
}

fn fixture(verb: &str, args: &str, root: &'static str) -> Result<Fixture, String> {
    let (source, dest) = split(args);
    let dest = relative_path(dest)
        .ok_or_else(|| format!("{verb} requires a relative destination inside {root}"))?;
    let source = Path::new(source);
    if source.as_os_str().is_empty()
        || source.has_root()
        || matches!(source.components().next(), Some(Component::Prefix(_)))
    {
        return Err(format!("{verb} requires a relative source inside tests/"));
    }
    Ok(Fixture {
        source: source.into(),
        root,
        dest,
    })
}

fn same_fixture_destination(first: &Fixture, second: &Fixture) -> bool {
    first.root == second.root
        && (first.dest == second.dest
            || cfg!(windows)
                && first
                    .dest
                    .as_os_str()
                    .eq_ignore_ascii_case(second.dest.as_os_str()))
}

/// A `/`-separated path of plain names that cannot leave the directory it is joined to.
fn relative_path(text: &str) -> Option<PathBuf> {
    let parts = text.split('/').collect::<Vec<_>>();
    parts
        .iter()
        .all(|part| {
            !part.is_empty()
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
        .then(|| parts.iter().collect())
}

fn split(text: &str) -> (&str, &str) {
    text.split_once(char::is_whitespace)
        .map_or((text, ""), |(first, rest)| (first, rest.trim()))
}

fn uncomment(raw: &str) -> (&str, &str) {
    let mut quote = None;
    let mut escaped = false;
    let mut whitespace = true;
    for (index, ch) in raw.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if quote == Some(ch) {
            quote = None;
        } else if quote.is_none() {
            // "# note" is a comment; "#minecraft:logs" is a resource tag argument.
            let ends_word = raw[index + 1..]
                .chars()
                .next()
                .is_none_or(char::is_whitespace);
            if ch == '#' && whitespace && ends_word {
                return (raw[..index].trim(), raw[index + 1..].trim());
            }
            if matches!(ch, '\'' | '"') {
                quote = Some(ch);
            }
        }
        whitespace = ch.is_whitespace();
    }
    (raw.trim(), "")
}

#[cfg(test)]
mod one_tunnel_scenario_tests {
    use super::{Action, Path, parse, parse_client};

    #[test]
    fn stock_reject_log_is_explicit_and_only_exact_registered_info_is_excluded()
    -> Result<(), String> {
        let guard = r#"reject-log {"pattern":"(?i)panicked|trapped|failed to register|carrier slots exhausted","ignore_registered_info":["moddedmc: registered content block quark:trapped_acacia_chest (24 states)"]}"#;
        let source = format!("area 0 0 0 1 1 1\nstart\nexpect ordinary\n{guard}\nstop");
        let parsed = parse_client(&source)?;
        let Action::RejectLog(rejection) = &parsed.steps[2].action else {
            return Err("missing explicit terminal console guard".into());
        };
        assert!(!rejection.rejects("20:26:25  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states)"));
        for line in [
            "20:26:25  INFO moddedmc: registered content block quark:trapped_acacia_chest (25 states)",
            "20:26:25  INFO moddedmc: registered content block quark:trapped_other_chest (24 states)",
            "20:26:25 ERROR moddedmc: registered content block quark:trapped_acacia_chest (24 states)",
            "20:26:25  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states) extra",
            "99:26:25  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states)",
            "20:99:25  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states)",
            "20:26:99  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states)",
            "20:26:25  INFO moddedmc: native hook trapped",
            "20:26:25  WARN moddedmc: failed to register",
            "thread panicked at test",
        ] {
            assert!(rejection.rejects(line), "{line}");
        }
        assert!(!rejection.rejects("20:26:25  INFO ordinary"));
        assert!(parse(&source).is_err());
        assert!(parse_client(&source.replace("expect ordinary\n", "")).is_err());
        assert!(parse_client(&source.replace(guard, "reject-log (?i)panicked|trapped")).is_ok());
        for invalid in [
            "reject-log",
            "reject-log [",
            r#"reject-log {"pattern":"","ignore_registered_info":[]}"#,
            r#"reject-log {"pattern":"trapped","ignore_registered_info":[".*"]}"#,
            r#"reject-log {"pattern":"trapped","ignore_registered_info":["moddedmc: registered content block quark:trapped_acacia_chest (24 states)","moddedmc: registered content block quark:trapped_acacia_chest (24 states)"]}"#,
            r#"reject-log {"pattern":"trapped","ignore_other":"anything"}"#,
        ] {
            assert!(
                parse_client(&source.replace(guard, invalid)).is_err(),
                "{invalid}"
            );
        }
        Ok(())
    }

    #[test]
    fn stock_await_console_requires_adjacent_read_only_frozen_goals_query() -> Result<(), String> {
        let source = concat!(
            "area 0 0 0 1 1 1\nstart\ncmd moddedmc goals alexscaves:grottoceratops\n",
            "await-console 5000 goals alexscaves:grottoceratops id=\\d+\nstop"
        );
        let parsed = parse_client(source)?;
        assert!(matches!(&parsed.steps[1].action,
            Action::QueuedGoals { command, kind, timeout_ms: 5000 }
            if command == "moddedmc goals alexscaves:grottoceratops" && kind == "alexscaves:grottoceratops"));
        assert!(
            matches!(&parsed.steps[2].action, Action::AwaitConsole(regex)
            if regex.as_str() == r"goals alexscaves:grottoceratops id=\d+")
        );
        assert!(parse(source).is_err());
        let ordinary = parse_client(&source.replace("await-console 5000", "expect"))?;
        assert!(matches!(&ordinary.steps[1].action, Action::Command(_)));
        assert!(matches!(&ordinary.steps[2].action, Action::Expect(_)));
        for invalid in [
            source.replace(
                "moddedmc goals alexscaves:grottoceratops",
                "moddedmc place alexscaves:stone 1 0 0 0",
            ),
            source.replace(
                "moddedmc goals alexscaves:grottoceratops",
                "moddedmc goals moddedmc_harness:console_fence_1",
            ),
            source.replace(
                "moddedmc goals alexscaves:grottoceratops",
                "moddedmc goals alexscaves:grottoceratops extra",
            ),
            source.replace("await-console 5000", "await-console 0"),
            source.replace("await-console 5000", "await-console 30001"),
            source.replace("await-console 5000", "expect ordinary\nawait-console 5000"),
            source
                .replace("start\ncmd", "start\nlive 1000\ncmd")
                .replace("\nstop", "\nfreeze\nstop"),
        ] {
            assert!(parse_client(&invalid).is_err(), "{invalid}");
        }
        Ok(())
    }

    #[test]
    fn stock_save_checkpoint_is_explicit_frozen_and_not_an_arbitrary_command() -> Result<(), String>
    {
        let source = "area 0 0 0 1 1 1\nstart\nexpect ordinary\nsave-checkpoint\nstop";
        let parsed = parse_client(source)?;
        assert!(matches!(parsed.steps[2].action, Action::SaveCheckpoint));
        assert!(parse(source).is_err());
        for invalid in [
            "save-checkpoint flush",
            "cmd save-all flush",
            "live 1000\nsave-checkpoint\nfreeze",
        ] {
            assert!(parse_client(&source.replace("save-checkpoint", invalid)).is_err());
        }
        assert!(parse_client(&source.replace("expect ordinary\n", "")).is_err());
        Ok(())
    }

    #[test]
    fn startup_expectation_is_an_explicit_client_receipt() -> Result<(), String> {
        let scenario = concat!(
            "area 0 0 0 1 1 1\nstart\nexpect-startup loaded demo\n",
            "restart\nexpect-startup loaded demo\nexpect ordinary\nstop"
        );
        let parsed = parse_client(scenario)?;
        assert!(matches!(
            &parsed.steps[1].action,
            Action::ExpectStartup(regex) if regex.as_str() == "loaded demo"
        ));
        assert!(matches!(
            &parsed.steps[3].action,
            Action::ExpectStartup(regex) if regex.as_str() == "loaded demo"
        ));
        assert!(matches!(
            &parsed.steps[4].action,
            Action::Expect(regex) if regex.as_str() == "ordinary"
        ));
        assert!(parse(scenario).is_err());
        assert!(
            parse_client(&scenario.replace("expect-startup loaded demo", "expect-startup"))
                .is_err()
        );
        assert!(
            parse_client(&scenario.replace("expect-startup loaded demo", "expect-startup ["))
                .is_err()
        );
        assert!(
            parse_client("area 0 0 0 1 1 1\nexpect-startup loaded\nstart\nexpect ordinary\nstop")
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn config_update_only_replaces_an_existing_server_config() -> Result<(), String> {
        let steps = "start\nconfig-update ../fixtures/new.toml a/main.toml\nexpect fixture\nstop";
        let scenario = |setup: &str| format!("area 0 0 0 1 1 1\n{setup}\n{steps}");
        let parsed = parse_client(&scenario("config-file old.toml a/main.toml"))?;
        assert!(matches!(&parsed.steps[1].action, Action::UpdateConfig(file)
            if file.source == Path::new("../fixtures/new.toml") && file.dest == Path::new("a/main.toml")));
        assert!(parse_client(&scenario("client-config-file old.toml a/main.toml")).is_err());
        assert!(parse_client(&scenario("config-file old.toml b/main.toml")).is_err());
        assert!(parse_client(&scenario("world-file old.toml a/main.toml")).is_err());
        assert!(
            parse_client(&scenario("config-file old.toml a/main.toml").replace(
                "../fixtures/new.toml a/main.toml",
                "../fixtures/new.toml ../main.toml"
            ))
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn completed_clock_is_explicit_frozen_client_only() -> Result<(), String> {
        let scenario = "area 0 0 0 1 1 1\nstart\ncompleted-clock\nexpect fixture\nstop";
        let parsed = parse_client(scenario)?;
        assert!(matches!(&parsed.steps[1].action, Action::CompletedClock));
        assert!(parse(scenario).is_err());
        assert!(parse_client(&scenario.replace("completed-clock", "completed-clock 1")).is_err());
        assert!(
            parse_client(
                &scenario.replace("completed-clock", "live 1000\ncompleted-clock\nfreeze")
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn inventory_wait_for_joined_peer_is_bounded_and_validated() -> Result<(), String> {
        let scenario = |expectation: &str| {
            format!(
                "area 0 0 0 1 1 1\nstart\nbot join tester\nbot tester expect {expectation}\nstop"
            )
        };
        for expectation in [
            "inventory-within 1 menu 90",
            "inventory-within 60 menu 4096",
            "inventory-within 8 slot 37 refinedstorage:wireless_grid 1",
            "inventory-within 8 slot 38 refinedstorage:wireless_autocrafting_monitor 1",
            "inventory-within 8 slot 4095 minecraft:air 0",
            "inventory-within 10 cursor minecraft:diamond 3",
            "inventory-within 8 cursor railways:red_paint_pitcher 1",
        ] {
            let parsed = parse_client(&scenario(expectation))?;
            let expected = format!("expect {expectation}");
            assert!(matches!(
                &parsed.steps[2].action,
                Action::Bot { name, input } if name == "tester" && input == &expected
            ));
        }
        for expectation in [
            "inventory-within 0 menu 90",
            "inventory-within 61 menu 90",
            "inventory-within 8 menu 0",
            "inventory-within 8 menu 4097",
            "inventory-within 8 slot -1 minecraft:air 0",
            "inventory-within 8 slot 4096 minecraft:air 0",
            "inventory-within 8 slot 37 minecraft:not_a_real_item 1",
            "inventory-within 8 slot 37 refinedstorage: 1",
            "inventory-within 8 slot 37 RefinedStorage:wireless_grid 1",
            "inventory-within 8 cursor minecraft:air 256",
            "inventory-within 8 cursor minecraft:air -1",
            "inventory-within 8 cursor minecraft:air 0 extra",
            "inventory-within 8 inventory-within 8 menu 90",
            "inventory-within 8 particle minecraft:smoke near 0 0 0 within 1 count 1",
        ] {
            assert!(
                parse_client(&scenario(expectation)).is_err(),
                "{expectation}"
            );
        }
        Ok(())
    }

    #[test]
    fn dead_http_is_an_explicit_client_only_fixture() -> Result<(), String> {
        let bare = "seed 1\narea 0 0 0 1 1 1\ngamerules deterministic\nstart\nexpect fixture\nstop";
        let with = bare.replace("gamerules", "one-tunnel-pack\ngamerules");
        assert!(!super::parse_client(bare)?.one_tunnel_pack);
        assert!(super::parse_client(&with)?.one_tunnel_pack);
        assert!(super::parse(&with).is_err());
        assert!(
            super::parse_client(
                &with.replace("one-tunnel-pack", "one-tunnel-pack\none-tunnel-pack")
            )
            .is_err()
        );
        Ok(())
    }
}

#[cfg(test)]
mod safety_net_scenario_tests {
    use super::{Action, parse, parse_client};
    use serde_json::json;

    #[test]
    fn opt_in_safety_net_fixture_uses_the_actual_client_parser() -> Result<(), String> {
        let source =
            include_str!("../../../tests/fixtures/farmersdelight-safety-net-landing/scenario.txt");
        let parsed = parse_client(source)?;
        assert!(parse(source).is_err());
        assert!(!source.contains("execute store"));
        assert_eq!(
            parsed.properties.get("gamemode").map(String::as_str),
            Some("survival")
        );
        assert!(matches!(&parsed.steps[0].action, Action::Start));
        assert!(matches!(
            parsed.steps.last().map(|s| &s.action),
            Some(Action::Stop)
        ));

        let observers: Vec<_> = parsed
            .steps
            .iter()
            .filter_map(|step| match &step.action {
                Action::Client(action)
                    if matches!(
                        action.command.as_str(),
                        "arm_landing" | "landing_trace" | "assert_landing"
                    ) =>
                {
                    Some(action)
                }
                _ => None,
            })
            .collect();
        assert_eq!(observers.len(), 9);
        for (cohort, (pad, crouching, range)) in [
            (
                json!([0.5, 151.5, 0.5]),
                false,
                json!({"min_rise":0,"max_rise":0.04}),
            ),
            (
                json!([5.5, 151.5625, 0.5]),
                false,
                json!({"min_rise":0.4,"max_rise":6.0}),
            ),
            (
                json!([10.5, 151.5625, 0.5]),
                true,
                json!({"min_rise":0,"max_rise":0.04}),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let commands = &observers[cohort * 3..cohort * 3 + 3];
            assert_eq!(commands[0].command, "arm_landing");
            assert_eq!(commands[0].args, json!({"pos":pad,"crouching":crouching}));
            assert_eq!(commands[1].command, "landing_trace");
            assert_eq!(commands[1].args, json!({}));
            assert_eq!(commands[2].command, "assert_landing");
            assert_eq!(commands[2].args, range);
            assert!(commands.iter().all(|action| action.server_ticks == 0));
        }
        assert_eq!(
            parsed
                .steps
                .iter()
                .filter(|step| matches!(&step.action, Action::Client(action)
                if action.command == "wait_ticks" && action.server_ticks == 72
                    && action.args == json!({"ticks":70})))
                .count(),
            3
        );
        for (command, expected) in [
            ("data get entity TestClient Health", 6),
            ("data get entity TestClient Pos[1]", 3),
        ] {
            assert_eq!(
                parsed
                    .steps
                    .iter()
                    .filter(|step| matches!(&step.action, Action::Command(actual)
                    if actual == command))
                    .count(),
                expected
            );
        }
        Ok(())
    }
}
