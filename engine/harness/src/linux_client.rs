//! Linux owner of the stock launcher. Closing the harness pipe also tears down the client.

use std::ffi::OsString;
use std::io::{self, Read as _};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

pub const MODE: &str = "__owned-linux-client";
const POLL: Duration = Duration::from_millis(25);
const CLEANUP: Duration = Duration::from_secs(4);

/// The private child mode receives a liveness pipe and structured arguments.
/// The testkit secret stays in the inherited environment.
pub fn supervise(mut args: impl Iterator<Item = OsString>) -> io::Result<u8> {
    let program = args
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing client launcher"))?;
    // SAFETY: this short-lived process owns only the client subtree. Orphaned
    // descendants of that launch should be adopted here instead of PID 1.
    syscall(unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1_usize, 0_usize, 0_usize, 0_usize) })?;
    let (closed, parent) = mpsc::channel::<()>();
    let _watch = std::thread::Builder::new()
        .name("client-owner-pipe".into())
        .spawn(move || {
            let _ = io::stdin().read_exact(&mut [0]);
            let _ = closed.send(());
        })?;
    let mut launcher = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .process_group(0)
        .env("MODDEDMC_TESTKIT_OWNED_LINUX", "1")
        .spawn()?;
    let group = libc::pid_t::try_from(launcher.id()).map_err(io::Error::other)?;
    let observed = observe(&launcher, &parent);
    // An externally reaped process no longer reserves its group number. Do not
    // signal that number if this supervisor lost kernel ownership of the child.
    if observed.as_ref().is_err_and(|error| error.raw_os_error() == Some(libc::ECHILD)) {
        return Err(io::Error::from_raw_os_error(libc::ECHILD));
    }
    // SAFETY: process_group(0) gave this exact unreaped child its own group.
    // The group ID is still reserved until we wait on the leader below.
    let killed = signal_result(unsafe { libc::killpg(group, libc::SIGKILL) });
    let status = wait_launcher(&mut launcher);
    let descendants = reap_descendants();
    observed?;
    killed?;
    descendants?;
    let status = status?;
    Ok(status.code().and_then(|code| u8::try_from(code).ok()).unwrap_or(1))
}

fn observe(launcher: &Child, parent: &mpsc::Receiver<()>) -> io::Result<()> {
    loop {
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        // SAFETY: waitid writes to this initialized buffer and WNOWAIT keeps the
        // observed leader under our exclusive supervision for group cleanup.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                launcher.id(),
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if let Err(error) = syscall(result) {
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        // SAFETY: waitid succeeded; with no pending status si_pid stays zero.
        if unsafe { info.assume_init().si_pid() } != 0 {
            return Ok(());
        }
        if parent.recv_timeout(POLL) != Err(RecvTimeoutError::Timeout) {
            return Ok(());
        }
    }
}

fn wait_launcher(child: &mut Child) -> io::Result<std::process::ExitStatus> {
    let deadline = Instant::now() + CLEANUP;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "client launcher did not exit"));
        }
        std::thread::sleep(POLL);
    }
}

fn reap_descendants() -> io::Result<()> {
    let deadline = Instant::now() + CLEANUP;
    loop {
        let children = std::fs::read_to_string("/proc/thread-self/children")?;
        for id in children.split_ascii_whitespace() {
            let pid: libc::pid_t = id.parse().map_err(io::Error::other)?;
            if pid <= 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid child PID"));
            }
            // SAFETY: procfs is listing this supervisor's own direct children.
            // The PID is reserved until this same thread reaps it below.
            signal_result(unsafe { libc::kill(pid, libc::SIGKILL) })?;
        }
        loop {
            // SAFETY: waitpid(-1) waits only for this process's own children.
            let result = unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) };
            if result > 0 {
                continue;
            }
            if result == 0 {
                break;
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::ECHILD) => return Ok(()),
                Some(libc::EINTR) => continue,
                _ => return Err(error),
            }
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "client descendants did not exit"));
        }
        std::thread::sleep(POLL);
    }
}

fn syscall(result: libc::c_int) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn signal_result(result: libc::c_int) -> io::Result<()> {
    match syscall(result) {
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => Ok(()),
        outcome => outcome,
    }
}
