use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

use glob::Pattern;
use regex::Regex;

use crate::oracle;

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
    Bot { name: String, input: String },
    Snapshot { name: String, packets: bool },
    Expect(Regex),
    Probe(String),
    Client(ClientAction),
    Live(u64),
    Freeze,
    Restart,
    Stop,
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

/// A file copied into an isolated game directory before it first starts.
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
    pub area: Area,
    pub properties: BTreeMap<String, String>,
    pub ids: BTreeMap<String, String>,
    pub server_fixtures: Vec<Fixture>,
    pub client_fixtures: Vec<Fixture>,
    pub steps: Vec<Step>,
    pub allows: Vec<Allow>,
}

#[derive(Default)]
struct Parser {
    client_mode: bool,
    seed: Option<i64>,
    area: Option<Area>,
    properties: BTreeMap<String, String>,
    ids: BTreeMap<String, String>,
    server_fixtures: Vec<Fixture>,
    client_fixtures: Vec<Fixture>,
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
        Action::Snapshot { .. } | Action::Probe(_) | Action::Expect(_) => true,
        Action::Bot { input, .. } => input.starts_with("expect "),
        Action::Client(action) => action.command.starts_with("assert_"),
        _ => false,
    }) {
        return Err("scenario must contain at least one snapshot, probe, or assertion".into());
    }
    Ok(Scenario {
        seed: parser.seed.unwrap_or(12345),
        area: parser.area.ok_or("scenario requires an area")?,
        properties: parser.properties,
        ids: parser.ids,
        server_fixtures: parser.server_fixtures,
        client_fixtures: parser.client_fixtures,
        steps: parser.steps,
        allows: parser.allows,
    })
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
        if self.live && matches!(verb, "live" | "tick" | "client-step" | "restart" | "stop") {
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
            "snapshot" => {
                let (name, suffix) = split(rest);
                if !identifier(name)
                    || !matches!(suffix, "" | "packets")
                    || !self.snapshots.insert(name.into())
                {
                    return Err("snapshot requires a unique name and optional 'packets'".into());
                }
                Action::Snapshot {
                    name: name.into(),
                    packets: suffix == "packets",
                }
            }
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
            "restart" if self.client_mode && rest.is_empty() => {
                self.bots.clear();
                Action::Restart
            }
            _ => return Err(format!("invalid step '{code}'")),
        };
        self.steps.push(Step { line, action });
        Ok(())
    }

    fn setup(&mut self, verb: &str, rest: &str) -> Result<(), String> {
        match verb {
            "seed" if self.seed.is_none() => {
                self.seed = Some(
                    rest.parse()
                        .map_err(|_| "seed must be a signed 64-bit integer")?,
                );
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
            "world-file" | "config-file" | "client-config-file" if self.client_mode => {
                let root = if verb == "world-file" {
                    "world"
                } else {
                    "config"
                };
                let (source, dest) = split(rest);
                let dest = relative_path(dest).ok_or_else(|| {
                    format!("{verb} requires a relative destination inside {root}")
                })?;
                let source = Path::new(source);
                if source.as_os_str().is_empty()
                    || source.has_root()
                    || matches!(source.components().next(), Some(Component::Prefix(_)))
                {
                    return Err(format!("{verb} requires a relative source inside tests/"));
                }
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
                if files.iter().any(|file| {
                    file.root == root
                        && (file.dest == dest
                            || cfg!(windows)
                                && file.dest.as_os_str().eq_ignore_ascii_case(dest.as_os_str()))
                }) {
                    return Err(format!(
                        "{verb} has a duplicate destination: {}",
                        dest.display()
                    ));
                }
                files.push(Fixture {
                    source: source.into(),
                    root,
                    dest,
                });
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
        ("move", position) => coords(position),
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
mod client_tests {
    use super::{Action, MAX_FIXTURES, parse, parse_client};

    #[test]
    fn player_persistence_is_a_boolean_property() {
        let source = |properties: &str| {
            format!("area 0 149 0 1 155 1\n{properties}\nstart\nprobe time query gametime\nstop\n")
        };
        for value in ["true", "false"] {
            let text = source(&format!("properties save-player-data={value}"));
            assert!(parse_client(&text).is_ok_and(|s| s.properties["save-player-data"] == value));
            assert!(parse(&text).is_ok_and(|s| s.properties["save-player-data"] == value));
        }
        assert!(parse_client(&source("properties save-player-data=yes")).is_err());
        assert!(
            parse_client(&source(
                "properties save-player-data=true\nproperties save-player-data=false"
            ))
            .is_err()
        );
    }

    #[test]
    fn live_windows_are_explicit_bounded_and_balanced() {
        let source = |body: &str| {
            format!("area 0 -64 0 0 319 0\nstart\n{body}\nprobe time query gametime\nstop\n")
        };
        let valid = source("live 120000\nclient wait_ticks {\"ticks\":20}\nfreeze\ntick 1");
        assert!(parse_client(&valid).is_ok());
        assert!(parse(&valid).is_err());
        for invalid in [
            "live 0",
            "live 120001",
            "live 1000",
            "freeze",
            "live 1000\nlive 1000\nfreeze",
            "live 1000\ntick 1\nfreeze",
            "live 1000\nclient-step 1 wait_ticks\nfreeze",
            "live 1000\nrestart\nfreeze",
        ] {
            assert!(parse_client(&source(invalid)).is_err(), "{invalid}");
        }
    }

    #[test]
    fn client_steps_are_opt_in_and_keep_server_tick_metadata_separate() {
        let source = "area -1 -64 -1 1 319 1\nstart\nclient join\nclient-step 5 wait_ticks {\"ticks\":10,\"timeout_ms\":1200}\nclient assert_result {\"pointer\":\"/connected\",\"equals\":true}\nstop\n";
        let parsed = parse_client(source);
        assert!(parsed.is_ok(), "client scenario should parse");
        let Ok(scenario) = parsed else {
            return;
        };
        assert!(
            parse(source).is_err(),
            "legacy scenarios reject client steps"
        );

        let Some(Action::Client(join)) = scenario.steps.get(1).map(|step| &step.action) else {
            assert!(
                scenario
                    .steps
                    .get(1)
                    .is_some_and(|step| matches!(step.action, Action::Client(_))),
                "expected join step"
            );
            return;
        };
        assert_eq!(join.command, "join");
        assert_eq!(join.timeout_ms, 60_000);

        let Some(Action::Client(wait)) = scenario.steps.get(2).map(|step| &step.action) else {
            assert!(
                scenario
                    .steps
                    .get(2)
                    .is_some_and(|step| matches!(step.action, Action::Client(_))),
                "expected tick-synchronized client step"
            );
            return;
        };
        assert_eq!(wait.command, "wait_ticks");
        assert_eq!(wait.timeout_ms, 1200);
        assert_eq!(wait.server_ticks, 5);
        assert_eq!(wait.args, serde_json::json!({"ticks":10}));
    }

    #[test]
    fn client_scenarios_accept_utf8_bom() {
        let source = "\u{feff}area 0 -64 0 0 319 0\nstart\ncmd setblock 0 64 0 minecraft:stone\nclient join\nclient assert_model {\"pos\":[0,64,0],\"expected\":\"minecraft:block/stone\"}\nstop\n";
        assert!(parse_client(source).is_ok());
    }

    #[test]
    fn client_peer_names_are_reserved_until_restart() {
        let scenario = |steps: &str| {
            format!("area 0 150 0 4 152 4\nstart\n{steps}\nexpect Test passed\nstop\n")
        };
        assert!(
            parse_client(&scenario(
                "bot join Peer\nbot peer hotbar 0\nrestart\nbot join Peer\nbot Peer hotbar 0"
            ))
            .is_ok()
        );
        for steps in [
            "bot join testclient",
            "bot join Peer\nbot join peer",
            "bot join Peer\nrestart\nbot Peer hotbar 0",
        ] {
            assert!(parse_client(&scenario(steps)).is_err(), "{steps}");
        }
        assert!(parse(&scenario("bot join TestClient")).is_ok());
    }

    #[test]
    fn server_fixtures_stay_inside_their_directory() {
        let scenario = |line: &str| {
            format!(
                "{line}\narea 0 -64 0 0 319 0\nstart\nclient join\nclient assert_model {{\"pos\":[0,64,0],\"expected\":\"minecraft:block/stone\"}}\nstop\n"
            )
        };
        let parsed = parse_client(&scenario(
            "world-file ../fixtures/seed.dat moddedmc/registry.dat",
        ));
        assert!(parsed.is_ok_and(|s| {
            let fixture = &s.server_fixtures[0];
            fixture.root == "world" && fixture.dest.ends_with("registry.dat")
        }));
        let parsed = parse_client(&scenario(
            "config-file ../fixtures/settings.toml port/settings.toml",
        ));
        assert!(parsed.is_ok_and(|s| {
            let fixture = &s.server_fixtures[0];
            fixture.root == "config" && fixture.dest.ends_with("port/settings.toml")
        }));
        let parsed = parse_client(&scenario(
            "client-config-file ../fixtures/settings.toml port/settings.toml",
        ));
        assert!(parsed.is_ok_and(|s| {
            let fixture = &s.client_fixtures[0];
            s.server_fixtures.is_empty()
                && fixture.root == "config"
                && fixture.dest.ends_with("port/settings.toml")
        }));
        for dest in [
            "../registry.dat",
            "/registry.dat",
            "C:/registry.dat",
            "moddedmc/../registry.dat",
            "moddedmc//registry.dat",
            "moddedmc./registry.dat",
            "a\\b",
        ] {
            for verb in ["world-file", "config-file", "client-config-file"] {
                let source = scenario(&format!("{verb} ../fixtures/seed.dat {dest}"));
                assert!(parse_client(&source).is_err(), "{dest} must be rejected");
            }
        }
        let headless = "area 0 -64 0 0 319 0\nstart\nprobe time query gametime\nstop\n";
        assert!(parse(headless).is_ok());
        for verb in ["world-file", "config-file", "client-config-file"] {
            let headless = format!("{verb} ../fixtures/seed.dat registry.dat\n{headless}");
            assert!(parse(&headless).is_err(), "{verb} is client-only");
        }
    }

    #[test]
    fn fixture_directives_require_unique_destinations_and_share_the_file_limit() {
        let tail = "area 0 -64 0 0 319 0\nstart\nprobe time query gametime\nstop\n";
        for bad in [
            "config-file",
            "config-file settings.toml",
            "config-file settings.toml probe.toml extra",
            "config-file /settings.toml probe.toml",
            "config-file a.toml probe.toml\nconfig-file b.toml probe.toml",
            "client-config-file a.toml probe.toml\nclient-config-file b.toml probe.toml",
        ] {
            assert!(parse_client(&format!("{bad}\n{tail}")).is_err(), "{bad}");
        }
        assert!(
            parse_client(&tail.replace("start\n", "start\nconfig-file a.toml a.toml\n")).is_err()
        );
        assert!(
            parse_client(&tail.replace("start\n", "start\nclient-config-file a.toml a.toml\n"))
                .is_err()
        );
        assert!(
            parse_client(&format!(
                "config-file a.toml a.toml\nclient-config-file b.toml a.toml\n{tail}"
            ))
            .is_ok()
        );
        #[cfg(windows)]
        for bad in [
            "config-file C:settings.toml probe.toml",
            "config-file a.toml Probe.toml\nconfig-file b.toml probe.toml",
            "client-config-file a.toml Probe.toml\nclient-config-file b.toml probe.toml",
        ] {
            assert!(parse_client(&format!("{bad}\n{tail}")).is_err(), "{bad}");
        }

        let mut setup = String::new();
        for i in 0..MAX_FIXTURES / 2 {
            use std::fmt::Write as _;
            let _ = writeln!(
                setup,
                "world-file a.toml {i}.toml\nconfig-file a.toml {i}.toml"
            );
        }
        assert!(parse_client(&format!("{setup}{tail}")).is_ok());
        assert!(
            parse_client(&format!(
                "{setup}client-config-file a.toml extra.toml\n{tail}"
            ))
            .is_err()
        );
    }
}
