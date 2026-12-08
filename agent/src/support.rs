//! A deliberately narrow, sanitized diagnostic export.
use std::{
    fs,
    io::{self, Cursor, Read, Write},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use axum::{
    extract::{Path as UrlPath, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};

use crate::{
    App,
    servers::{bad_name, error},
};

const REDACTED: &str = "[redacted]";
const MAX_FILE: u64 = 64 * 1024 * 1024;

fn sensitive(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    [
        "secret",
        "password",
        "passwd",
        "token",
        "authorization",
        "credential",
        "api_key",
        "api-key",
        "api key",
        "apikey",
        "access_key",
        "private_key",
        "private-key",
        "private key",
        "agent-key",
        "agent key",
        "content_key",
        "identity_key",
        "bearer",
        "playit",
    ]
    .iter()
    .any(|word| key.contains(word))
}

fn scrub_json(value: &mut serde_json::Value, secrets: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                // Launch arguments are arbitrary strings, including unlabelled credentials.
                if key == "args" && value.is_array() {
                    collect_json(value, secrets);
                    if let Some(args) = value.as_array_mut() {
                        for arg in args {
                            *arg = REDACTED.into();
                        }
                    }
                } else if sensitive(key) || key == "args" {
                    collect_json(value, secrets);
                    *value = REDACTED.into();
                } else {
                    scrub_json(value, secrets);
                }
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                scrub_json(value, secrets);
            }
        }
        _ => {}
    }
}

fn collect_json(value: &serde_json::Value, secrets: &mut Vec<String>) {
    match value {
        serde_json::Value::String(s) if !s.is_empty() => {
            secrets.push(s.clone());
            if let Some((key, value)) = s.split_once('=')
                && sensitive(key)
                && !value.is_empty()
            {
                secrets.push(value.to_owned());
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                collect_json(value, secrets);
            }
        }
        serde_json::Value::Object(map) => {
            for value in map.values() {
                collect_json(value, secrets);
            }
        }
        _ => {}
    }
}

fn scrub_toml(value: &mut toml::Value, secrets: &mut Vec<String>) {
    match value {
        toml::Value::Table(map) => {
            for (key, value) in map {
                if sensitive(key) {
                    if let Ok(json) = serde_json::to_value(&*value) {
                        collect_json(&json, secrets);
                    }
                    *value = toml::Value::String(REDACTED.into());
                } else {
                    scrub_toml(value, secrets);
                }
            }
        }
        toml::Value::Array(values) => {
            for value in values {
                scrub_toml(value, secrets);
            }
        }
        _ => {}
    }
}

fn contains_secret(text: &str, secrets: &[String]) -> bool {
    secrets.iter().any(|secret| text.contains(secret))
}

fn mask_json(value: &mut serde_json::Value, secrets: &[String]) {
    match value {
        serde_json::Value::String(text) if contains_secret(text, secrets) => {
            *text = REDACTED.into();
        }
        serde_json::Value::Object(map) => {
            for value in map.values_mut() {
                mask_json(value, secrets);
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                mask_json(value, secrets);
            }
        }
        _ => {}
    }
}

fn mask_toml(value: &mut toml::Value, secrets: &[String]) {
    match value {
        toml::Value::String(text) if contains_secret(text, secrets) => {
            *text = REDACTED.into();
        }
        toml::Value::Table(map) => {
            for (_, value) in map {
                mask_toml(value, secrets);
            }
        }
        toml::Value::Array(values) => {
            for value in values {
                mask_toml(value, secrets);
            }
        }
        _ => {}
    }
}

fn scrub_lines(text: &str, secrets: &[String]) -> String {
    text.lines()
        .map(|line| {
            if sensitive(line) || contains_secret(line, secrets) {
                REDACTED
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// Only ordinary files/directories at the requested relative path are eligible. Canonical
// comparison also rejects Windows junctions and prevents following links into agent storage.
fn local(dir: &Path, relative: &Path) -> io::Result<Option<PathBuf>> {
    let mut path = dir.to_owned();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Ok(None);
        };
        path.push(part);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        let canonical = fs::canonicalize(&path)?;
        if metadata.file_type().is_symlink()
            || !(canonical == path
                || cfg!(windows)
                    && canonical
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&path.to_string_lossy()))
        {
            return Ok(None);
        }
        path = canonical;
    }
    Ok(Some(path))
}

fn read(dir: &Path, relative: &Path) -> io::Result<Option<String>> {
    let Some(path) = local(dir, relative)? else {
        return Ok(None);
    };
    if !path.is_file() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(io::Error::other("diagnostic file exceeds 64 MiB"));
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

fn newest_crash(dir: &Path) -> io::Result<Option<PathBuf>> {
    let Some(crashes) = local(dir, Path::new("crash-reports"))? else {
        return Ok(None);
    };
    let mut latest = None;
    for entry in fs::read_dir(crashes)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("crash-") || !name.ends_with(".txt") || !entry.file_type()?.is_file() {
            continue;
        }
        let candidate = (
            entry.metadata()?.modified()?,
            PathBuf::from("crash-reports").join(entry.file_name()),
        );
        if latest.as_ref().is_none_or(|old| &candidate > old) {
            latest = Some(candidate);
        }
    }
    Ok(latest.map(|(_, path)| path))
}

fn mods(dir: &Path) -> io::Result<String> {
    let Some(mods) = local(dir, Path::new("mods"))? else {
        return Ok(String::new());
    };
    let mut lines = Vec::new();
    for entry in fs::read_dir(mods)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            lines.push(format!(
                "{:?}\t{} bytes",
                entry.file_name(),
                entry.metadata()?.len()
            ));
        }
    }
    lines.sort();
    Ok(lines.join("\n"))
}

