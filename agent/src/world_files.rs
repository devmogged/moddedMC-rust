//! Move a stopped server's world as a ZIP, and make a fresh copy of a server's setup.

use std::{
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use axum::{
    Json,
    body::{Body, Bytes},
    extract::{Path as UrlPath, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::{StreamExt, stream};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::{
    App,
    backups::{self, Busy},
    pumpkin_config,
    servers::{bad_name, error},
};

pub const MAX_UPLOAD: usize = 2 * 1024 * 1024 * 1024;
const MAX_UNPACKED: u64 = MAX_UPLOAD as u64 * 4;
const MAX_ENTRIES: usize = 262_144;
static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);

type Failure = (StatusCode, String);

fn internal(err: impl std::fmt::Display) -> Failure {
    (StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
}

fn invalid(err: impl std::fmt::Display) -> Failure {
    (StatusCode::BAD_REQUEST, err.to_string())
}

fn conflict(message: impl Into<String>) -> Failure {
    (StatusCode::CONFLICT, message.into())
}

fn missing(message: impl Into<String>) -> Failure {
    (StatusCode::NOT_FOUND, message.into())
}

/// A private sibling of the server folders, on the same filesystem as the live world.
struct Stage(PathBuf);

impl Stage {
    fn new(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        loop {
            let seq = NEXT_STAGE.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!(".world-files-{}-{seq}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn local_metadata(path: &Path) -> io::Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    let redirected = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let redirected = meta.is_symlink();
    if redirected || !(meta.is_dir() || meta.is_file()) {
        return Err(io::Error::other(format!(
            "not a local file or directory: {}",
            path.display()
        )));
    }
    Ok(meta)
}

/// Use the same world/ folder as the managed server layout in docs/DEVICES.md.
async fn stopped_folder(app: &App, name: &str) -> Result<PathBuf, Failure> {
    let dir = app
        .servers
        .folder(name)
        .await
        .ok_or_else(|| missing(format!("no server named {name}")))?;
    if app.servers.is_running(name).await {
        return Err(conflict(format!("Stop {name} first.")));
    }
    if !local_metadata(&dir).map_err(internal)?.is_dir() {
        return Err(conflict("server folder is not a directory"));
    }
    Ok(dir)
}

fn zip_tree(zip: &mut ZipWriter<fs::File>, root: &Path, dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let meta = local_metadata(&path)?;
        let relative = path.strip_prefix(root).map_err(io::Error::other)?;
        let name = relative
            .components()
            .map(|part| {
                part.as_os_str()
                    .to_str()
                    .ok_or_else(|| io::Error::other("world path is not UTF-8"))
            })
            .collect::<io::Result<Vec<_>>>()?
            .join("/");
        if safe_zip_path(&name).is_none() {
            return Err(io::Error::other(format!("unsafe world path {name:?}")));
        }
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(meta.len() >= u32::MAX as u64);
        if meta.is_dir() {
            zip.add_directory(name, options)?;
            zip_tree(zip, root, &path)?;
        } else {
            zip.start_file(name, options)?;
            io::copy(&mut fs::File::open(&path)?, zip)?;
        }
    }
    Ok(())
}

fn export_zip(world: &Path, output: &Path) -> io::Result<()> {
    if !local_metadata(world)?.is_dir() {
        return Err(io::Error::other("world is not a directory"));
    }
    let mut zip = ZipWriter::new(fs::File::create(output)?);
    zip_tree(&mut zip, world, world)?;
    zip.finish()?;
    Ok(())
}

async fn prepare_export(app: Arc<App>, name: String) -> Result<Stage, Failure> {
    let busy = Busy::claim(&name)?;
    let dir = stopped_folder(&app, &name).await?;
    let root = app.config.servers_root.clone();
    tokio::task::spawn_blocking(move || {
        // Keep the guard even if the HTTP request is cancelled during compression.
        let _busy = busy;
        let stage = Stage::new(&root).map_err(internal)?;
        export_zip(&dir.join("world"), &stage.0.join("world.zip")).map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                missing(err.to_string())
            } else {
                internal(err)
            }
        })?;
        Ok(stage)
    })
    .await
    .map_err(internal)?
}

pub async fn export(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    match prepare_export(app, name.clone()).await {
        Ok(stage) => {
            let file = match tokio::fs::File::open(stage.0.join("world.zip")).await {
                Ok(file) => file,
                Err(err) => return error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
            };
            let length = match file.metadata().await {
                Ok(meta) => meta.len(),
                Err(err) => return error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
            };
            // Own the staged archive for the life of the response, including aborted downloads.
            let chunks = stream::try_unfold((file, stage), |(mut file, stage)| async move {
                let mut chunk = vec![0; 64 * 1024];
                let count = file.read(&mut chunk).await?;
                if count == 0 {
                    Ok::<_, io::Error>(None)
                } else {
                    chunk.truncate(count);
                    Ok(Some((Bytes::from(chunk), (file, stage))))
                }
            });
            (
                [
                    (header::CONTENT_TYPE, "application/zip".to_owned()),
                    (
                        header::CONTENT_DISPOSITION,
                        format!("attachment; filename=\"{name}-world.zip\""),
                    ),
                    (header::CONTENT_LENGTH, length.to_string()),
                ],
                Body::from_stream(chunks),
            )
                .into_response()
        }
        Err((status, message)) => error(status, message),
    }
}

/// ZIP paths use forward slashes. Reject traversal even when it would resolve inside the
/// staging folder, and Windows path aliases on every platform.
fn safe_zip_path(name: &str) -> Option<PathBuf> {
    let name = name.strip_suffix('/').unwrap_or(name);
    let mut result = PathBuf::new();
    for (depth, part) in name.split('/').enumerate() {
        let stem = part
            .split('.')
            .next()?
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            });
        if depth >= 128
            || part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with(['.', ' '])
            || part.chars().any(|c| {
                c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            })
            || reserved
        {
            return None;
        }
        result.push(part);
    }
    Some(result)
}

