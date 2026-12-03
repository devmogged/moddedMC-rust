//! Owned launcher lifecycle and external process measurements.

use std::{
    fs::OpenOptions,
    io::{Read as _, Seek as _, SeekFrom},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;

const POLL: Duration = Duration::from_millis(25);
const METRIC_TIMEOUT: Duration = Duration::from_secs(10);

pub struct OwnedLauncher {
    child: Child,
}

impl OwnedLauncher {
    /// The launcher is a foreground supervisor responsible for its JVM and
    /// must terminate its children if forcibly stopped.
    pub fn spawn(mut command: Command, log: &Path) -> Result<Self, String> {
        let output = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(log)
            .map_err(|error| format!("opening {}: {error}", log.display()))?;
        command
            .stdin(Stdio::null())
            .stdout(output.try_clone().map_err(|error| error.to_string())?)
            .stderr(output);
        hide_console(&mut command);
        let child = command
            .spawn()
            .map_err(|error| format!("starting launcher: {error}"))?;
        Ok(Self { child })
    }

    #[must_use]
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    pub fn exited(&mut self) -> Result<Option<ExitStatus>, String> {
        self.child.try_wait().map_err(|error| error.to_string())
    }

    pub fn wait(&mut self, timeout: Duration) -> Result<ExitStatus, String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.exited()? {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                return Err(format!("launcher PID {} did not exit", self.id()));
            }
            thread::sleep(POLL);
        }
    }

    pub fn terminate(&mut self) -> Result<(), String> {
        if self.exited()?.is_none() {
            self.child.kill().map_err(|error| error.to_string())?;
            self.wait(Duration::from_secs(10))?;
        }
        Ok(())
    }
}

impl Drop for OwnedLauncher {
    fn drop(&mut self) {
        let _ = self.terminate();
    }
}

#[cfg_attr(
    not(windows),
    expect(
        clippy::missing_const_for_fn,
        clippy::needless_pass_by_ref_mut,
        reason = "no-op off Windows"
    )
)]
fn hide_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = command;
}

/// Bound optional metric probes as well: a missing or hanging utility must
/// not prevent teardown. Redirect to a scratch file to avoid blocked pipes.
fn output(mut command: Command) -> Option<String> {
    let mut scratch = tempfile::tempfile().ok()?;
    command
        .stdin(Stdio::null())
        .stdout(scratch.try_clone().ok()?)
        .stderr(Stdio::null());
    hide_console(&mut command);
    let mut child = command.spawn().ok()?;
    let deadline = Instant::now() + METRIC_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => thread::sleep(POLL),
            _ => {
                if child.kill().is_ok() {
                    let _ = child.wait();
                }
                return None;
            }
        }
    }
    scratch.seek(SeekFrom::Start(0)).ok()?;
    let mut result = String::new();
    scratch.take(1024 * 1024).read_to_string(&mut result).ok()?;
    Some(result)
}

#[derive(Debug)]
pub struct ProcessSample {
    pub ram_bytes: u64,
    cpu_seconds: f64,
    at: Instant,
}

impl ProcessSample {
    #[must_use]
    pub fn capture(pid: u32) -> Option<Self> {
        #[cfg(windows)]
        let (ram_bytes, cpu_seconds) = {
            let mut command = Command::new("powershell.exe");
            command.args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "$p=Get-Process -Id {pid} -ErrorAction Stop; [Console]::WriteLine($p.WorkingSet64.ToString([Globalization.CultureInfo]::InvariantCulture)); [Console]::WriteLine($p.TotalProcessorTime.TotalSeconds.ToString([Globalization.CultureInfo]::InvariantCulture))"
                ),
            ]);
            let output = output(command)?;
            let mut lines = output.lines();
            (
                lines.next()?.trim().parse().ok()?,
                lines.next()?.trim().parse().ok()?,
            )
        };
        #[cfg(not(windows))]
        let (ram_bytes, cpu_seconds) = {
            let mut command = Command::new("ps");
            command.args(["-p", &pid.to_string(), "-o", "rss=", "-o", "time="]);
            let output = output(command)?;
            let mut words = output.split_whitespace();
            let ram = words.next()?.parse::<u64>().ok()?.checked_mul(1024)?;
            (ram, cpu_time(words.next()?)?)
        };
        Some(Self {
            ram_bytes,
            cpu_seconds,
            at: Instant::now(),
        })
    }

    #[must_use]
    pub fn cpu_percent_since(&self, start: &Self) -> Option<f64> {
        let elapsed = self.at.checked_duration_since(start.at)?.as_secs_f64();
        let cpus = thread::available_parallelism().ok()?.get() as f64;
        let consumed = self.cpu_seconds - start.cpu_seconds;
        if elapsed <= 0.0 || !consumed.is_finite() || consumed < 0.0 {
            return None;
        }
        Some(consumed / elapsed / cpus * 100.0)
    }
}

#[cfg(not(windows))]
fn cpu_time(text: &str) -> Option<f64> {
    let (days, clock) = text.split_once('-').unwrap_or(("0", text));
    let mut total = 0.0;
    for field in clock.split(':') {
        total = total * 60.0 + field.parse::<f64>().ok()?;
    }
    Some(days.parse::<f64>().ok()? * 86400.0 + total)
}

/// Device-wide values, not an attribution of usage to the client JVM.
#[derive(Debug, Serialize)]
pub struct GpuMetrics {
    pub index: u32,
    pub utilization_percent: Option<f64>,
    pub vram_used_bytes: Option<u64>,
}

#[must_use]
pub fn gpu_metrics() -> Option<Vec<GpuMetrics>> {
    let mut command = Command::new("nvidia-smi");
    command.args([
        "--query-gpu=index,utilization.gpu,memory.used",
        "--format=csv,noheader,nounits",
    ]);
    parse_gpu_metrics(&output(command)?)
}

fn parse_gpu_metrics(text: &str) -> Option<Vec<GpuMetrics>> {
    let devices = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut fields = line.split(',').map(str::trim);
            Some(GpuMetrics {
                index: fields.next()?.parse().ok()?,
                utilization_percent: fields.next()?.parse().ok(),
                vram_used_bytes: fields
                    .next()?
                    .parse::<u64>()
                    .ok()
                    .and_then(|mib| mib.checked_mul(1024 * 1024)),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    (!devices.is_empty()).then_some(devices)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn gpu_missing_values_are_not_zero() {
        let devices = parse_gpu_metrics("0, 75, 1024\n1, [N/A], [N/A]\n").unwrap();
        assert_eq!(devices[0].utilization_percent, Some(75.0));
        assert_eq!(devices[0].vram_used_bytes, Some(1024 * 1024 * 1024));
        assert_eq!(devices[1].utilization_percent, None);
        assert_eq!(devices[1].vram_used_bytes, None);
    }

    #[test]
    #[ignore = "spawned by launcher_capture_test"]
    #[allow(clippy::print_stdout, clippy::print_stderr)]
    fn fake_launcher() {
        println!("fake client started");
        eprintln!("fake client diagnostic");
    }

    #[test]
    fn launcher_capture_test() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("launcher.log");
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args([
            "--exact",
            "client_process::tests::fake_launcher",
            "--ignored",
            "--nocapture",
        ]);
        let mut launcher = OwnedLauncher::spawn(command, &log).unwrap();
        assert!(launcher.wait(Duration::from_secs(10)).unwrap().success());
        let contents = fs::read_to_string(log).unwrap();
        assert!(contents.contains("fake client started"));
        assert!(contents.contains("fake client diagnostic"));
    }
}
