use std::{
    ffi::OsString,
    fmt::Write as _,
    fs::{self, File, TryLockError},
    io::{self, Read},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

const KEEP_RUNS: usize = 3;
const SLOT_FILE: &str = "moddedmc-harness-client-slot.lock";

const BUNDLE_RECEIPT: &str = "client-bundle.json";
const MAX_CLIENT_RECEIPT: u64 = 16 * 1024;

/// The caller pins a trusted prebuilt bundle separately from its manifest.
/// A ready client cannot silently fall back to the source-build path.
pub struct ClientBundlePins {
    bundle_sha256: String,
    companion_commit: String,
    testkit_commit: String,
}

#[derive(Deserialize)]
struct ClientBundleReceipt {
    schema: u32,
    origin: String,
    bundle_sha256: String,
    companion_commit: String,
    testkit_commit: String,
}

impl ClientBundlePins {
    pub fn from_environment() -> Result<Option<Self>, String> {
        Self::parse(
            [
                "MMC_CLIENT_BUNDLE",
                "MMC_CLIENT_BUNDLE_SHA256",
                "MMC_CLIENT_COMPANION_COMMIT",
                "MMC_CLIENT_TESTKIT_COMMIT",
            ]
            .map(std::env::var_os),
        )
    }

    fn parse(values: [Option<OsString>; 4]) -> Result<Option<Self>, String> {
        fn hex(value: Option<OsString>, size: usize) -> Result<String, String> {
            let value = value
                .and_then(|value| value.into_string().ok())
                .ok_or("prebuilt client checksum or source commit is missing")?;
            if value.len() != size || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err("invalid prebuilt client checksum or source commit".into());
            }
            Ok(value.to_ascii_lowercase())
        }
        if values.iter().all(Option::is_none) {
            return Ok(None);
        }
        let [archive, checksum, companion, testkit] = values;
        if archive.as_ref().is_none_or(|value| value.is_empty()) {
            return Err("prebuilt client bundle path is missing".into());
        }
        Ok(Some(Self {
            bundle_sha256: hex(checksum, 64)?,
            companion_commit: hex(companion, 40)?,
            testkit_commit: hex(testkit, 40)?,
        }))
    }

    pub fn verify(&self, directory: &Path) -> Result<(), String> {
        let relative = Path::new(BUNDLE_RECEIPT);
        if !plain_path(directory, relative).map_err(|error| error.to_string())? {
            return Err("missing or linked prebuilt client bundle receipt".into());
        }
        let path = directory.join(relative);
        let metadata = fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
        if !metadata.is_file() || is_link(&metadata) || metadata.len() > MAX_CLIENT_RECEIPT {
            return Err("invalid prebuilt client bundle receipt".into());
        }
        if has_nonexclusive_link_count(&metadata) {
            return Err("hardlinked prebuilt client bundle receipt".into());
        }
        let file = File::open(path).map_err(|error| error.to_string())?;
        let mut bytes = Vec::new();
        file.take(MAX_CLIENT_RECEIPT + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_CLIENT_RECEIPT {
            return Err("oversized prebuilt client bundle receipt".into());
        }
        let receipt: ClientBundleReceipt =
            serde_json::from_slice(&bytes).map_err(|_| "invalid prebuilt client bundle receipt")?;
        if receipt.schema != 1
            || receipt.origin != "prebuilt-bundle"
            || receipt.bundle_sha256 != self.bundle_sha256
            || receipt.companion_commit != self.companion_commit
            || receipt.testkit_commit != self.testkit_commit
        {
            return Err("prebuilt client bundle receipt does not match requested pins".into());
        }
        Ok(())
    }
}

/// The lock is held by the OS, so a dead harness cannot leave a stale lock.
/// All graphical adapters must use this same slot.
pub struct ClientSlot {
    file: File,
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
        let file = open_slot_file(path)?;
        // MMC_CLIENT_WAIT=block queues for the slot instead of reporting it busy, so a run
        // started in the background takes the slot as soon as the previous one releases it.
        let locked = if wait {
            file.lock().map_err(TryLockError::Error)
        } else {
            file.try_lock()
        };
        match locked {
            Ok(()) => Ok(Self { file }),
            Err(TryLockError::WouldBlock) => Err("graphical client slot is occupied".into()),
            Err(TryLockError::Error(error)) => {
                Err(format!("locking client slot {}: {error}", path.display()))
            }
        }
    }

    fn try_acquire_at(path: &Path) -> Result<Option<Self>, String> {
        let file = open_slot_file(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => {
                Err(format!("locking client slot {}: {error}", path.display()))
            }
        }
    }
}

