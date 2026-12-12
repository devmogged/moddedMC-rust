//! The few `pumpkin.toml` settings the agent owns: the Java port (from `server.json`) and the
//! defaults a new managed server starts with. Everything else stays the owner's to edit.

use std::{
    fs,
    io::{self, Read},
    net::SocketAddr,
    path::{Component, Path},
};

use flate2::read::GzDecoder;
use serde::Deserialize;
use toml::{Table, Value};

use crate::settings::CreationSettings;

pub const FILE: &str = "pumpkin.toml";

/// Settings for a new server: its port, offline mode, telemetry off (like `host`), and no
/// Bedrock listener, so several servers on one machine don't fight over Bedrock's fixed ports.
/// A blank or missing world seed leaves Pumpkin to pick a random one.
pub async fn defaults(
    dir: &Path,
    port: Option<u16>,
    world_seed: Option<&str>,
    settings: &CreationSettings,
) -> std::io::Result<()> {
    let mut table = Table::new();
    if let Some(world_seed) = world_seed.map(str::trim).filter(|s| !s.is_empty()) {
        // Pumpkin reads the seed as text: a number, or any word hashed like vanilla.
        table.insert("seed".into(), Value::String(world_seed.into()));
    }
    settings.apply(&mut table);
    let java = section(&mut table, &["networking", "java"]);
    java.insert("online_mode".into(), Value::Boolean(false));
    if let Some(port) = port {
        java.insert("address".into(), Value::String(address(port)));
    }
    section(&mut table, &["networking", "bedrock"]).insert("enabled".into(), Value::Boolean(false));
    section(&mut table, &["telemetry"]).insert("enabled".into(), Value::Boolean(false));
    write(dir, &table).await
}

/// A configured non-blank seed takes precedence over the seed saved by Pumpkin.
/// The world folder `pumpkin.toml` names, relative to the server folder.
pub fn world(table: &Table) -> Option<&Path> {
    let world = Path::new(
        table
            .get("default_level_name")
            .and_then(Value::as_str)
            .unwrap_or("world"),
    );
    let plain = !world.as_os_str().is_empty()
        && world
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    plain.then_some(world)
}

/// The `pumpkin.toml` table, read from a blocking context.
pub fn read_blocking(dir: &Path) -> io::Result<Table> {
    match fs::read_to_string(dir.join(FILE)) {
        Ok(text) => text
            .parse()
            .map_err(|err| io::Error::other(format!("can't parse {FILE}: {err}"))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Table::new()),
        Err(err) => Err(err),
    }
}

pub async fn seed(dir: &Path, table: &Table) -> Option<String> {
    if let Some(value) = table.get("seed").and_then(Value::as_str)
        && !value.trim().is_empty()
    {
        return Some(value.to_owned());
    }
    let world = world(table)?;
    let folder = dir.to_owned();
    let world = world.to_owned();
    tokio::task::spawn_blocking(move || saved_seed(&folder, &world).map(|n| n.to_string()))
        .await
        .ok()
        .flatten()
}

#[derive(Deserialize)]
struct SeedData {
    seed: Option<i64>,
    #[serde(alias = "Data")]
    data: Option<Box<SeedData>>,
}

impl SeedData {
    fn find(self) -> Option<i64> {
        self.seed.or_else(|| self.data?.find())
    }
}

#[derive(Deserialize)]
struct LevelData {
    #[serde(rename = "Data")]
    data: LevelSeed,
}

#[derive(Deserialize)]
struct LevelSeed {
    #[serde(rename = "WorldGenSettings")]
    settings: Option<SeedData>,
}

fn read_nbt<T: serde::de::DeserializeOwned>(root: &Path, path: &Path) -> Option<T> {
    // Follow Pumpkin's paths only inside this server, including after resolving links.
    let path = path.canonicalize().ok()?;
    if !path.starts_with(root) || !path.is_file() {
        return None;
    }
    const MAX_NBT: u64 = 16 * 1024 * 1024;
    let mut bytes = Vec::new();
    GzDecoder::new(fs::File::open(path).ok()?)
        .take(MAX_NBT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_NBT {
        return None;
    }
    fastnbt::from_bytes(&bytes).ok()
}

fn saved_seed(dir: &Path, world: &Path) -> Option<i64> {
    let root = dir.canonicalize().ok()?;
    let world = root.join(world);
    // The split 26.x metadata is authoritative; older worlds keep the seed in level.dat.
    for relative in [
        "data/minecraft/world_gen_settings.dat",
        "dimensions/minecraft/overworld/data/minecraft/world_gen_settings.dat",
    ] {
        if let Some(seed) =
            read_nbt::<SeedData>(&root, &world.join(relative)).and_then(SeedData::find)
        {
            return Some(seed);
        }
    }
    read_nbt::<LevelData>(&root, &world.join("level.dat"))?
        .data
        .settings?
        .seed
}

pub async fn read(dir: &Path) -> io::Result<Table> {
    match tokio::fs::read_to_string(dir.join(FILE)).await {
        Ok(text) => text
            .parse()
            .map_err(|err| io::Error::other(format!("can't parse {FILE}: {err}"))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Table::new()),
        Err(err) => Err(err),
    }
}

pub fn java_address(table: &Table) -> io::Result<SocketAddr> {
    table
        .get("networking")
        .and_then(|value| value.get("java"))
        .and_then(|value| value.get("address"))
        .map_or(Ok(SocketAddr::from(([0, 0, 0, 0], 25565))), |value| {
            value
                .as_str()
                .and_then(|address| address.parse().ok())
                .ok_or_else(|| io::Error::other(format!("invalid Java address in {FILE}")))
        })
}

/// Applies the managed port and returns the address Pumpkin will bind, if Java is enabled.
pub async fn prepare_java(dir: &Path, port: Option<u16>) -> io::Result<Option<SocketAddr>> {
    let mut table = read(dir).await?;
    let java = section(&mut table, &["networking", "java"]);
    let enabled = java.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    if let Some(port) = port {
        let wanted = address(port);
        if java.get("address").and_then(Value::as_str) != Some(wanted.as_str()) {
            java.insert("address".into(), Value::String(wanted));
            write(dir, &table).await?;
        }
    }
    if enabled {
        java_address(&table).map(Some)
    } else {
        Ok(None)
    }
}

fn address(port: u16) -> String {
    format!("0.0.0.0:{port}")
}

pub fn section<'a>(table: &'a mut Table, path: &[&str]) -> &'a mut Table {
    let mut current = table;
    for key in path {
        let entry = current
            .entry(key.to_string())
            .or_insert_with(|| Value::Table(Table::new()));
        if !entry.is_table() {
            *entry = Value::Table(Table::new());
        }
        current = match entry {
            Value::Table(table) => table,
            _ => unreachable!("replaced with a table above"),
        };
    }
    current
}

pub async fn write(dir: &Path, table: &Table) -> std::io::Result<()> {
    let text = toml::to_string_pretty(table).map_err(std::io::Error::other)?;
    let tmp = dir.join("pumpkin.toml.tmp");
    tokio::fs::write(&tmp, text).await?;
    tokio::fs::rename(&tmp, dir.join(FILE)).await
}