struct Bundle {
    log: String,
    crash: Option<(String, String)>,
    server: String,
    pumpkin: String,
    mods: String,
}

impl Bundle {
    fn collect(dir: &Path, backlog: &[String], mut secrets: Vec<String>) -> io::Result<Self> {
        // Parse before exporting: malformed configuration must not leak raw values or comments.
        let server = read(dir, Path::new("server.json"))?
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .map(|mut value| {
                scrub_json(&mut value, &mut secrets);
                value
            });
        let mut log_name = "latest.log".to_owned();
        let pumpkin = read(dir, Path::new("pumpkin.toml"))?
            .and_then(|text| text.parse::<toml::Table>().ok().map(toml::Value::Table))
            .map(|mut value| {
                if let Some(file) = value
                    .get("logging")
                    .and_then(|v| v.get("file"))
                    .and_then(toml::Value::as_str)
                {
                    let path = Path::new(file);
                    // A custom log must still be a plain filename in logs/.
                    if matches!(path.components().next(), Some(Component::Normal(_)))
                        && path.components().count() == 1
                        && file.ends_with(".log")
                        && !sensitive(file)
                    {
                        log_name = file.to_owned();
                    }
                }
                scrub_toml(&mut value, &mut secrets);
                value
            });
        let server = server
            .map(|mut value| {
                mask_json(&mut value, &secrets);
                serde_json::to_string_pretty(&value).unwrap_or_default()
            })
            .unwrap_or_else(|| "Configuration unavailable or invalid.".into());
        let pumpkin = pumpkin
            .map(|mut value| {
                mask_toml(&mut value, &secrets);
                toml::to_string_pretty(&value).unwrap_or_default()
            })
            .unwrap_or_else(|| "Configuration unavailable or invalid.".into());
        let log =
            read(dir, &Path::new("logs").join(log_name))?.unwrap_or_else(|| backlog.join("\n"));
        let crash = match newest_crash(dir)? {
            Some(path) => read(dir, &path)?.map(|text| {
                (
                    if contains_secret(&path.to_string_lossy(), &secrets)
                        || sensitive(&path.to_string_lossy())
                    {
                        "crash-reports/crash.txt".into()
                    } else {
                        path.to_string_lossy().replace('\\', "/")
                    },
                    scrub_lines(&text, &secrets),
                )
            }),
            None => None,
        };
        Ok(Self {
            log: scrub_lines(&log, &secrets),
            crash,
            server,
            pumpkin,
            mods: scrub_lines(&mods(dir)?, &secrets),
        })
    }

    fn text(&self) -> String {
        let lines: Vec<_> = self.log.lines().collect();
        let log = lines[lines.len().saturating_sub(300)..].join("\n");
        let crash = self.crash.as_ref().map_or_else(
            || "No crash report.".into(),
            |(name, text)| {
                format!(
                    "{name}\n{}",
                    text.lines().take(200).collect::<Vec<_>>().join("\n")
                )
            },
        );
        format!(
            "=== latest.log (last 300 lines) ===\n{log}\n\n=== crash report (first 200 lines) ===\n{crash}\n\n=== mods.txt ===\n{}\n\n=== server.json ===\n{}\n\n=== pumpkin.toml ===\n{}\n",
            self.mods, self.server, self.pumpkin
        )
    }