fn unpack<R: Read + io::Seek>(input: R, dir: &Path) -> Result<(), Failure> {
    let mut archive = ZipArchive::new(input).map_err(invalid)?;
    if archive.len() > MAX_ENTRIES {
        return Err(invalid("too many ZIP entries"));
    }
    let mut total = 0;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(invalid)?;
        let name = entry.name().map_err(invalid)?;
        let relative = safe_zip_path(&name)
            .filter(|_| entry.enclosed_name().is_some())
            .ok_or_else(|| invalid(format!("unsafe ZIP path {name:?}")))?;
        if entry.is_symlink() {
            return Err(invalid(format!("ZIP contains a symlink: {name:?}")));
        }
        let path = dir.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&path).map_err(invalid)?;
            continue;
        }
        let limit = MAX_UNPACKED - total;
        if entry.size() > limit {
            return Err(invalid("world ZIP unpacks too large"));
        }
        fs::create_dir_all(path.parent().expect("entry has a parent")).map_err(invalid)?;
        // Never overwrite another entry, including case aliases on Windows.
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(invalid)?;
        total += io::copy(&mut entry.by_ref().take(limit + 1), &mut output).map_err(invalid)?;
        if total > MAX_UNPACKED {
            return Err(invalid("world ZIP unpacks too large"));
        }
    }
    Ok(())
}

/// A world ZIP may contain level.dat directly or exactly one containing folder.
fn world_root(dir: &Path) -> Result<PathBuf, Failure> {
    if dir.join("level.dat").is_file() {
        return Ok(dir.to_owned());
    }
    let entries = fs::read_dir(dir)
        .map_err(internal)?
        .collect::<io::Result<Vec<_>>>()
        .map_err(internal)?;
    if let [entry] = entries.as_slice()
        && entry.file_type().map_err(internal)?.is_dir()
        && entry.path().join("level.dat").is_file()
    {
        return Ok(entry.path());
    }
    Err(invalid(
        "world ZIP must contain level.dat at its root or in one containing folder",
    ))
}

fn replace_world(stage: Stage, incoming: &Path, world: &Path) -> Result<(), Failure> {
    let old = stage.0.join("old");
    let had_world = match local_metadata(world) {
        Ok(meta) if meta.is_dir() => true,
        Ok(_) => return Err(conflict("world is not a directory")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => return Err(internal(err)),
    };
    if had_world {
        fs::rename(world, &old).map_err(internal)?;
    }
    if let Err(err) = fs::rename(incoming, world) {
        if had_world && let Err(rollback) = fs::rename(&old, world) {
            let message = format!(
                "world replacement failed: {err}; rollback failed: {rollback}; previous world retained at {}",
                old.display()
            );
            std::mem::forget(stage);
            return Err(internal(message));
        }
        return Err(internal(err));
    }
    Ok(())
}

async fn receive_zip(body: Body, path: &Path) -> Result<(), Failure> {
    let mut file = tokio::fs::File::create(path).await.map_err(internal)?;
    let mut stream = body.into_data_stream();
    let mut total = 0usize;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(invalid)?;
        if chunk.len() > MAX_UPLOAD - total {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                "world ZIP exceeds 2 GiB".into(),
            ));
        }
        total += chunk.len();
        file.write_all(&chunk).await.map_err(internal)?;
    }
    file.flush().await.map_err(internal)
}