impl Drop for ClientSlot {
    fn drop(&mut self) {
        // Unix flock belongs to the shared open-file description; a concurrently spawned
        // process or cloned descriptor can keep it alive briefly after this File closes.
        // Release the slot at the actual owning guard's lifetime, not the last FD close.
        let _ = self.file.unlock();
    }
}

// Only the final slot file is checked here. Linux also refuses following a
// final-component symlink on open; this is not a general path-race guarantee.
fn open_slot_file(path: &Path) -> Result<File, String> {
    fn valid(metadata: &fs::Metadata) -> bool {
        metadata.is_file() && !is_link(metadata) && !has_nonexclusive_link_count(metadata)
    }
    let invalid = || format!("invalid graphical client slot {}", path.display());
    match fs::symlink_metadata(path) {
        Ok(metadata) if valid(&metadata) => {}
        Ok(_) => return Err(invalid()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("checking client slot {}: {error}", path.display())),
    }
    let mut options = File::options();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW)
    };
    let file = options
        .open(path)
        .map_err(|error| format!("opening client slot {}: {error}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("checking open client slot {}: {error}", path.display()))?;
    if !valid(&metadata) {
        return Err(invalid());
    }
    Ok(file)
}

fn slot_path(root: &Path, index: usize) -> PathBuf {
    if index == 0 {
        root.join(SLOT_FILE)
    } else {
        root.join(format!("moddedmc-harness-client-slot-{index}.lock"))
    }
}

#[cfg(target_os = "linux")]
fn configured_slot_count() -> usize {
    // Headless Linux Xvfb runs each own an isolated display, Openbox instance,
    // RunDir, and token, so MMC_CLIENT_SLOTS=N allows parallel client checks.
    std::env::var("MMC_CLIENT_SLOTS")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .map_or(1, |value| value.clamp(1, 16))
}

#[cfg(not(target_os = "linux"))]
const fn configured_slot_count() -> usize {
    1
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
        self.collect_client_from(&self.client_directory)
    }

    /// Collect known client artifact paths from an explicit client directory
    /// (used by warm-JVM `client-batch` runs where one client directory is
    /// shared across consecutive scenarios).
    pub fn collect_client_from(&self, client_directory: &Path) -> Result<Vec<PathBuf>, String> {
        let mut artifacts = Vec::new();
        for relative in [
            "companion-build.json",
            BUNDLE_RECEIPT,
            "game/logs/latest.log",
            "game/logs/debug.log",
            "game/crash-reports",
            "screenshots",
        ] {
            if !plain_path(client_directory, Path::new(relative))
                .map_err(|error| error.to_string())?
            {
                continue;
            }
            let source = client_directory.join(relative);
            if matches!(relative, "companion-build.json" | BUNDLE_RECEIPT) {
                let metadata = fs::symlink_metadata(&source).map_err(|error| error.to_string())?;
                if !metadata.is_file() || is_link(&metadata) || metadata.len() > MAX_CLIENT_RECEIPT
                {
                    return Err("invalid client build receipt in the client run".into());
                }
                if has_nonexclusive_link_count(&metadata) {
                    return Err("hardlinked client build receipt in the client run".into());
                }
            }
            let destination = self.directory.join("client").join(relative);
            copy_artifacts(&source, &destination, &self.directory, &mut artifacts)
                .map_err(|error| format!("collecting {}: {error}", source.display()))?;
        }
        artifacts.sort();
        Ok(artifacts)
    }

    /// Call only once the client is stopped and its evidence has been copied.
    pub fn remove_client_directory(&self) -> Result<(), String> {
        self.remove_client_directory_from(&self.client_directory)
    }

    /// Remove a previous generated warm-client run from the same cache.
    pub fn remove_client_directory_from(&self, path: &Path) -> Result<(), String> {
        let cache = self
            .client_directory
            .parent()
            .ok_or("client cache has no parent")?;
        remove_owned_client_run(cache, path)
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

/// Stable file custody only: a copied hardlink can disguise outside-run
/// receipt bytes, or redirect a shared slot to a different file.
/// The stable Rust link count is available on Unix; other platforms retain
/// their link/reparse checks. This is not a concurrent path-replacement guard.
#[cfg(unix)]
fn has_nonexclusive_link_count(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    metadata.nlink() != 1
}

#[cfg(not(unix))]
const fn has_nonexclusive_link_count(_: &fs::Metadata) -> bool {
    false
}

/// Stop a shared client before its generated run can be removed or replaced.
pub fn drain_owned_client<T>(
    shared: &mut Option<(T, PathBuf)>,
    cache: &Path,
    stop: impl FnOnce(&mut T) -> Result<(), String>,
) -> Result<(), String> {
    if let Some((mut client, path)) = shared.take() {
        stop(&mut client)
            .map_err(|error| format!("shared client shutdown failed; cache retained: {error}"))?;
        remove_owned_client_run(cache, &path)?;
    }
    Ok(())
}

/// Clear the old screenshots only after the preceding report was finalized successfully.
pub fn prepare_warm_client_reuse(
    report: &ClientReport,
    cache: &Path,
    path: &Path,
) -> Result<bool, String> {
    if report.status != Status::Pass || report.error.is_some() {
        return Ok(false);
    }
    validate_owned_client_run(cache, path)?;
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !is_link(&metadata) => {}
        Ok(_) => return Err("refusing to reuse a linked or non-directory client run".into()),
        Err(error) => return Err(error.to_string()),
    }
    remove_plain_directory(&path.join("screenshots"))?;
    Ok(true)
}

fn validate_owned_client_run(cache: &Path, path: &Path) -> Result<(), String> {
    let cache = std::path::absolute(cache).map_err(|error| error.to_string())?;
    if path.parent() != Some(cache.as_path())
        || !path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(run_name)
    {
        return Err("refusing to remove or reuse a non-owned client run directory".into());
    }
    Ok(())
}

fn remove_plain_directory(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !is_link(&metadata) => {}
        Ok(_) => return Err("refusing to remove a linked or non-directory client run".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    }
    fs::remove_dir_all(path).map_err(|error| error.to_string())
}

fn remove_owned_client_run(cache: &Path, path: &Path) -> Result<(), String> {
    validate_owned_client_run(cache, path)?;
    remove_plain_directory(path)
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

// Stable destination custody inside an already-created report. This does
// not defend against concurrent replacement, or ancestors above the report.
fn prepare_report_destination(root: &Path, destination: &Path) -> io::Result<PathBuf> {
    let invalid = |path: &Path| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid retained artifact destination {}", path.display()),
        )
    };
    let relative = destination.strip_prefix(root).map_err(io::Error::other)?;
    if relative
        .components()
        .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err(invalid(destination));
    }
    let file_name = relative.file_name().ok_or_else(|| invalid(destination))?;
    let parent = relative.parent().ok_or_else(|| invalid(destination))?;
    let metadata = fs::symlink_metadata(root)?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err(invalid(root));
    }
    let mut path = root.to_owned();
    for part in parent.components() {
        let std::path::Component::Normal(name) = part else {
            return Err(invalid(destination));
        };
        path.push(name);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() && !is_link(&metadata) => {}
            Ok(_) => return Err(invalid(&path)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&path)?,
            Err(error) => return Err(error),
        }
    }
    path.push(file_name);
    match fs::symlink_metadata(&path) {
        Ok(metadata)
            if metadata.is_file()
                && !is_link(&metadata)
                && !has_nonexclusive_link_count(&metadata) => {}
        Ok(_) => return Err(invalid(&path)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    Ok(relative.to_path_buf())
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
        // A hardlink can make an ordinary artifact path refer to an inode
        // also named outside the isolated run.
        if has_nonexclusive_link_count(&metadata) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("hardlinked retained artifact source {}", source.display()),
            ));
        }
        let relative = prepare_report_destination(root, destination)?;
        fs::copy(source, root.join(&relative))?;
        artifacts.push(relative);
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
    fn slot_directory_is_refused_without_removing_it() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let slot = slot_path(root.path(), 0);
        fs::create_dir(&slot)?;
        for count in [1, 2] {
            assert!(matches!(
                ClientSlot::acquire_in(root.path(), count, false),
                Err(error) if error.contains("invalid graphical client slot")
            ));
        }
        assert!(slot.is_dir());
        fs::remove_dir(&slot)?;
        assert!(ClientSlot::acquire_in(root.path(), 1, false).is_ok());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn slot_refuses_stable_symlinks_and_hardlinks() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let slot = slot_path(root.path(), 0);
        let outside = root.path().join("outside-slot");
        fs::write(&outside, b"unrelated synthetic fixture")?;
        std::os::unix::fs::symlink(&outside, &slot)?;
        for count in [1, 2] {
            assert!(matches!(
                ClientSlot::acquire_in(root.path(), count, false),
                Err(error) if error.contains("invalid graphical client slot")
            ));
        }
        assert!(fs::symlink_metadata(&slot)?.file_type().is_symlink());
        assert_eq!(fs::read(&outside)?, b"unrelated synthetic fixture");
        fs::remove_file(&slot)?;
        fs::hard_link(&outside, &slot)?;
        for count in [1, 2] {
            assert!(matches!(
                ClientSlot::acquire_in(root.path(), count, false),
                Err(error) if error.contains("invalid graphical client slot")
            ));
        }
        assert!(slot.is_file());
        assert_eq!(fs::read(&outside)?, b"unrelated synthetic fixture");
        fs::remove_file(&slot)?;
        assert!(ClientSlot::acquire_in(root.path(), 1, false).is_ok());
        assert_eq!(fs::read(&outside)?, b"unrelated synthetic fixture");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn releasing_client_slot_unlocks_even_while_an_inherited_descriptor_remains()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let first = ClientSlot::acquire_in(dir.path(), 1, false).map_err(io::Error::other)?;
        // dup/fork can share the original open-file description, even if CLOEXEC closes
        // the inherited descriptor shortly afterward. This is a deterministic control.
        let inherited = first.file.try_clone()?;
        assert!(ClientSlot::acquire_in(dir.path(), 1, false).is_err());
        drop(first);
        let second = ClientSlot::acquire_in(dir.path(), 1, false).map_err(io::Error::other)?;
        assert!(inherited.metadata()?.is_file());
        drop(inherited);
        assert!(ClientSlot::acquire_in(dir.path(), 1, false).is_err());
        drop(second);
        assert!(ClientSlot::acquire_in(dir.path(), 1, false).is_ok());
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

    #[test]
    fn remove_only_generated_runs_from_the_owned_cache() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let cache = root.path().join("cache");
        fs::create_dir(&cache)?;
        let own = cache.join("run-0000000000000001-11111111111111111111111111111111");
        let shared = cache.join("run-0000000000000002-22222222222222222222222222222222");
        let unrelated = cache.join("not-a-run");
        let outside = root
            .path()
            .join("run-0000000000000003-33333333333333333333333333333333");
        for path in [&own, &shared, &unrelated, &outside] {
            fs::create_dir(path)?;
            fs::write(path.join("keep"), b"fixture")?;
        }
        let artifacts = RunArtifacts {
            directory: root.path().join("report"),
            client_directory: own.clone(),
            scenario_root: root.path().join("scenario"),
        };

        assert!(artifacts.remove_client_directory_from(&unrelated).is_err());
        assert!(artifacts.remove_client_directory_from(&outside).is_err());
        assert!(unrelated.join("keep").is_file());
        assert!(outside.join("keep").is_file());

        artifacts.remove_client_directory_from(&shared)?;
        assert!(!shared.exists());
        assert!(own.join("keep").is_file());
        artifacts.remove_client_directory()?;
        artifacts.remove_client_directory()?;
        assert!(!own.exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn linked_client_run_is_not_removed_or_followed() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let cache = root.path().join("cache");
        let target = root.path().join("target");
        fs::create_dir(&cache)?;
        fs::create_dir(&target)?;
        fs::write(target.join("keep"), b"fixture")?;
        let own = cache.join("run-0000000000000001-11111111111111111111111111111111");
        let linked = cache.join("run-0000000000000002-22222222222222222222222222222222");
        std::os::unix::fs::symlink(&target, &linked)?;
        let artifacts = RunArtifacts {
            directory: root.path().join("report"),
            client_directory: own,
            scenario_root: root.path().join("scenario"),
        };
        assert!(artifacts.remove_client_directory_from(&linked).is_err());
        assert!(fs::symlink_metadata(&linked)?.file_type().is_symlink());
        assert!(target.join("keep").is_file());
        Ok(())
    }

    #[test]
    fn failed_shared_shutdown_aborts_fixture_handoff_and_retains_cache()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let cache = root.path().join("cache");
        fs::create_dir(&cache)?;
        let old = cache.join("run-0000000000000001-11111111111111111111111111111111");
        fs::create_dir(&old)?;
        fs::write(old.join("evidence"), b"keep")?;
        let mut shared = Some((0u8, old.clone()));
        let mut attempts = 0;
        let mut next_started = false;

        let result = (|| -> Result<(), String> {
            drain_owned_client(&mut shared, &cache, |_| {
                attempts += 1;
                Err("synthetic shared shutdown failure".into())
            })?;
            next_started = true;
            Ok(())
        })();
        assert!(result.is_err_and(|error| error.contains("cache retained")));
        assert_eq!(attempts, 1);
        assert!(!next_started);
        assert!(shared.is_none());
        assert!(old.join("evidence").is_file());

        let mut shared = Some((0u8, old.clone()));
        drain_owned_client(&mut shared, &cache, |_| Ok(()))?;
        assert!(shared.is_none());
        assert!(!old.exists());
        Ok(())
    }

    #[test]
    fn failed_or_incomplete_report_preserves_source_screenshots_and_refuses_handoff()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let cache = root.path().join("cache");
        fs::create_dir(&cache)?;
        let old = cache.join("run-0000000000000001-11111111111111111111111111111111");
        let shots = old.join("screenshots");
        fs::create_dir_all(&shots)?;
        let image = shots.join("evidence.png");
        fs::write(&image, b"synthetic placeholder")?;
        let mut report =
            ClientReport::new(root.path().join("scenario"), root.path().join("report"));

        assert!(!prepare_warm_client_reuse(&report, &cache, &old)?);
        assert!(image.is_file());
        report.status = Status::Fail;
        assert!(!prepare_warm_client_reuse(&report, &cache, &old)?);
        assert!(image.is_file());
        report.status = Status::Pass;
        report.error = Some("synthetic evidence collection error".into());
        assert!(!prepare_warm_client_reuse(&report, &cache, &old)?);
        assert!(image.is_file());

        report.error = None;
        assert!(prepare_warm_client_reuse(&report, &cache, &old)?);
        assert!(!shots.exists());
        assert!(old.is_dir());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn successful_report_cannot_clear_linked_source_screenshot_directory()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let cache = root.path().join("cache");
        let outside = root.path().join("source");
        fs::create_dir(&cache)?;
        fs::create_dir(&outside)?;
        fs::write(outside.join("evidence.png"), b"keep")?;
        let old = cache.join("run-0000000000000001-11111111111111111111111111111111");
        fs::create_dir(&old)?;
        std::os::unix::fs::symlink(&outside, old.join("screenshots"))?;
        let mut report =
            ClientReport::new(root.path().join("scenario"), root.path().join("report"));
        report.status = Status::Pass;
        assert!(prepare_warm_client_reuse(&report, &cache, &old).is_err());
        assert!(outside.join("evidence.png").is_file());
        Ok(())
    }

    #[test]
    fn collect_companion_receipt_from_warm_client_without_copying_jar()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let active = root.path().join("warm-client");
        let report = root.path().join("next-report");
        fs::create_dir(&active)?;
        fs::create_dir(&report)?;
        let receipt = br#"{"schema":1,"jar_sha256":"1111111111111111111111111111111111111111111111111111111111111111"}"#;
        fs::write(active.join("companion-build.json"), receipt)?;
        fs::write(active.join("moddedmc-companion-0.1.0.jar"), b"fixture")?;
        let artifacts = RunArtifacts {
            directory: report.clone(),
            client_directory: root.path().join("unused-cold-client"),
            scenario_root: root.path().join("scenario"),
        };
        let collected = artifacts.collect_client_from(&active)?;
        assert_eq!(
            collected,
            vec![PathBuf::from("client/companion-build.json")]
        );
        assert_eq!(
            fs::read(report.join("client/companion-build.json"))?,
            receipt
        );
        assert!(!report.join("client/moddedmc-companion-0.1.0.jar").exists());
        assert!(active.join("companion-build.json").is_file());
        Ok(())
    }
    #[test]
    fn artifact_destination_requires_existing_plain_report_root()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let active = root.path().join("active-client");
        let report = root.path().join("report");
        fs::create_dir(&active)?;
        let source = active.join("companion-build.json");
        fs::write(&source, b"first synthetic receipt")?;
        let artifacts = RunArtifacts {
            directory: report.clone(),
            client_directory: active.clone(),
            scenario_root: root.path().join("scenario"),
        };
        assert!(artifacts.collect_client_from(&active).is_err());
        assert!(!report.exists());
        fs::write(&report, b"not a directory")?;
        assert!(artifacts.collect_client_from(&active).is_err());
        assert_eq!(fs::read(&report)?, b"not a directory");
        fs::remove_file(&report)?;
        fs::create_dir(&report)?;
        assert!(prepare_report_destination(&report, &report.join("client/../outside")).is_err());
        assert!(!report.join("outside").exists());
        assert!(!report.join("client").exists());

        let expected = vec![PathBuf::from("client/companion-build.json")];
        assert_eq!(artifacts.collect_client_from(&active)?, expected);
        let copied = report.join("client/companion-build.json");
        assert_eq!(fs::read(&copied)?, b"first synthetic receipt");
        fs::write(&source, b"second synthetic receipt")?;
        assert_eq!(artifacts.collect_client_from(&active)?, expected);
        assert_eq!(fs::read(&copied)?, b"second synthetic receipt");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn artifact_destination_refuses_linked_components_and_file()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let active = root.path().join("active-client");
        let report = root.path().join("report");
        let outside = root.path().join("outside");
        fs::create_dir_all(active.join("game/logs"))?;
        fs::create_dir_all(report.join("client/game"))?;
        fs::create_dir(&outside)?;
        fs::write(
            active.join("game/logs/latest.log"),
            b"synthetic retained text",
        )?;
        let outside_file = outside.join("latest.log");
        fs::write(&outside_file, b"unrelated synthetic text")?;
        let artifacts = RunArtifacts {
            directory: report.clone(),
            client_directory: active.clone(),
            scenario_root: root.path().join("scenario"),
        };
        let linked_parent = report.join("client/game/logs");
        std::os::unix::fs::symlink(&outside, &linked_parent)?;
        assert!(artifacts.collect_client_from(&active).is_err());
        assert_eq!(fs::read(&outside_file)?, b"unrelated synthetic text");
        assert!(
            fs::symlink_metadata(&linked_parent)?
                .file_type()
                .is_symlink()
        );
        fs::remove_file(&linked_parent)?;
        fs::create_dir(&linked_parent)?;

        let destination = linked_parent.join("latest.log");
        std::os::unix::fs::symlink(&outside_file, &destination)?;
        assert!(artifacts.collect_client_from(&active).is_err());
        assert_eq!(fs::read(&outside_file)?, b"unrelated synthetic text");
        assert!(fs::symlink_metadata(&destination)?.file_type().is_symlink());
        fs::remove_file(&destination)?;
        fs::hard_link(&outside_file, &destination)?;
        assert!(artifacts.collect_client_from(&active).is_err());
        assert_eq!(fs::read(&outside_file)?, b"unrelated synthetic text");
        fs::remove_file(&destination)?;

        let alias = root.path().join("linked-report");
        std::os::unix::fs::symlink(&outside, &alias)?;
        let linked_report = RunArtifacts {
            directory: alias.clone(),
            client_directory: active.clone(),
            scenario_root: root.path().join("scenario"),
        };
        assert!(linked_report.collect_client_from(&active).is_err());
        assert!(!outside.join("client").exists());
        assert!(fs::symlink_metadata(&alias)?.file_type().is_symlink());

        assert_eq!(
            artifacts.collect_client_from(&active)?,
            vec![PathBuf::from("client/game/logs/latest.log")]
        );
        assert_eq!(fs::read(&destination)?, b"synthetic retained text");
        assert_eq!(fs::read(&outside_file)?, b"unrelated synthetic text");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn hardlinked_artifact_source_is_not_collected() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let active = root.path().join("active-client");
        let report = root.path().join("report");
        let nested = active.join("game/crash-reports/nested");
        fs::create_dir_all(&nested)?;
        fs::create_dir(&report)?;
        let outside = root.path().join("outside-fixture.txt");
        let source = nested.join("fixture.txt");
        fs::write(&outside, b"unrelated synthetic text")?;
        fs::hard_link(&outside, &source)?;
        let artifacts = RunArtifacts {
            directory: report.clone(),
            client_directory: active.clone(),
            scenario_root: root.path().join("scenario"),
        };
        assert!(matches!(
            artifacts.collect_client_from(&active),
            Err(error) if error.contains("hardlinked retained artifact source")
        ));
        assert!(!report.join("client").exists());
        assert_eq!(fs::read(&outside)?, b"unrelated synthetic text");
        fs::remove_file(&source)?;

        // Preserve the existing symlink skip behavior in recursive collection.
        std::os::unix::fs::symlink(&outside, &source)?;
        assert!(artifacts.collect_client_from(&active)?.is_empty());
        assert!(!report.join("client").exists());
        fs::remove_file(&source)?;

        fs::write(&source, b"owned synthetic text")?;
        let relative = PathBuf::from("client/game/crash-reports/nested/fixture.txt");
        assert_eq!(
            artifacts.collect_client_from(&active)?,
            vec![relative.clone()]
        );
        assert_eq!(fs::read(report.join(relative))?, b"owned synthetic text");
        assert_eq!(fs::read(&outside)?, b"unrelated synthetic text");
        Ok(())
    }

    #[test]
    fn oversized_companion_receipt_is_not_collected() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let active = root.path().join("active-client");
        let report = root.path().join("report");
        fs::create_dir(&active)?;
        fs::create_dir(&report)?;
        fs::write(
            active.join("companion-build.json"),
            vec![b'x'; 16 * 1024 + 1],
        )?;
        let artifacts = RunArtifacts {
            directory: report.clone(),
            client_directory: active.clone(),
            scenario_root: root.path().join("scenario"),
        };
        assert!(artifacts.collect_client_from(&active).is_err());
        assert!(!report.join("client/companion-build.json").exists());
        Ok(())
    }
    #[test]
    fn prebuilt_pins_and_receipt_fail_closed() -> Result<(), Box<dyn std::error::Error>> {
        assert!(ClientBundlePins::parse([None, None, None, None])?.is_none());
        assert!(ClientBundlePins::parse([Some("bundle.zip".into()), None, None, None]).is_err());
        let bundle_sha256 = "a".repeat(64);
        let companion_commit = "b".repeat(40);
        let testkit_commit = "c".repeat(40);
        let pins = ClientBundlePins::parse([
            Some("bundle.zip".into()),
            Some(bundle_sha256.to_uppercase().into()),
            Some(companion_commit.clone().into()),
            Some(testkit_commit.clone().into()),
        ])?
        .ok_or("expected prebuilt pins")?;
        let root = tempfile::tempdir()?;
        assert!(pins.verify(root.path()).is_err());
        let receipt = serde_json::json!({
            "schema": 1,
            "origin": "prebuilt-bundle",
            "bundle_sha256": bundle_sha256,
            "companion_commit": companion_commit,
            "testkit_commit": testkit_commit,
        });
        let mut changed = receipt.clone();
        changed["testkit_commit"] = serde_json::json!("d".repeat(40));
        let path = root.path().join(BUNDLE_RECEIPT);
        fs::write(&path, serde_json::to_vec(&changed)?)?;
        assert!(pins.verify(root.path()).is_err());
        fs::write(&path, serde_json::to_vec(&receipt)?)?;
        pins.verify(root.path())?;
        fs::write(path, vec![b'x'; 16 * 1024 + 1])?;
        assert!(pins.verify(root.path()).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn hardlinked_receipts_are_not_verified_or_collected() -> Result<(), Box<dyn std::error::Error>>
    {
        let root = tempfile::tempdir()?;
        let active = root.path().join("active-client");
        let report = root.path().join("report");
        fs::create_dir(&active)?;
        fs::create_dir(&report)?;
        let digest = "a".repeat(64);
        let companion = "b".repeat(40);
        let testkit = "c".repeat(40);
        let pins = ClientBundlePins::parse([
            Some("bundle.zip".into()),
            Some(digest.clone().into()),
            Some(companion.clone().into()),
            Some(testkit.clone().into()),
        ])?
        .ok_or("expected prebuilt pins")?;
        let bundle = serde_json::to_vec(&serde_json::json!({
            "schema": 1,
            "origin": "prebuilt-bundle",
            "bundle_sha256": digest,
            "companion_commit": companion,
            "testkit_commit": testkit,
        }))?;
        let outside_bundle = root.path().join("outside-bundle.json");
        let bundle_path = active.join(BUNDLE_RECEIPT);
        fs::write(&outside_bundle, &bundle)?;
        fs::hard_link(&outside_bundle, &bundle_path)?;
        let artifacts = RunArtifacts {
            directory: report.clone(),
            client_directory: active.clone(),
            scenario_root: root.path().join("scenario"),
        };
        assert_eq!(
            pins.verify(&active),
            Err("hardlinked prebuilt client bundle receipt".into())
        );
        assert_eq!(
            artifacts.collect_client_from(&active),
            Err("hardlinked client build receipt in the client run".into())
        );
        assert!(!report.join("client").join(BUNDLE_RECEIPT).exists());
        assert_eq!(fs::read(&outside_bundle)?, bundle);

        fs::remove_file(&bundle_path)?;
        fs::write(&bundle_path, &bundle)?;
        pins.verify(&active)?;
        assert_eq!(
            artifacts.collect_client_from(&active)?,
            vec![PathBuf::from("client").join(BUNDLE_RECEIPT)]
        );
        assert_eq!(
            fs::read(report.join("client").join(BUNDLE_RECEIPT))?,
            bundle
        );

        let build = br#"{"schema":1,"origin":"synthetic-build"}"#;
        let outside_build = root.path().join("outside-build.json");
        let build_path = active.join("companion-build.json");
        fs::write(&outside_build, build)?;
        fs::hard_link(&outside_build, &build_path)?;
        assert_eq!(
            artifacts.collect_client_from(&active),
            Err("hardlinked client build receipt in the client run".into())
        );
        assert!(!report.join("client/companion-build.json").exists());
        assert_eq!(fs::read(&outside_build)?, build);
        fs::remove_file(&build_path)?;
        fs::write(&build_path, build)?;
        let mut expected = vec![
            PathBuf::from("client").join(BUNDLE_RECEIPT),
            PathBuf::from("client/companion-build.json"),
        ];
        expected.sort();
        assert_eq!(artifacts.collect_client_from(&active)?, expected);
        assert_eq!(fs::read(report.join("client/companion-build.json"))?, build);
        Ok(())
    }

    #[test]
    fn collect_bundle_receipt_without_copying_binaries() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let active = root.path().join("active-client");
        let report = root.path().join("report");
        fs::create_dir(&active)?;
        fs::create_dir(&report)?;
        fs::create_dir(active.join("client-bundle"))?;
        fs::write(active.join("client-bundle/companion.jar"), b"binary")?;
        fs::write(active.join("client-bundle/testkit.jar"), b"binary")?;
        fs::write(active.join(BUNDLE_RECEIPT), b"receipt")?;
        let artifacts = RunArtifacts {
            directory: report.clone(),
            client_directory: active.clone(),
            scenario_root: root.path().join("scenario"),
        };
        assert_eq!(
            artifacts.collect_client_from(&active)?,
            vec![PathBuf::from("client/client-bundle.json")]
        );
        assert_eq!(
            fs::read(report.join("client").join(BUNDLE_RECEIPT))?,
            b"receipt"
        );
        assert!(!report.join("client/client-bundle").exists());
        Ok(())
    }
}
