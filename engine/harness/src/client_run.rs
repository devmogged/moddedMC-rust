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
        Self::acquire_at(&root.join(SLOT_FILE))
    }

    fn acquire_at(path: &Path) -> Result<Self, String> {
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(|error| format!("opening client slot {}: {error}", path.display()))?;
        // MMC_CLIENT_WAIT=block queues for the slot instead of reporting it busy, so a run
        // started in the background takes the slot as soon as the previous one releases it.
        let locked = if std::env::var_os("MMC_CLIENT_WAIT").is_some_and(|wait| wait == "block") {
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
        let mut artifacts = Vec::new();
        for relative in [
            "game/logs/latest.log",
            "game/logs/debug.log",
            "game/crash-reports",
            "screenshots",
        ] {
            if !plain_path(&self.client_directory, Path::new(relative))
                .map_err(|error| error.to_string())?
            {
                continue;
            }
            let source = self.client_directory.join(relative);
            let destination = self.directory.join("client").join(relative);
            copy_artifacts(&source, &destination, &self.directory, &mut artifacts)
                .map_err(|error| format!("collecting {}: {error}", source.display()))?;
        }
        artifacts.sort();
        Ok(artifacts)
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
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::client_process::OwnedLauncher;
    use std::{
        process::Command,
        thread,
        time::{Duration, Instant},
    };

    #[test]
    fn slot_excludes_other_handles_and_releases_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("slot");
        let first = ClientSlot::acquire_at(&path).unwrap();
        assert!(ClientSlot::acquire_at(&path).is_err());
        drop(first);
        assert!(path.exists());
        // A concurrently spawned test child can briefly inherit the locked handle before exec.
        let deadline = Instant::now() + Duration::from_secs(5);
        while ClientSlot::acquire_at(&path).is_err() {
            assert!(Instant::now() < deadline, "slot was not released");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    #[ignore = "spawned by slot_recovers_after_process_exit"]
    fn fake_slot_holder() {
        let path = PathBuf::from(std::env::var_os("MMC_TEST_SLOT_PATH").unwrap());
        let _slot = ClientSlot::acquire_at(&path).unwrap();
        fs::write(path.with_extension("ready"), "").unwrap();
        thread::sleep(Duration::from_secs(30));
    }

    #[test]
    fn slot_recovers_after_process_exit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("slot");
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "client_run::tests::fake_slot_holder",
                "--ignored",
            ])
            .env("MMC_TEST_SLOT_PATH", &path);
        let mut launcher = OwnedLauncher::spawn(command, &dir.path().join("holder.log")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !path.with_extension("ready").is_file() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        assert!(path.with_extension("ready").is_file());
        assert!(ClientSlot::acquire_at(&path).is_err());
        launcher.terminate().unwrap();
        assert!(ClientSlot::acquire_at(&path).is_ok());
    }

    #[test]
    fn collects_fake_client_artifacts_and_prunes_only_owned_run_names() {
        let dir = tempfile::tempdir().unwrap();
        let scenario = dir.path().join("test.txt");
        fs::write(&scenario, "").unwrap();
        let target = dir.path().join("target");
        let cache = dir.path().join("cache");
        let run = RunArtifacts::new(&scenario, &target, &cache).unwrap();
        assert_eq!(run.scenario_root.file_name().unwrap().len(), 32);
        let run_id = run.directory.file_name().unwrap().to_str().unwrap();
        assert_eq!(run_id.len(), 53);
        assert!(run_name(run_id));
        assert_eq!(run.client_directory.file_name(), run.directory.file_name());
        let second = RunArtifacts::new(&scenario, &target, &cache).unwrap();
        assert_ne!(run.directory, second.directory);
        fs::remove_dir(&second.directory).unwrap();
        assert!(!run.client_directory.exists());
        for (name, data) in [
            ("game/logs/latest.log", "client started"),
            ("game/crash-reports/crash.txt", "client failed"),
            ("screenshots/frame.png", "fake pixels"),
            ("game/options.txt", "private game configuration"),
        ] {
            let file = run.client_directory.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, data).unwrap();
        }
        let artifacts = run.collect_client().unwrap();
        assert_eq!(artifacts.len(), 3);
        assert_eq!(
            fs::read_to_string(run.directory.join("client/game/crash-reports/crash.txt")).unwrap(),
            "client failed"
        );
        assert!(!run.directory.join("client/game/options.txt").exists());
        run.remove_client_directory().unwrap();
        assert!(!run.client_directory.exists());

        for n in 0..5 {
            fs::create_dir(run.scenario_root.join(format!("run-{n:016x}-{n:032x}"))).unwrap();
        }
        fs::create_dir(run.scenario_root.join("unrelated")).unwrap();
        run.prune().unwrap();
        assert_eq!(fs::read_dir(&run.scenario_root).unwrap().count(), 4);
        assert!(run.scenario_root.join("unrelated").is_dir());
        assert!(run.directory.is_dir());
    }

    #[cfg(windows)]
    #[test]
    fn blocked_report_saves_under_a_deep_run_root() -> Result<(), Box<dyn std::error::Error>> {
        let scratch = tempfile::tempdir()?;
        let directory = scratch.path().join("a".repeat(128)).join("b".repeat(128));
        fs::create_dir_all(&directory)?;
        let mut report = ClientReport::new("scenario.txt".into(), directory.clone());
        report.error = Some("Use a shorter --run-root.".into());
        report.finalize();
        report.save()?;
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.join("report.json"))?)?;
        assert_eq!(saved["status"], "BLOCKED");
        assert_eq!(saved["error"], "Use a shorter --run-root.");
        Ok(())
    }

    #[test]
    fn failed_assertion_is_not_masked_by_skipped_steps() {
        let mut report = ClientReport::new("scenario.txt".into(), "run".into());
        for status in [Status::Pass, Status::Fail, Status::NotRun] {
            report.steps.push(StepReport {
                line: 1,
                step: "client assert".into(),
                status,
                detail: None,
                elapsed_ms: 0,
                result: None,
                artifacts: Vec::new(),
            });
        }
        report.error = Some("cleanup failed".into());
        report.finalize();
        assert_eq!(report.status, Status::Fail);
        assert_eq!(report.status.exit_code(), 1);
        let json = serde_json::to_value(report).unwrap();
        assert_eq!(json["status"], "FAIL");
        assert!(json["metrics"]["fps"].is_null());
    }
}