async fn import_world(app: Arc<App>, name: String, body: Body) -> Result<(), Failure> {
    let busy = Busy::claim(&name)?;
    let dir = stopped_folder(&app, &name).await?;
    match local_metadata(&dir.join("world")) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(conflict("world is not a directory")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(internal(err)),
    }
    let stage = Stage::new(&app.config.servers_root).map_err(internal)?;
    receive_zip(body, &stage.0.join("upload.zip")).await?;
    // From extraction onward, cancellation of the HTTP request must not drop the server lock.
    tokio::spawn(async move {
        let (stage, incoming) = tokio::task::spawn_blocking(move || {
            let unpacked = stage.0.join("unpacked");
            fs::create_dir(&unpacked).map_err(internal)?;
            let file = fs::File::open(stage.0.join("upload.zip")).map_err(internal)?;
            unpack(file, &unpacked)?;
            let incoming = world_root(&unpacked)?;
            Ok::<_, Failure>((stage, incoming))
        })
        .await
        .map_err(internal)??;
        backups::before_change_claimed(&app, &name, &busy).await?;
        tokio::task::spawn_blocking(move || {
            let _busy = busy;
            replace_world(stage, &incoming, &dir.join("world"))
        })
        .await
        .map_err(internal)?
    })
    .await
    .map_err(internal)?
}

pub async fn import(
    State(app): State<Arc<App>>,
    UrlPath(name): UrlPath<String>,
    body: Body,
) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    match import_world(app, name, body).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err((status, message)) => error(status, message),
    }
}

#[derive(Deserialize)]
pub struct Duplicate {
    name: String,
    #[serde(default)]
    port: Option<u16>,
}

fn copy_tree(source: &Path, dest: &Path) -> io::Result<()> {
    let meta = local_metadata(source)?;
    if meta.is_dir() {
        fs::create_dir_all(dest)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_tree(&entry.path(), &dest.join(entry.file_name()))?;
        }
    } else {
        fs::copy(source, dest)?;
    }
    Ok(())
}