    fn zip(&self) -> io::Result<Vec<u8>> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let mut files = vec![
            ("logs/latest.log", self.log.as_str()),
            ("mods.txt", self.mods.as_str()),
            ("server.json", self.server.as_str()),
            ("pumpkin.toml", self.pumpkin.as_str()),
        ];
        if let Some((name, text)) = &self.crash {
            files.push((name, text));
        }
        for (name, text) in files {
            zip.start_file(name, options)?;
            zip.write_all(text.as_bytes())?;
        }
        Ok(zip.finish()?.into_inner())
    }
}

async fn export(app: Arc<App>, name: String, archive: bool) -> Response {
    if let Some(response) = bad_name(&name) {
        return response;
    }
    let Some(folder) = app.servers.folder(&name).await else {
        return error(StatusCode::NOT_FOUND, format!("no server named {name}"));
    };
    let backlog = app.servers.backlog(&name).await.unwrap_or_default();
    let secrets = crate::playit::support_secret().await.into_iter().collect();
    let result = tokio::task::spawn_blocking(move || {
        let root = fs::canonicalize(
            folder
                .parent()
                .ok_or_else(|| io::Error::other("missing server root"))?,
        )?;
        let dir = local(&root, Path::new(&name))?
            .ok_or_else(|| io::Error::other("linked server folder"))?;
        let bundle = Bundle::collect(&dir, &backlog, secrets)?;
        if archive {
            bundle.zip()
        } else {
            Ok(bundle.text().into_bytes())
        }
    })
    .await;
    match result {
        Ok(Ok(bytes)) => {
            let (mime, filename) = if archive {
                ("application/zip", "attachment; filename=support.zip")
            } else {
                (
                    "text/plain; charset=utf-8",
                    "attachment; filename=support.txt",
                )
            };
            (
                [
                    (header::CONTENT_TYPE, mime),
                    (header::CONTENT_DISPOSITION, filename),
                ],
                bytes,
            )
                .into_response()
        }
        _ => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not assemble support bundle".into(),
        ),
    }
}

pub async fn zip(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    export(app, name, true).await
}

pub async fn text(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Response {
    export(app, name, false).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_filters_files_and_secrets_and_limits_text() {
        let dir = std::env::temp_dir().join(format!("agent-support-{}", std::process::id()));
        fs::create_dir_all(dir.join("logs")).unwrap();
        fs::create_dir_all(dir.join("crash-reports")).unwrap();
        fs::create_dir_all(dir.join("mods")).unwrap();
        fs::create_dir_all(dir.join("world")).unwrap();
        fs::write(dir.join("world/level.dat"), "world-private").unwrap();
        fs::write(dir.join("playit.toml"), "playit-private").unwrap();
        fs::write(dir.join("mods/example.jar"), "abc").unwrap();
        fs::write(dir.join("server.json"), r#"{"exe":"server","port":25565,"args":["arg-private"],"nested":{"password":"json-private","other":"toml-private"},"pack":"bare-private"}"#).unwrap();
        fs::write(
            dir.join("pumpkin.toml"),
            "[networking.management]\nsecret = 'toml-private'\nenabled = true\n",
        )
        .unwrap();
        let log = (0..350)
            .map(|n| format!("log-line-{n:03}"))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(
            dir.join("logs/latest.log"),
            format!("{log}\nplayit key: hidden-private\njson-private\ntoml-private\narg-private\nbare-private"),
        )
        .unwrap();
        let crash = (0..250)
            .map(|n| format!("crash-line-{n:03}"))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(dir.join("crash-reports/crash-old.txt"), "old-crash").unwrap();
        fs::write(dir.join("crash-reports/crash-new.txt"), &crash).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(dir.join("crash-reports/crash-new.txt"))
            .unwrap()
            .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(2))
            .unwrap();
        let bundle = Bundle::collect(
            &fs::canonicalize(&dir).unwrap(),
            &[],
            vec!["bare-private".into()],
        )
        .unwrap();
        let text = bundle.text();
        assert!(text.contains("log-line-349") && !text.contains("log-line-000"));
        assert!(text.contains("crash-line-199") && !text.contains("crash-line-200"));
        assert!(text.contains("example.jar") && text.contains("3 bytes"));
        assert!(text.contains("25565") && text.contains("enabled = true"));
        assert!(!text.contains("private") && !text.contains("old-crash"));
        let mut archive = zip::ZipArchive::new(Cursor::new(bundle.zip().unwrap())).unwrap();
        assert_eq!(archive.len(), 5);
        let mut log = String::new();
        archive
            .by_name("logs/latest.log")
            .unwrap()
            .read_to_string(&mut log)
            .unwrap();
        assert!(log.contains("log-line-000") && !log.contains("private"));
        assert!(archive.by_name("crash-reports/crash-new.txt").is_ok());
        assert!(archive.by_name("world/level.dat").is_err());
        assert!(archive.by_name("playit.toml").is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
