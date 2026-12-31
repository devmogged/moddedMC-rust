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
    AwaitState {
        timeout_ms: u64,
        predicate: Option<StatePredicate>,
    },
    CompletedClock,
    Probe(String),
    Client(ClientAction),
    Live(u64),
    Freeze,
    Restart,
    UpdateConfig(Fixture),
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateFeedback {
    Boolean,
    EntityCount,
    NoEntityCount,
}

#[derive(Debug)]
pub struct StatePredicate {
    query: String,
    marker: String,
    feedback: StateFeedback,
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
    bind_await_states(&mut parser.steps)?;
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

fn await_state(rest: &str) -> Result<Action, String> {
    let timeout_ms = rest
        .parse::<u64>()
        .ok()
        .filter(|n| (1..=30000).contains(n))
        .ok_or("await-state requires 1 to 30000 milliseconds")?;
    Ok(Action::AwaitState {
        timeout_ms,
        predicate: None,
    })
}

fn post_action_tap(steps: &[Step]) -> bool {
    let Some(last) = steps.last() else {
        return false;
    };
    // The Blaze placement also has this exact existing read-only local
    // screen check. It must not be dropped or turned into another use.
    let tap = if matches!(&last.action, Action::Client(action)
        if action.command == "read_screen"
        && action.server_ticks == 0
        && action.args == serde_json::json!({"expected_class": null}))
    {
        steps.get(steps.len().saturating_sub(2))
    } else {
        Some(last)
    };
    matches!(tap.map(|step| &step.action), Some(Action::Client(action))
    if action.command == "use"
    && action.args.as_object().is_some_and(|args| {
        args.keys().all(|key| matches!(key.as_str(), "phase" | "ticks"))
            && args.get("phase").is_none_or(|value| value.as_str() == Some("tap"))
            && args.get("ticks").is_none_or(|value| value.as_u64() == Some(1))
    }))
}

fn bind_await_states(steps: &mut [Step]) -> Result<(), String> {
    for index in 0..steps.len() {
        let Action::AwaitState { timeout_ms, .. } = &steps[index].action else {
            continue;
        };
        let timeout_ms = *timeout_ms;
        let line = steps[index].line;
        let fail = |message: &str| format!("line {line}: {message}");
        if !post_action_tap(&steps[..index]) {
            return Err(fail("await-state requires an adjacent real use tap"));
        }
        let [following, expected, ..] = &steps[index + 1..] else {
            return Err(fail(
                "await-state requires an adjacent paid command and expect",
            ));
        };
        let (Action::Command(command), Action::Expect(regex)) =
            (&following.action, &expected.action)
        else {
            return Err(fail(
                "await-state requires an adjacent paid command and expect",
            ));
        };
        let predicate = StatePredicate::from_marker(command).map_err(|error| fail(&error))?;
        if regex.as_str() != format!(r"\b{}$", predicate.marker)
            || steps.iter().enumerate().any(|(i, step)| {
                if i == index + 1 || i == index + 2 {
                    return false;
                }
                match &step.action {
                    Action::Command(command) | Action::Probe(command) => {
                        command.contains(&predicate.marker)
                    }
                    Action::Expect(regex) | Action::ExpectStartup(regex) => {
                        regex.as_str().contains(&predicate.marker)
                    }
                    _ => false,
                }
            })
        {
            return Err(fail(
                "await-state requires one unique exact paid marker and expect",
            ));
        }
        steps[index].action = Action::AwaitState {
            timeout_ms,
            predicate: Some(predicate),
        };
    }
    Ok(())
}

// Only the compact, balanced condition grammar used by existing paid
// fixtures is admitted. Do not use the broader ordinary probe validator:
// execute's redirect tree also includes mutating summon.
fn state_words(text: &str) -> Result<Vec<&str>, String> {
    if text.len() > 16_384 || text.is_empty() || text.chars().any(char::is_control) {
        return Err("invalid or oversized state predicate".into());
    }
    let mut tokens = Vec::new();
    let mut stack = Vec::new();
    let mut quote = None;
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        if let Some(delimiter) = quote {
            if ch == '\\' {
                return Err(
                    "escaped quotes are outside the reviewed state predicate grammar".into(),
                );
            }
            if ch == delimiter {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '[' => stack.push(']'),
            '{' => stack.push('}'),
            ']' | '}' if stack.pop() != Some(ch) => {
                return Err("unbalanced state predicate".into());
            }
            ']' | '}' => {}
            '\\' => return Err("invalid state predicate escape".into()),
            ch if ch.is_whitespace() => {
                if ch != ' ' || index == start || !stack.is_empty() {
                    return Err(
                        "state predicate requires compact arguments and single spaces".into(),
                    );
                }
                tokens.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
        if stack.len() > 32 {
            return Err("state predicate nesting is too deep".into());
        }
    }
    if quote.is_some() || !stack.is_empty() || start == text.len() {
        return Err("unbalanced or incomplete state predicate".into());
    }
    tokens.push(&text[start..]);
    Ok(tokens)
}

fn state_target(value: &str) -> bool {
    if matches!(
        value,
        "TestClient" | "@a[name=TestClient,gamemode=survival,limit=1]"
    ) {
        return true;
    }
    let Some(inside) = value
        .strip_prefix("@e[")
        .and_then(|text| text.strip_suffix(']'))
    else {
        return false;
    };
    let mut fields = BTreeMap::new();
    for field in inside.split(',') {
        let Some((key, value)) = field.split_once('=') else {
            return false;
        };
        if !matches!(
            key,
            "type" | "x" | "y" | "z" | "dx" | "dy" | "dz" | "distance" | "limit"
        ) || fields.insert(key, value).is_some()
        {
            return false;
        }
    }
    let finite = |key| {
        fields
            .get(key)
            .is_some_and(|value| value.parse::<f64>().is_ok_and(f64::is_finite))
    };
    if !fields
        .get("type")
        .is_some_and(|value| oracle::resource_id(value))
        || !["x", "y", "z"].into_iter().all(finite)
        || fields.get("limit").is_some_and(|value| *value != "1")
    {
        return false;
    }
    let extents = ["dx", "dy", "dz"];
    fields.get("distance").map_or_else(
        || extents.into_iter().all(finite),
        |distance| {
            extents.into_iter().all(|key| !fields.contains_key(key))
                && distance
                    .strip_prefix("..")
                    .is_some_and(|n| n.parse::<f64>().is_ok_and(|n| n.is_finite() && n > 0.0))
        },
    )
}

fn state_block(value: &str) -> bool {
    value
        .split(['[', '{'])
        .next()
        .is_some_and(oracle::resource_id)
}

fn state_coords(x: &str, y: &str, z: &str) -> bool {
    [x, y, z].iter().all(|word| word.parse::<i32>().is_ok())
}

fn state_condition<'a>(words: &'a [&'a str]) -> Option<(&'a [&'a str], StateFeedback)> {
    let (&polarity, words) = words.split_first()?;
    if !matches!(polarity, "if" | "unless") {
        return None;
    }
    let boolean = StateFeedback::Boolean;
    match words {
        ["entity", target, tail @ ..] if state_target(target) => Some((
            tail,
            if polarity == "if" {
                StateFeedback::EntityCount
            } else {
                StateFeedback::NoEntityCount
            },
        )),
        ["block", x, y, z, block, tail @ ..] if state_coords(x, y, z) && state_block(block) => {
            Some((tail, boolean))
        }
        ["loaded", x, y, z, tail @ ..] if state_coords(x, y, z) => Some((tail, boolean)),
        ["data", "entity", target, _path, tail @ ..] if state_target(target) => {
            Some((tail, boolean))
        }
        ["data", "block", x, y, z, _path, tail @ ..] if state_coords(x, y, z) => {
            Some((tail, boolean))
        }
        _ => None,
    }
}

impl StatePredicate {
    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn marker(&self) -> &str {
        &self.marker
    }

    pub const fn feedback(&self) -> StateFeedback {
        self.feedback
    }

    fn from_marker(command: &str) -> Result<Self, String> {
        let tokens = state_words(command)?;
        let ["execute", conditions @ .., "run", "say", marker] = tokens.as_slice() else {
            return Err("await-state requires execute conditions run say MARKER".into());
        };
        if marker.is_empty()
            || marker.len() > 96
            || !marker
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
            || conditions.is_empty()
        {
            return Err("invalid state predicate marker or empty conditions".into());
        }
        let mut remaining = conditions;
        let mut feedback = StateFeedback::Boolean;
        let mut count = 0;
        while !remaining.is_empty() {
            let (tail, observed) = state_condition(remaining).ok_or(
                "await-state supports only exact read-only entity/block/data/loaded conditions",
            )?;
            remaining = tail;
            feedback = observed;
            count += 1;
            if count > 64 {
                return Err("too many state predicate conditions".into());
            }
        }
        let suffix = format!(" run say {marker}");
        let query = command
            .strip_suffix(&suffix)
            .ok_or("invalid paid marker suffix")?;
        Ok(Self {
            query: query.into(),
            marker: (*marker).into(),
            feedback,
        })
    }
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
            | "await-console"
            | "await-state"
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
            "await-console" if self.client_mode => self.await_console(rest)?,
            "await-state" if self.client_mode => await_state(rest)?,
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
                if files.iter().any(|other| {
                    fixture_destination_prefix(other, &file, cfg!(windows))
                        || fixture_destination_prefix(&file, other, cfg!(windows))
                }) {
                    return Err(format!(
                        "{verb} has a destination overlapping a staged fixture: {}",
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
        | ("menu-mark", [] | ["closed"])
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
        ("attack" | "attack-current", [entity, position @ ..]) => {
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
                ["menu" | "menu-after", count] => {
                    count.parse::<i16>().is_ok_and(|n| (1..=4096).contains(&n))
                }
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

// A staged destination is a regular file, not a directory for another fixture.
fn fixture_destination_prefix(first: &Fixture, second: &Fixture, ignore_case: bool) -> bool {
    if first.root != second.root {
        return false;
    }
    let mut suffix = second.dest.components();
    first.dest.components().all(|component| {
        suffix.next().is_some_and(|next| {
            component == next
                || ignore_case && component.as_os_str().eq_ignore_ascii_case(next.as_os_str())
        })
    }) && suffix.next().is_some()
}

/// A `/`-separated path of plain names that cannot leave the directory it is joined to.
fn relative_path(text: &str) -> Option<PathBuf> {
    let parts = text.split('/').collect::<Vec<_>>();
    parts
        .iter()
        .all(|part| {
            // Keep the authored destination portable across Windows and
            // Linux: Win32 reserves device basenames even with extensions.
            let stem = part.split('.').next().unwrap_or_default();
            let stem = stem.to_ascii_uppercase();
            let device_name = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                || matches!(
                    stem.as_bytes(),
                    [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
                );
            !device_name
                && !part.is_empty()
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
            if ch == '#'
                && whitespace
                && raw[index + 1..]
                    .chars()
                    .next()
                    .is_none_or(char::is_whitespace)
            {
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
    use super::{Action, Path, fixture, fixture_destination_prefix, parse, parse_client};

    #[test]
    fn current_attack_grammar_requires_exact_carrier_and_finite_position() {
        assert!(super::valid_bot_action("attack", "wolf 1034.5 150 1032.5"));
        assert!(super::valid_bot_action(
            "attack-current",
            "wolf 1034.5 150 1032.5"
        ));
        for invalid in [
            "wolf 1034.5 150",
            "wolf 1034.5 150 1032.5 1",
            "wolf NaN 150 1032.5",
            "wolf 1034.5 inf 1032.5",
            "not_an_entity 1034.5 150 1032.5",
        ] {
            assert!(!super::valid_bot_action("attack-current", invalid));
        }
    }

    #[test]
    fn unicode_stock_expectations_and_comments_keep_exact_utf8_boundaries() -> Result<(), String> {
        let source = "area 0 0 0 1 1 1\nstart\nexpect ^× ✓ §$ # exact symbols\nstop";
        let parsed = parse_client(source)?;
        let Action::Expect(regex) = &parsed.steps[1].action else {
            return Err("missing literal Unicode expectation".into());
        };
        assert_eq!(regex.as_str(), "^× ✓ §$");
        assert!(regex.is_match("× ✓ §"));
        assert!(!regex.is_match("x ✓ §"));

        // The actual multiline book receipt contains unquoted UTF-8 after
        // literal quotes and escaped regex metacharacters.
        let expected = r#"^ x1"\}, \{color: "gray", text: " \| 0× \+1$"#;
        let source = format!("area 0 0 0 1 1 1\nstart\nexpect {expected}\nstop");
        let parsed = parse_client(&source)?;
        let Action::Expect(regex) = &parsed.steps[1].action else {
            return Err("missing actual book receipt expectation".into());
        };
        assert_eq!(regex.as_str(), expected);
        assert!(regex.is_match(r#" x1"}, {color: "gray", text: " | 0× +1"#));
        assert!(!regex.is_match(r#" x1"}, {color: "gray", text: " | 0x +1"#));

        for (raw, expected) in [
            ("expect × ✓ §", ("expect × ✓ §", "")),
            ("expect × # 注释", ("expect ×", "注释")),
            ("expect ✓ #", ("expect ✓", "")),
            ("expect §\u{3000}# comment", ("expect §", "comment")),
            (
                "cmd test #minecraft:logs × # comment",
                ("cmd test #minecraft:logs ×", "comment"),
            ),
            (
                r#"expect "× # ✓" # comment"#,
                (r#"expect "× # ✓""#, "comment"),
            ),
            (r"expect × \# ✓ # comment", (r"expect × \# ✓", "comment")),
        ] {
            assert_eq!(super::uncomment(raw), expected, "{raw}");
        }
        Ok(())
    }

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

    fn state_scenario(action: &str, command: &str, expectation: &str) -> String {
        format!(
            "area 0 0 0 15 255 15\nstart\n{action}\nawait-state 5000\ncmd {command}\nexpect {expectation}\nstop"
        )
    }

    #[test]
    fn stock_await_state_binds_three_actual_paid_aggregates_without_replacing_tap_or_marker()
    -> Result<(), String> {
        for (action, command, expectation) in [
            (
                "client use {\"phase\":\"tap\"}\nclient read_screen {\"expected_class\":null}",
                r#"execute if entity @a[name=TestClient,gamemode=survival,limit=1] if block 4 150 4 create:blaze_burner[blaze=smouldering,facing=south] unless data block 4 150 4 {fuelLevel:1b} unless data block 4 150 4 {fuelLevel:2b} unless data block 4 150 4 {isCreative:1b} if data entity TestClient Inventory[{Slot:0b,id:"create:blaze_burner",count:1}] if data entity TestClient Inventory[{Slot:8b,id:"minecraft:stick",count:1,components:{"minecraft:custom_data":{FuelPaid:9819}}}] if data entity TestClient Inventory[{Slot:2b,id:"minecraft:amethyst_shard",count:1,components:{"minecraft:custom_data":{FuelPaid:9813}}}] unless data entity TestClient Inventory[{Slot:-106b}] if data entity TestClient Inventory[{Slot:1b,id:"minecraft:coal",count:3,components:{"minecraft:custom_data":{FuelPaid:9811}}}] if data entity TestClient Inventory[{Slot:3b,id:"minecraft:lava_bucket",count:1,components:{"minecraft:custom_data":{FuelPaid:9812}}}] if block 10 150 4 minecraft:air unless entity @e[type=minecraft:item,x=0,y=148,z=0,dx=15,dy=13,dz=15] run say BlazeFuelFirstBurnerPlaced"#,
                r"\bBlazeFuelFirstBurnerPlaced$",
            ),
            (
                "client use {\"phase\":\"tap\"}",
                r#"execute if entity @a[name=TestClient,gamemode=survival,limit=1] unless data entity TestClient Inventory[{Slot:-106b}] if block 4 150 4 create:chain_conveyor if data block 4 150 4 {Speed:0.0f,Connections:[],TravellingPackages:[]} if data block 4 150 4 LoopingPackages if data block 4 150 4 LoopingPackages[0].Item{id:"create:cardboard_package_10x8",count:1,components:{"minecraft:custom_data":{"create:package":{package_address:"PaidLoop01",package_contents:[{slot:0,item:{id:"minecraft:emerald",count:11}}]},ChainLoopPaid:9901}}} if data block 4 150 4 LoopingPackages[{Position:0.0f,Item:{components:{"minecraft:custom_data":{ChainLoopPaid:9901}}}}] if data block 4 150 4 LoopingPackages[5].Item{id:"create:cardboard_package_10x8",count:1,components:{"minecraft:custom_data":{"create:package":{package_address:"PaidLoop06",package_contents:[{slot:0,item:{id:"minecraft:iron_ingot",count:6}}]},ChainLoopPaid:9906}}} if data block 4 150 4 LoopingPackages[{Position:180.0f,Item:{components:{"minecraft:custom_data":{ChainLoopPaid:9906}}}}] unless data block 4 150 4 LoopingPackages[6] unless data entity TestClient Inventory[{Slot:0b}] if data entity TestClient Inventory[{Slot:8b,id:"minecraft:stick",count:1,components:{"minecraft:custom_data":{ChainLoopPaid:9999}}}] unless data entity TestClient Inventory[1] unless entity @e[type=minecraft:item,x=0,y=147,z=0,dx=15,dy=14,dz=15] run say ChainLoopPaid06"#,
                r"\bChainLoopPaid06$",
            ),
            (
                "client-step 1 use {\"ticks\":1}",
                r"execute if entity @a[name=TestClient,gamemode=survival,limit=1] unless data entity TestClient Inventory[{Slot:4b}] unless data entity TestClient Inventory[{Slot:12b}] if entity @e[type=minecraft:cow,x=11.5,y=150,z=3.5,distance=..2,limit=1] unless entity @e[type=minecraft:item,x=0,y=148,z=0,dx=15,dy=12,dz=15] run say CALK_B_REAL_EGG_SPAWNED",
                r"\bCALK_B_REAL_EGG_SPAWNED$",
            ),
        ] {
            let source = state_scenario(action, command, expectation);
            let parsed = parse_client(&source)?;
            let index = parsed
                .steps
                .iter()
                .position(|step| matches!(step.action, Action::AwaitState { .. }))
                .ok_or("missing state observer")?;
            let Action::AwaitState {
                timeout_ms: 5000,
                predicate: Some(predicate),
            } = &parsed.steps[index].action
            else {
                return Err("missing bound state predicate".into());
            };
            assert_eq!(predicate.feedback, super::StateFeedback::NoEntityCount);
            assert_eq!(
                command,
                format!("{} run say {}", predicate.query, predicate.marker)
            );
            assert!(
                matches!(&parsed.steps[index + 1].action, Action::Command(actual) if actual == command)
            );
            assert!(
                matches!(&parsed.steps[index + 2].action, Action::Expect(regex) if regex.as_str() == expectation)
            );
            assert_eq!(
                parsed
                    .steps
                    .iter()
                    .filter(|step| matches!(
                        &step.action, Action::Client(action) if action.command == "use"
                    ))
                    .count(),
                1
            );
            assert!(parse(&source).is_err());
            let ordinary = parse_client(&source.replace("await-state 5000\n", ""))?;
            assert!(
                !ordinary
                    .steps
                    .iter()
                    .any(|step| matches!(step.action, Action::AwaitState { .. }))
            );
        }
        Ok(())
    }

    #[test]
    fn stock_await_state_refuses_wrong_scope_and_unsupported_execute_redirects() {
        let action = r#"client use {"phase":"tap"}"#;
        let command = r#"execute if entity @a[name=TestClient,gamemode=survival,limit=1] if data entity TestClient Inventory[{Slot:0b,components:{"minecraft:custom_name":{text:"run say not a marker"}}}] unless entity @e[type=minecraft:item,x=0,y=148,z=0,dx=15,dy=12,dz=15] run say PAID_MARK"#;
        let source = state_scenario(action, command, r"\bPAID_MARK$");
        assert!(parse_client(&source).is_ok());
        for bad in [
            source.replace("await-state 5000", "await-state 0"),
            source.replace("await-state 5000", "await-state 30001"),
            source.replace("await-state 5000", "await-state 5000 extra"),
            source.replace(action, r#"client use {"phase":"hold"}"#),
            source.replace(action, r#"client use {"ticks":2}"#),
            source.replace(action, r#"client attack {"phase":"tap"}"#),
            source.replace(action, "tick 1"),
            source.replace(action, &format!("{action}\nclient read_screen {{}}")),
            source.replace(
                action,
                &format!("{action}\ncmd give TestClient minecraft:stone"),
            ),
            source
                .replace("start\n", "start\nlive 1000\n")
                .replace("\nstop", "\nfreeze\nstop"),
            source.replace(
                "await-state 5000\ncmd",
                "await-state 5000\ncompleted-clock\ncmd",
            ),
            source.replace(r"expect \bPAID_MARK$", r"expect .*PAID_MARK.*"),
            source.replace("start\n", "start\ncmd say PAID_MARK\n"),
            source.replace("if entity @a", "summon minecraft:pig if entity @a"),
            source.replace("if data entity", "as @a if data entity"),
            source.replace(
                "if data entity",
                "store result storage example:test out int 1 if data entity",
            ),
            source.replace(
                "if data entity",
                "if function example:mutates if data entity",
            ),
            source.replace("run say PAID_MARK", "run say PAID_MARK extra"),
            source.replace("run say PAID_MARK", "run give TestClient minecraft:stone"),
            source.replace("unless entity @e", "unless  entity @e"),
            source.replace("name=TestClient", "name=Other"),
            source.replace("dx=15,dy=12,dz=15", "sort=random"),
            source.replace("dx=15,dy=12,dz=15", "dx=15,dy=12,dz=15,sort=random"),
            source.replace("x=0,y=148,z=0,dx=15,dy=12,dz=15", "limit=1"),
            source.replace("Slot:0b,", "Slot:0b, "),
            source.replace(
                "not a marker\"}}}]",
                "not a marker\"}}}] run summon minecraft:pig",
            ),
            source.replace("Inventory[{Slot:0b", "Inventory[{{Slot:0b"),
        ] {
            assert!(parse_client(&bad).is_err(), "{bad}");
        }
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
    fn staged_fixture_destinations_cannot_be_each_others_parent() -> Result<(), String> {
        let scenario =
            |setup: &str| format!("area 0 0 0 1 1 1\n{setup}\nstart\nexpect fixture\nstop");
        for verb in ["world-file", "config-file", "client-config-file"] {
            for (first, second) in [("tree", "tree/leaf.toml"), ("tree/leaf.toml", "tree")] {
                let error = parse_client(&scenario(&format!(
                    "{verb} first.toml {first}\n{verb} second.toml {second}"
                )))
                .err()
                .unwrap_or_default();
                assert!(error.contains("overlapping a staged fixture"));
            }
            let error = parse_client(&scenario(&format!(
                "{verb} first.toml tree\n{verb} second.toml tree"
            )))
            .err()
            .unwrap_or_default();
            assert!(error.contains("duplicate destination"));
            parse_client(&scenario(&format!(
                "{verb} first.toml tree/a.toml\n{verb} second.toml tree/b.toml"
            )))?;
            parse_client(&scenario(&format!(
                "{verb} first.toml tree\n{verb} second.toml treehouse/leaf.toml"
            )))?;
        }
        parse_client(&scenario(
            "world-file first.toml tree\nconfig-file second.toml tree/leaf.toml\nclient-config-file third.toml tree/leaf.toml/other.toml",
        ))?;

        let upper = fixture("config-file", "first.toml Tree", "config")?;
        let lower = fixture("config-file", "second.toml tree/leaf.toml", "config")?;
        assert!(!fixture_destination_prefix(&upper, &lower, false));
        assert!(fixture_destination_prefix(&upper, &lower, true));
        let case_variant =
            scenario("config-file first.toml Tree\nconfig-file second.toml tree/leaf.toml");
        if cfg!(windows) {
            assert!(
                parse_client(&case_variant)
                    .err()
                    .is_some_and(|error| error.contains("overlapping a staged fixture"))
            );
        } else {
            parse_client(&case_variant)?;
        }
        let update = "area 0 0 0 1 1 1\nconfig-file old.toml tree/leaf.toml\nstart\nconfig-update new.toml tree\nexpect fixture\nstop";
        assert!(
            parse_client(update)
                .err()
                .is_some_and(|error| error.contains("destination staged by config-file"))
        );
        Ok(())
    }

    #[test]
    fn fixture_destinations_are_portable_plain_names() -> Result<(), String> {
        let scenario = |setup: &str, steps: &str| {
            format!("area 0 0 0 1 1 1\n{setup}\nstart\n{steps}\nexpect fixture\nstop")
        };
        let mut reserved = vec![
            "CON".to_owned(),
            "prn.toml".to_owned(),
            "a/AuX.txt".to_owned(),
            "NUL.tar.gz".to_owned(),
        ];
        for number in 1..=9 {
            reserved.push(format!("tree/CoM{number}.cfg"));
            reserved.push(format!("lPt{number}/leaf"));
        }
        for dest in reserved {
            for verb in ["world-file", "config-file", "client-config-file"] {
                let error = parse_client(&scenario(&format!("{verb} source.toml {dest}"), ""))
                    .err()
                    .unwrap_or_default();
                assert!(error.contains("relative destination"), "{verb} {dest}");
            }
            let error = parse_client(&scenario(
                "config-file old.toml ordinary.toml",
                &format!("config-update new.toml {dest}"),
            ))
            .err()
            .unwrap_or_default();
            assert!(
                error.contains("relative destination"),
                "config-update {dest}"
            );
        }
        for dest in [
            "console.toml",
            ".con",
            "auxiliary",
            "nested/COM10.toml",
            "LPT10/a",
        ] {
            for verb in ["world-file", "config-file", "client-config-file"] {
                parse_client(&scenario(&format!("{verb} source.toml {dest}"), ""))?;
            }
            parse_client(&scenario(
                &format!("config-file old.toml {dest}"),
                &format!("config-update new.toml {dest}"),
            ))?;
        }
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
            "inventory-within 1 menu-after 1",
            "inventory-within 12 menu-after 90",
            "inventory-within 60 menu-after 4096",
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
            "inventory-within 0 menu-after 90",
            "inventory-within 61 menu-after 90",
            "inventory-within 8 menu-after 0",
            "inventory-within 8 menu-after 4097",
            "inventory-within 8 menu-after",
            "inventory-within 8 menu-after 90 extra",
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
    fn joined_peer_menu_mark_requires_exact_arity() -> Result<(), String> {
        let scenario = |input: &str| {
            format!(
                "area 0 0 0 1 1 1\nstart\nbot join tester\nbot tester {input}\nexpect fixture\nstop"
            )
        };
        for input in ["menu-mark", "menu-mark closed"] {
            let parsed = parse_client(&scenario(input))?;
            assert!(matches!(
                &parsed.steps[2].action,
                Action::Bot { name, input: action } if name == "tester" && action == input
            ));
        }
        for input in ["menu-mark open", "menu-mark 0", "menu-mark closed extra"] {
            assert!(parse_client(&scenario(input)).is_err(), "{input}");
        }
        assert!(
            parse_client(&scenario("menu-mark closed").replace("bot join tester\n", "")).is_err()
        );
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