fn copy_optional(source: &Path, dest: &Path) -> io::Result<()> {
    match fs::symlink_metadata(source) {
        Ok(_) => copy_tree(source, dest),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

async fn duplicate_server(app: Arc<App>, source: String, body: Duplicate) -> Result<(), Failure> {
    let _source_busy = Busy::claim(&source)?;
    let _dest_busy = Busy::claim(&body.name)?;
    let dir = app
        .servers
        .folder(&source)
        .await
        .ok_or_else(|| missing(format!("no server named {source}")))?;
    if !local_metadata(&dir).map_err(internal)?.is_dir() {
        return Err(conflict("server folder is not a directory"));
    }
    let dest = app.config.servers_root.join(&body.name);
    match fs::symlink_metadata(&dest) {
        Ok(_) => return Err(conflict(format!("{} already exists", body.name))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(internal(err)),
    }
    let stage = Stage::new(&app.config.servers_root).map_err(internal)?;
    match local_metadata(&dir.join(pumpkin_config::FILE)) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(conflict("pumpkin.toml is not a file")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(internal(err)),
    }
    let mut table = pumpkin_config::read(&dir).await.map_err(internal)?;
    table.remove("seed");
    if let Some(port) = body.port {
        let mut address = pumpkin_config::java_address(&table).map_err(internal)?;
        address.set_port(port);
        pumpkin_config::section(&mut table, &["networking", "java"])
            .insert("address".into(), toml::Value::String(address.to_string()));
    }
    pumpkin_config::write(&stage.0, &table)
        .await
        .map_err(internal)?;
    tokio::task::spawn_blocking(move || {
        let (_source_busy, _dest_busy) = (_source_busy, _dest_busy);
        let config_path = dir.join("server.json");
        local_metadata(&config_path).map_err(internal)?;
        let mut config: serde_json::Value =
            serde_json::from_slice(&fs::read(config_path).map_err(internal)?).map_err(internal)?;
        if let Some(port) = body.port {
            config["port"] = serde_json::Value::from(port);
        }
        let config = serde_json::to_vec_pretty(&config).map_err(internal)?;
        fs::write(stage.0.join("server.json"), &config).map_err(internal)?;
        for item in ["mods", "icon.png"] {
            copy_optional(&dir.join(item), &stage.0.join(item)).map_err(internal)?;
        }
        // Imported servers may have their executable inside their own folder. Preserve
        // such a relative executable, without following paths into other folders.
        let config: crate::servers::ServerFile =
            serde_json::from_slice(&config).map_err(internal)?;
        if config.exe.is_relative()
            && config
                .exe
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
        {
            let first = config.exe.components().find_map(|part| {
                if let Component::Normal(name) = part {
                    Some(name)
                } else {
                    None
                }
            });
            if !first.is_some_and(|part| {
                part.eq_ignore_ascii_case("world") || part.eq_ignore_ascii_case("backups")
            }) {
                let exe = stage.0.join(&config.exe);
                if !exe.exists() && dir.join(&config.exe).is_file() {
                    // Check every ancestor so a redirected folder cannot escape the source.
                    let mut ancestor = dir.clone();
                    for part in config.exe.components() {
                        ancestor.push(part);
                        local_metadata(&ancestor).map_err(internal)?;
                    }
                    fs::create_dir_all(exe.parent().expect("executable has a parent"))
                        .map_err(internal)?;
                    fs::copy(dir.join(&config.exe), exe).map_err(internal)?;
                }
            }
        }
        if dest.exists() {
            return Err(conflict(format!("{} already exists", body.name)));
        }
        match fs::rename(&stage.0, &dest) {
            Ok(()) => Ok(()),
            Err(_) if dest.exists() => Err(conflict(format!("{} already exists", body.name))),
            Err(err) => Err(internal(err)),
        }
    })
    .await
    .map_err(internal)?
}

pub async fn duplicate(
    State(app): State<Arc<App>>,
    UrlPath(name): UrlPath<String>,
    Json(body): Json<Duplicate>,
) -> Response {
    if let Some(response) = bad_name(&name).or_else(|| bad_name(&body.name)) {
        return response;
    }
    if body.port == Some(0) {
        return error(
            StatusCode::BAD_REQUEST,
            "Choose a port from 1 to 65535.".into(),
        );
    }
    match duplicate_server(app, name, body).await {
        Ok(()) => StatusCode::CREATED.into_response(),
        Err((status, message)) => error(status, message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn archive(paths: &[&str]) -> Cursor<Vec<u8>> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for path in paths {
            zip.start_file(*path, SimpleFileOptions::default()).unwrap();
            zip.write_all(b"data").unwrap();
        }
        let mut bytes = zip.finish().unwrap();
        bytes.set_position(0);
        bytes
    }

    #[test]
    fn world_roots_and_missing_level_dat() {
        for (paths, suffix) in [
            (vec!["level.dat", "region/r.0.0.mca"], ""),
            (vec!["save/level.dat", "save/region/r.0.0.mca"], "save"),
        ] {
            let stage = Stage::new(&std::env::temp_dir()).unwrap();
            unpack(archive(&paths), &stage.0).unwrap();
            let expected = if suffix.is_empty() {
                stage.0.clone()
            } else {
                stage.0.join(suffix)
            };
            assert_eq!(world_root(&stage.0).unwrap(), expected);
        }
        let stage = Stage::new(&std::env::temp_dir()).unwrap();
        unpack(archive(&["save/region/r.0.0.mca"]), &stage.0).unwrap();
        assert_eq!(world_root(&stage.0).unwrap_err().0, StatusCode::BAD_REQUEST);
    }

    #[test]
    fn rejects_traversal_and_windows_aliases() {
        for path in [
            "../escape",
            "save/../level.dat",
            "/level.dat",
            "C:/level.dat",
            "save\\..\\level.dat",
            "save/level.dat:stream",
            "save/CON",
            "save/COM¹.txt",
            "save/CONIN$",
            "save/.. /escape",
        ] {
            assert!(safe_zip_path(path).is_none(), "{path}");
        }
        let stage = Stage::new(&std::env::temp_dir()).unwrap();
        let dir = stage.0.join("unpacked");
        fs::create_dir(&dir).unwrap();
        assert_eq!(
            unpack(archive(&["../escape"]), &dir).unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
        assert!(!stage.0.join("escape").exists());
    }

    #[test]
    fn export_and_replace_world() {
        let root = Stage::new(&std::env::temp_dir()).unwrap();
        let world = root.0.join("world");
        fs::create_dir(&world).unwrap();
        fs::write(world.join("level.dat"), b"old").unwrap();
        let zip = root.0.join("world.zip");
        export_zip(&world, &zip).unwrap();
        let mut archive = ZipArchive::new(fs::File::open(zip).unwrap()).unwrap();
        assert_eq!(archive.by_name("level.dat").unwrap().size(), 3);
        let stage = Stage::new(&root.0).unwrap();
        let incoming = stage.0.join("incoming");
        fs::create_dir(&incoming).unwrap();
        fs::write(incoming.join("level.dat"), b"new").unwrap();
        replace_world(stage, &incoming, &world).unwrap();
        assert_eq!(fs::read(world.join("level.dat")).unwrap(), b"new");
    }

    fn test_app(root: &Path) -> Arc<App> {
        let config = crate::config::Config {
            owner: None,
            port: 0,
            servers_root: root.to_owned(),
            find_in: Vec::new(),
        };
        Arc::new(App {
            servers: crate::servers::Servers::new(root.to_owned(), Vec::new()),
            auth: crate::auth::Auth::new(None),
            config,
        })
    }

    #[tokio::test]
    async fn duplicate_keeps_setup_but_not_world_or_seed() {
        let root = Stage::new(&std::env::temp_dir()).unwrap();
        let source = root.0.join("world-files-original");
        fs::create_dir_all(source.join("world")).unwrap();
        fs::create_dir_all(source.join("backups")).unwrap();
        fs::create_dir_all(source.join("mods")).unwrap();
        fs::write(
            source.join("server.json"),
            br#"{"exe":"pack.exe","port":25565,"args":["--example"],"future_field":true}"#,
        )
        .unwrap();
        fs::write(source.join("pack.exe"), b"executable").unwrap();
        fs::write(source.join("world/level.dat"), b"world").unwrap();
        fs::write(source.join("backups/old"), b"backup").unwrap();
        fs::write(source.join("mods/test.mmc"), b"mod").unwrap();
        fs::write(source.join("icon.png"), b"icon").unwrap();
        pumpkin_config::defaults(
            &source,
            Some(25565),
            Some("original seed"),
            &Default::default(),
        )
        .await
        .unwrap();
        let app = test_app(&root.0);
        let body = || Duplicate {
            name: "world-files-copy".into(),
            port: Some(25566),
        };
        duplicate_server(app.clone(), "world-files-original".into(), body())
            .await
            .unwrap();
        let dest = root.0.join("world-files-copy");
        assert!(!dest.join("world").exists());
        assert!(!dest.join("backups").exists());
        assert_eq!(fs::read(dest.join("pack.exe")).unwrap(), b"executable");
        assert_eq!(fs::read(dest.join("mods/test.mmc")).unwrap(), b"mod");
        assert_eq!(fs::read(dest.join("icon.png")).unwrap(), b"icon");
        let config: serde_json::Value =
            serde_json::from_slice(&fs::read(dest.join("server.json")).unwrap()).unwrap();
        assert_eq!(config["port"], 25566);
        assert_eq!(config["args"][0], "--example");
        assert_eq!(config["future_field"], true);
        let table = pumpkin_config::read(&dest).await.unwrap();
        assert!(!table.contains_key("seed"));
        assert_eq!(pumpkin_config::java_address(&table).unwrap().port(), 25566);
        assert_eq!(
            duplicate_server(app, "world-files-original".into(), body())
                .await
                .unwrap_err()
                .0,
            StatusCode::CONFLICT
        );
    }

    #[tokio::test]
    async fn invalid_import_does_not_replace_world() {
        let root = Stage::new(&std::env::temp_dir()).unwrap();
        let source = root.0.join("world-files-import");
        fs::create_dir_all(source.join("world")).unwrap();
        fs::write(source.join("server.json"), br#"{"exe":"pack.exe"}"#).unwrap();
        fs::write(source.join("world/level.dat"), b"old").unwrap();
        let app = test_app(&root.0);
        let body = Body::from(archive(&["region/r.0.0.mca"]).into_inner());
        assert_eq!(
            import_world(app, "world-files-import".into(), body)
                .await
                .unwrap_err()
                .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(fs::read(source.join("world/level.dat")).unwrap(), b"old");
    }
}
