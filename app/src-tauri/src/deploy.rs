//! Deploying a pack build (a `moddedmc-pack` output folder) to a server: zip it, upload it to
//! the device's agent once, then point the server at it.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::{agent, devices::Tunnels, store::Store};

#[derive(Serialize)]
pub struct Build {
    /// `<pack>-<first 12 of the build key>`: the same build always gets the same id.
    id: String,
    pack: String,
    version: String,
    path: String,
}

/// One entry of the agent's `/v1/builds`.
#[derive(Deserialize)]
struct Uploaded {
    id: String,
}

/// Reads a build folder: `pack.lock`, `.build-key` and the pack server must be there.
pub(crate) fn read_build(dir: &Path) -> Result<Build, String> {
    let not_a_build = || format!("{} isn't a pack build folder.", dir.display());
    let lock = std::fs::read_to_string(dir.join("pack.lock")).map_err(|_| not_a_build())?;
    let lock: toml::Table = lock.parse().map_err(|_| not_a_build())?;
    let pack = lock
        .get("pack")
        .and_then(toml::Value::as_table)
        .ok_or_else(not_a_build)?;
    let field = |k: &str| pack.get(k).and_then(toml::Value::as_str).map(str::to_owned);
    let (Some(id), Some(version)) = (field("id"), field("version")) else {
        return Err(not_a_build());
    };
    let key = std::fs::read_to_string(dir.join(".build-key")).map_err(|_| not_a_build())?;
    let key: String = key.trim().chars().take(12).collect();
    if key.len() < 12 || !key.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(not_a_build());
    }
    // The server binary has an .exe suffix only in Windows builds.
    let server = format!("pack-{id}");
    if ![server.clone(), format!("{server}.exe")]
        .iter()
        .any(|name| dir.join(name).is_file())
    {
        return Err(format!("{} has no {server} server binary.", dir.display()));
    }
    Ok(Build {
        id: format!("{id}-{key}"),
        pack: id,
        version,
        path: dir.to_string_lossy().into_owned(),
    })
}

#[tauri::command]
pub fn build_inspect(path: String) -> Result<Build, String> {
    read_build(&PathBuf::from(path))
}

/// Reject links before reading or descending into an archive entry.
fn archive_metadata(path: &Path) -> Result<fs::Metadata, String> {
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    let linked = metadata.file_type().is_symlink();
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT also covers junctions.
        linked || metadata.file_attributes() & 0x400 != 0
    };
    if linked {
        return Err(format!(
            "Build contains a link or reparse point: {}",
            path.display()
        ));
    }
    Ok(metadata)
}

fn zip_dir(dir: &Path) -> Result<Vec<u8>, String> {
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        if !archive_metadata(&current)?.is_dir() {
            return Err(format!("Not a build directory: {}", current.display()));
        }
        let entries = std::fs::read_dir(&current).map_err(|e| e.to_string())?;
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let metadata = archive_metadata(&path)?;
            if metadata.is_dir() {
                stack.push(path);
                continue;
            }
            if !metadata.is_file() {
                return Err(format!("Not a regular build file: {}", path.display()));
            }
            let relative = path
                .strip_prefix(dir)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            out.start_file(relative, options)
                .map_err(|e| e.to_string())?;
            out.write_all(&bytes).map_err(|e| e.to_string())?;
        }
    }
    out.finish()
        .map(std::io::Cursor::into_inner)
        .map_err(|e| e.to_string())
}

/// Uploads the build if the device doesn't have it yet, then deploys it to the server.
#[tauri::command]
pub async fn deploy(
    store: State<'_, Store>,
    tunnels: State<'_, Tunnels>,
    device: String,
    server: String,
    path: String,
) -> Result<Build, String> {
    if server.contains(['/', '\\', '?', '#']) {
        return Err("bad server name".into());
    }
    let dir = PathBuf::from(&path);
    let build = read_build(&dir)?;
    let (endpoint, name) = agent::endpoint(&store, &tunnels, &device).await?;
    let unreachable = |_| format!("Can't reach {name}. Is the agent running there?");

    // The id hashes the pack's lock and target, so a listed id is this exact build.
    let uploaded = match agent::http()
        .get(format!("http://{endpoint}/v1/builds"))
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => response
            .json::<Vec<Uploaded>>()
            .await
            .is_ok_and(|builds| builds.iter().any(|uploaded| uploaded.id == build.id)),
        _ => false,
    };
    if !uploaded {
        let zipped = tauri::async_runtime::spawn_blocking(move || zip_dir(&dir))
            .await
            .map_err(|e| e.to_string())??;
        let response = agent::http()
            .post(format!("http://{endpoint}/v1/builds/{}", build.id))
            .timeout(Duration::from_secs(600))
            .body(zipped)
            .send()
            .await
            .map_err(unreachable)?;
        if !response.status().is_success() {
            return Err(response.text().await.unwrap_or_default());
        }
    }

    let response = agent::http()
        .post(format!("http://{endpoint}/v1/servers/{server}/deploy"))
        // The agent backs the server up before replacing its mods.
        .timeout(agent::BACKUP_TIMEOUT)
        .json(&serde_json::json!({ "build": build.id }))
        .send()
        .await
        .map_err(unreachable)?;
    if !response.status().is_success() {
        return Err(response.text().await.unwrap_or_default());
    }
    Ok(build)
}

