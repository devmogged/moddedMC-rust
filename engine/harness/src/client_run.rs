use std::{
    fmt::Write as _,
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

const KEEP_RUNS: usize = 3;
const SLOT_FILE: &str = "moddedmc-harness-client-slot.lock";

/// The lock is held by the OS, so a dead harness cannot leave a stale lock.
/// All graphical adapters must use this same slot.
pub struct ClientSlot {
    _file: File,
}

impl ClientSlot {
    pub fn acquire() -> Result<Self, String> {
        #[cfg(windows)]
        let root = PathBuf::from(std::env::var_os("PUBLIC").ok_or("PUBLIC is not set")?);
        #[cfg(not(windows))]
        let root = PathBuf::from("/tmp");
        let slots = configured_slot_count();
        let wait = std::env::var_os("MMC_CLIENT_WAIT").is_some_and(|value| value == "block");
        Self::acquire_in(&root, slots, wait)
    }

    fn acquire_in(root: &Path, slots: usize, wait: bool) -> Result<Self, String> {
        let slots = slots.clamp(1, 16);
        if slots == 1 {
            return Self::acquire_single(&root.join(SLOT_FILE), wait);
        }
        loop {
            for index in 0..slots {
                let path = slot_path(root, index);
                match Self::try_acquire_at(&path) {
                    Ok(Some(slot)) => return Ok(slot),
                    Ok(None) => {}
                    Err(error) => return Err(error),
                }
            }
            if !wait {
                return Err("graphical client slot is occupied".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    fn acquire_single(path: &Path, wait: bool) -> Result<Self, String> {
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(|error| format!("opening client slot {}: {error}", path.display()))?;
        // MMC_CLIENT_WAIT=block queues for the slot instead of reporting it busy, so a run
        // started in the background takes the slot as soon as the previous one releases it.
        let locked = if wait {
            file.lock().map_err(TryLockError::Error)
        } else {
            file.try_lock()
        };
        match locked {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err("graphical client slot is occupied".into()),
            Err(TryLockError::Error(error)) => {
                Err(format!("locking client slot {}: {error}", path.display()))
            }
        }
    }

    fn try_acquire_at(path: &Path) -> Result<Option<Self>, String> {
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(|error| format!("opening client slot {}: {error}", path.display()))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => {
                Err(format!("locking client slot {}: {error}", path.display()))
            }
        }
    }
}

fn slot_path(root: &Path, index: usize) -> PathBuf {
    if index == 0 {
        root.join(SLOT_FILE)
    } else {
        root.join(format!("moddedmc-harness-client-slot-{index}.lock"))
    }
}

fn configured_slot_count() -> usize {
    // Headless Linux Xvfb runs each own an isolated display, Openbox instance,
    // RunDir, and token, so MMC_CLIENT_SLOTS=N allows parallel client checks.
    #[cfg(target_os = "linux")]
    {
        std::env::var("MMC_CLIENT_SLOTS")
            .ok()
            .and_then(|value| value.trim().parse::<usize>().ok())
            .map_or(1, |value| value.clamp(1, 16))
    }
    #[cfg(not(target_os = "linux"))]
    {
        1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Status {
    Pass,
    Fail,
    Blocked,
    NotRun,
    ManualReview,
}

impl Status {
    #[must_use]
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::Pass => 0,
            Self::Fail => 1,
            Self::Blocked | Self::NotRun | Self::ManualReview => 2,
        }
    }

    const fn priority(self) -> u8 {
        match self {
            Self::Pass => 0,
            Self::ManualReview => 1,
            Self::NotRun => 2,
            Self::Blocked => 3,
            Self::Fail => 4,
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Metrics {
    pub frames: Option<u64>,
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    pub p99_ms: Option<f64>,
    pub fps: Option<f64>,
    pub heap_used_bytes: Option<u64>,
    pub heap_committed_bytes: Option<u64>,
    pub heap_max_bytes: Option<u64>,
    pub process_ram_bytes: Option<u64>,
    /// Percentage of total logical CPU capacity during the sampling interval.
    pub process_cpu_percent: Option<f64>,
    /// Device-wide GPU/VRAM counters; not attributed to the client JVM.
    pub gpus: Option<Vec<crate::client_process::GpuMetrics>>,
}

#[derive(Debug, Serialize)]
pub struct StepReport {
    pub line: usize,
    pub step: String,
    pub status: Status,
    pub detail: Option<String>,
    pub elapsed_ms: u64,
    pub result: Option<serde_json::Value>,
    pub artifacts: Vec<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct ClientReport {
    pub scenario: PathBuf,
    pub directory: PathBuf,
    pub status: Status,
    pub error: Option<String>,
    pub steps: Vec<StepReport>,
    pub artifacts: Vec<PathBuf>,
    pub metrics: Metrics,
    /// A warm JVM is a diagnostic, never an independent stock qualification.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

impl ClientReport {
    #[must_use]
    pub fn new(scenario: PathBuf, directory: PathBuf) -> Self {
        Self {
            scenario,
            directory,
            status: Status::NotRun,
            error: None,
            steps: Vec::new(),
            artifacts: Vec::new(),
            metrics: Metrics::default(),
            diagnostic: None,
        }
    }

    pub fn finalize(&mut self) {
        let status = self
            .steps
            .iter()
            .map(|step| step.status)
            .max_by_key(|status| status.priority())
            .unwrap_or(Status::NotRun);
        self.status = if self.error.is_some() && status != Status::Fail {
            Status::Blocked
        } else if self.diagnostic.is_some() && status == Status::Pass {
            Status::ManualReview
        } else {
            status
        };
    }

    pub fn save(&self) -> Result<(), String> {
        let directory = &self.directory;
        // tempfile's Windows rename needs extended paths to publish a report for a deep run.
        #[cfg(windows)]
        let directory = &directory
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let mut file =
            tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
        serde_json::to_writer_pretty(file.as_file_mut(), self)
            .map_err(|error| error.to_string())?;
        file.persist(directory.join("report.json"))
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

/// The artifact directory lives in target; the launcher's isolated run lives
/// in cache. The launcher must create its own new directory.
pub struct RunArtifacts {
    pub directory: PathBuf,
    pub client_directory: PathBuf,
    scenario_root: PathBuf,
}

impl RunArtifacts {
    pub fn new(scenario: &Path, target_root: &Path, cache_root: &Path) -> Result<Self, String> {
        let scenario = scenario.canonicalize().map_err(|error| error.to_string())?;
        // Keep the generated components short enough for the Windows Java
        // launcher (which cannot open relative @argfiles past MAX_PATH).
        // A 128-bit scenario key and a full random UUID retain isolation.
        let mut key = String::with_capacity(32);
        for byte in &Sha256::digest(scenario.as_os_str().as_encoded_bytes())[..16] {
            write!(key, "{byte:02x}").map_err(|error| error.to_string())?;
        }
        let scenario_root = target_root.join(&key);
        fs::create_dir_all(&scenario_root).map_err(|error| error.to_string())?;
        fs::create_dir_all(cache_root).map_err(|error| error.to_string())?;
        // Keep ordinary absolute paths for the PowerShell launcher.
        let scenario_root =
            std::path::absolute(scenario_root).map_err(|error| error.to_string())?;
        let cache_root = std::path::absolute(cache_root).map_err(|error| error.to_string())?;
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_millis();
        let id = format!("run-{timestamp:016x}-{}", Uuid::new_v4().simple());
        let directory = scenario_root.join(&id);
        let client_directory = cache_root.join(&id);
        fs::create_dir(&directory).map_err(|error| error.to_string())?;
        Ok(Self {
            directory,
            client_directory,
            scenario_root,
        })
    }

    /// Collect only known artifact paths after the owned client has exited.
    /// Missing files are normal on a launcher failure. Do not follow links.
    pub fn collect_client(&self) -> Result<Vec<PathBuf>, String> {
        self.collect_client_from(&self.client_directory)
    }

    pub fn collect_client_from(&self, client_directory: &Path) -> Result<Vec<PathBuf>, String> {
        self.collect_client_paths(
            client_directory,
            &[
                "game/logs/latest.log",
                "game/logs/debug.log",
                "game/crash-reports",
                "screenshots",
            ],
            Path::new("client"),
        )
    }

    fn collect_client_paths(
        &self,
        client_directory: &Path,
        paths: &[&str],
        destination_root: &Path,
    ) -> Result<Vec<PathBuf>, String> {
        let mut artifacts = Vec::new();
        for &relative in paths {
            if !plain_path(client_directory, Path::new(relative))
                .map_err(|error| error.to_string())?
            {
                continue;
            }
            let source = client_directory.join(relative);
            let destination = self.directory.join(destination_root).join(relative);
            copy_artifacts(&source, &destination, &self.directory, &mut artifacts)
                .map_err(|error| format!("collecting {}: {error}", source.display()))?;
        }
        artifacts.sort();
        Ok(artifacts)
    }

    /// The screenshots are complete wire receipts from this case. Do not copy
    /// a live JVM's cumulative logs into what looks like this case's evidence.
    pub fn collect_warm_screenshots(
        &self,
        client_directory: &Path,
    ) -> Result<Vec<PathBuf>, String> {
        self.collect_client_paths(client_directory, &["screenshots"], Path::new("client"))
    }

    /// Collect cumulative diagnostics only once the shared JVM is stopped.
    /// The separate prefix makes their session-wide scope explicit.
    pub fn collect_warm_session(
        &self,
        client_directory: &Path,
        launcher_log: &Path,
    ) -> Result<Vec<PathBuf>, String> {
        let mut artifacts = self.collect_client_paths(
            client_directory,
            &["game/logs/latest.log", "game/logs/debug.log", "game/crash-reports"],
            Path::new("client/warm-session"),
        )?;
        let parent = launcher_log.parent().ok_or("invalid warm launcher log")?;
        let name = launcher_log.file_name().ok_or("invalid warm launcher log")?;
        if !plain_path(parent, Path::new(name)).map_err(|error| error.to_string())?
            || !fs::symlink_metadata(launcher_log)
                .map_err(|error| error.to_string())?
                .is_file()
        {
            return Err("warm launcher log is missing or not a regular file".into());
        }
        copy_artifacts(
            launcher_log,
            &self.directory.join("client/warm-session/launcher.log"),
            &self.directory,
            &mut artifacts,
        )
        .map_err(|error| error.to_string())?;
        artifacts.sort();
        Ok(artifacts)
    }

    /// A new case must not collect screenshots from an earlier case.
    /// A linked or otherwise unexpected path is a cleanup failure, not reuse.
    pub fn clear_warm_screenshots(client_directory: &Path) -> Result<(), String> {
        if !plain_path(client_directory, Path::new("")).map_err(|error| error.to_string())? {
            return Err("warm client directory is missing or linked".into());
        }
        let path = client_directory.join("screenshots");
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() && !is_link(&metadata) => {
                fs::remove_dir_all(path).map_err(|error| error.to_string())
            }
            Ok(_) => Err("warm screenshots path is not a plain directory".into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }

    /// This path belongs to a stopped, explicitly owned warm session, which
    /// may have started in an earlier case's cache directory.
    pub fn remove_warm_session(client_directory: &Path, launcher_log: &Path) -> Result<(), String> {
        if client_directory.with_extension("warm-session-launcher.log").as_path() != launcher_log
            || !plain_path(client_directory, Path::new("")).map_err(|error| error.to_string())?
            || !fs::symlink_metadata(launcher_log)
                .map_err(|error| error.to_string())?
                .is_file()
        {
            return Err("warm client directory or launcher log is not the owned plain path".into());
        }
        fs::remove_dir_all(client_directory).map_err(|error| error.to_string())?;
        fs::remove_file(launcher_log).map_err(|error| error.to_string())
    }

    /// Call only once the client is stopped and its evidence has been copied.
    pub fn remove_client_directory(&self) -> Result<(), String> {
        match fs::remove_dir_all(&self.client_directory) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Retain the latest three run directories. Never delete the scenario root
    /// or anything that does not have a generated run name.
    pub fn prune(&self) -> Result<(), String> {
        let mut runs = Vec::new();
        for entry in fs::read_dir(&self.scenario_root).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let metadata = fs::symlink_metadata(entry.path()).map_err(|error| error.to_string())?;
            if metadata.is_dir()
                && !is_link(&metadata)
                && entry.file_name().to_str().is_some_and(run_name)
            {
                runs.push(entry.path());
            }
        }
        runs.sort_unstable_by(|a, b| b.cmp(a));
        for run in runs.iter().skip(KEEP_RUNS) {
            if run != &self.directory {
                fs::remove_dir_all(run).map_err(|error| error.to_string())?;
            }
        }
        Ok(())
    }
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        // Junctions and other reparse points must not be followed either.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn plain_path(root: &Path, relative: &Path) -> io::Result<bool> {
    let mut path = root.to_path_buf();
    for component in std::iter::once(None).chain(relative.components().map(Some)) {
        if let Some(component) = component {
            path.push(component);
        }
        match fs::symlink_metadata(&path) {
            Ok(metadata) if !is_link(&metadata) => {}
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

fn run_name(name: &str) -> bool {
    name.strip_prefix("run-")
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(time, id)| {
            time.len() == 16
                && time.bytes().all(|byte| byte.is_ascii_hexdigit())
                && id.len() == 32
                && id.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

fn copy_artifacts(
    source: &Path,
    destination: &Path,
    root: &Path,
    artifacts: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let metadata = match fs::symlink_metadata(source) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if is_link(&metadata) {
        return Ok(());
    }
    if metadata.is_dir() {
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_artifacts(
                &entry.path(),
                &destination.join(entry.file_name()),
                root,
                artifacts,
            )?;
        }
    } else if metadata.is_file() {
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source, destination)?;
        artifacts.push(
            destination
                .strip_prefix(root)
                .map_err(io::Error::other)?
                .to_path_buf(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_slot_blocks_second_acquire_until_released() {
        let dir = tempfile::tempdir().ok();
        assert!(dir.is_some());
        if let Some(dir) = dir {
            let first = ClientSlot::acquire_in(dir.path(), 1, false);
            assert!(first.is_ok());
            let second = ClientSlot::acquire_in(dir.path(), 1, false);
            assert!(second.is_err());
            drop(first);
            let third = ClientSlot::acquire_in(dir.path(), 1, false);
            assert!(third.is_ok());
        }
    }

    #[test]
    fn warm_diagnostic_never_finalizes_as_qualified_pass() -> Result<(), String> {
        let mut report = ClientReport::new(PathBuf::from("case"), PathBuf::from("out"));
        report.steps.push(StepReport {
            line: 1,
            step: "observable".into(),
            status: Status::Pass,
            detail: None,
            elapsed_ms: 0,
            result: None,
            artifacts: Vec::new(),
        });
        report.finalize();
        assert_eq!(report.status, Status::Pass);
        let ordinary = serde_json::to_value(&report).map_err(|error| error.to_string())?;
        assert!(ordinary.get("diagnostic").is_none());
        report.diagnostic = Some("warm diagnostic".into());
        report.finalize();
        assert_eq!(report.status, Status::ManualReview);
        assert_eq!(report.status.exit_code(), 2);
        let warm = serde_json::to_value(&report).map_err(|error| error.to_string())?;
        assert_eq!(warm["diagnostic"], "warm diagnostic");
        report.error = Some("cleanup failed".into());
        report.finalize();
        assert_eq!(report.status, Status::Blocked);
        report.steps[0].status = Status::Fail;
        report.finalize();
        assert_eq!(report.status, Status::Fail);
        Ok(())
    }

    #[test]
    fn warm_artifacts_are_case_screenshots_and_closed_session_logs() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|error| error.to_string())?;
        let active = root.path().join("owned-cache");
        let launcher = active.with_extension("warm-session-launcher.log");
        let directory = root.path().join("case");
        fs::create_dir_all(active.join("screenshots")).map_err(|error| error.to_string())?;
        fs::create_dir_all(active.join("game/logs")).map_err(|error| error.to_string())?;
        fs::create_dir(&directory).map_err(|error| error.to_string())?;
        fs::write(active.join("screenshots/one.png"), b"one")
            .map_err(|error| error.to_string())?;
        fs::write(active.join("game/logs/latest.log"), b"case1 plus case2")
            .map_err(|error| error.to_string())?;
        fs::write(&launcher, b"session").map_err(|error| error.to_string())?;
        let artifacts = RunArtifacts {
            directory,
            client_directory: active.clone(),
            scenario_root: root.path().to_path_buf(),
        };
        assert_eq!(
            artifacts.collect_warm_screenshots(&active)?,
            vec![PathBuf::from("client/screenshots/one.png")]
        );
        assert!(!artifacts.directory.join("client/game/logs/latest.log").exists());
        assert!(!artifacts.directory.join("client/warm-session").exists());
        RunArtifacts::clear_warm_screenshots(&active)?;
        assert!(!active.join("screenshots").exists());
        assert!(artifacts.collect_warm_screenshots(&active)?.is_empty());
        assert!(active.join("game/logs/latest.log").is_file());
        let session = artifacts.collect_warm_session(&active, &launcher)?;
        assert_eq!(
            session,
            vec![
                PathBuf::from("client/warm-session/game/logs/latest.log"),
                PathBuf::from("client/warm-session/launcher.log"),
            ]
        );
        assert_eq!(
            fs::read(artifacts.directory.join("client/warm-session/game/logs/latest.log"))
                .map_err(|error| error.to_string())?,
            b"case1 plus case2"
        );
        RunArtifacts::remove_warm_session(&active, &launcher)?;
        assert!(!active.exists());
        assert!(!launcher.exists());
        assert!(artifacts.directory.join("client/screenshots/one.png").is_file());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn warm_screenshot_cleanup_refuses_linked_ownership() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|error| error.to_string())?;
        let active = root.path().join("owned-cache");
        let destination = root.path().join("other");
        fs::create_dir(&active).map_err(|error| error.to_string())?;
        fs::create_dir(&destination).map_err(|error| error.to_string())?;
        fs::write(destination.join("keep.png"), b"untouched")
            .map_err(|error| error.to_string())?;
        std::os::unix::fs::symlink(&destination, active.join("screenshots"))
            .map_err(|error| error.to_string())?;
        assert!(RunArtifacts::clear_warm_screenshots(&active).is_err());
        assert!(destination.join("keep.png").is_file());
        Ok(())
    }

    #[test]
    fn multi_slot_allows_bounded_parallel_acquires() {
        let dir = tempfile::tempdir().ok();
        assert!(dir.is_some());
        if let Some(dir) = dir {
            let s1 = ClientSlot::acquire_in(dir.path(), 2, false);
            let s2 = ClientSlot::acquire_in(dir.path(), 2, false);
            let s3 = ClientSlot::acquire_in(dir.path(), 2, false);
            assert!(s1.is_ok());
            assert!(s2.is_ok());
            assert!(s3.is_err());
            drop(s1);
            let s4 = ClientSlot::acquire_in(dir.path(), 2, false);
            assert!(s4.is_ok());
        }
    }
}