/// Uploads one drop-in mod (`.mmc`) into a stopped server's `mods/`.
#[tauri::command]
pub async fn mod_upload(
    store: State<'_, Store>,
    tunnels: State<'_, Tunnels>,
    device: String,
    server: String,
    path: String,
) -> Result<(), String> {
    if server.contains(['/', '\\', '?', '#']) {
        return Err("bad server name".into());
    }
    let path = PathBuf::from(path);
    let file = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .filter(|f| f.ends_with(".mmc"))
        .ok_or("Pick a .mmc file.")?;
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| format!("Can't read {}: {e}", path.display()))?;
    put_mod(&store, &tunnels, &device, &server, &file, bytes).await
}

/// Puts `bytes` as `mods/<file>` on a stopped server.
pub async fn put_mod(
    store: &Store,
    tunnels: &Tunnels,
    device: &str,
    server: &str,
    file: &str,
    bytes: Vec<u8>,
) -> Result<(), String> {
    if server.contains(['/', '\\', '?', '#']) || file.contains(['/', '\\', '?', '#']) {
        return Err("bad server or file name".into());
    }
    let (endpoint, name) = agent::endpoint(store, tunnels, device).await?;
    // Each segment is percent-encoded once, so a literal "%20" in a file name stays literal.
    let mut url = reqwest::Url::parse(&format!("http://{endpoint}/")).map_err(|e| e.to_string())?;
    url.path_segments_mut()
        .map_err(|()| "bad device endpoint".to_string())?
        .pop_if_empty()
        .extend(["v1", "servers", server, "mods", file]);
    let response = agent::http()
        .put(url)
        // The agent backs the server up before adding the mod.
        .timeout(agent::BACKUP_TIMEOUT)
        .body(bytes)
        .send()
        .await
        .map_err(|_| format!("Can't reach {name}. Is the agent running there?"))?;
    if !response.status().is_success() {
        return Err(response.text().await.unwrap_or_default());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn a_build_needs_its_server_binary() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("pack.lock"),
            "[pack]\nid = \"example\"\nversion = \"1\"\n",
        )
        .unwrap();
        fs::write(dir.path().join(".build-key"), "0123456789abcdef").unwrap();
        assert!(read_build(dir.path()).is_err_and(|e| e.contains("pack-example")));
        fs::write(dir.path().join("pack-example"), b"elf").unwrap();
        assert_eq!(read_build(dir.path()).unwrap().id, "example-0123456789ab");
    }

    #[test]
    fn archives_regular_nested_files_and_skips_hidden_entries() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("mods")).unwrap();
        fs::write(root.path().join("mods/example.mmc"), b"mod").unwrap();
        fs::write(root.path().join(".build-key"), b"hidden").unwrap();
        let bytes = zip_dir(root.path()).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(archive.len(), 1);
        let mut contents = Vec::new();
        archive
            .by_name("mods/example.mmc")
            .unwrap()
            .read_to_end(&mut contents)
            .unwrap();
        assert_eq!(contents, b"mod");
    }

    #[cfg(unix)]
    #[test]
    fn rejects_file_and_directory_links() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let build = root.path().join("build");
        fs::create_dir(&build).unwrap();
        let outside = root.path().join("outside");
        fs::write(&outside, b"outside").unwrap();
        let link = build.join("link");
        symlink(&outside, &link).unwrap();
        assert!(zip_dir(&build).unwrap_err().contains("link"));
        fs::remove_file(&link).unwrap();
        symlink(root.path(), &link).unwrap();
        assert!(zip_dir(&build).unwrap_err().contains("link"));
        assert!(zip_dir(&link).unwrap_err().contains("link"));
    }

    #[cfg(windows)]
    #[test]
    fn rejects_directory_junctions() {
        let root = tempfile::tempdir().unwrap();
        let build = root.path().join("build");
        let outside = root.path().join("outside");
        fs::create_dir(&build).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("private.txt"), b"outside").unwrap();
        let junction = build.join("junction");
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&junction)
            .arg(&outside)
            .status()
            .unwrap();
        assert!(status.success());
        let result = zip_dir(&build);
        let root_result = zip_dir(&junction);
        fs::remove_dir(&junction).unwrap();
        assert!(result.unwrap_err().contains("reparse point"));
        assert!(root_result.unwrap_err().contains("reparse point"));
    }
}
