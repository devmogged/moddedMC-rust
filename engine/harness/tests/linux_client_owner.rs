#![cfg(target_os = "linux")]

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(10);

#[test]
fn closing_the_owner_pipe_reaps_a_detached_daemon() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let pid_file = directory.path().join("daemon.pid");
    let mut owner = Command::new(env!("CARGO_BIN_EXE_moddedmc-harness"))
        .args([
            "__owned-linux-client",
            "sh",
            "-c",
            r#"setsid -f sh -c 'printf %s "$$" > "$1"; exec sleep 30' sh "$1"; exec sleep 30"#,
            "client",
        ])
        .arg(&pid_file)
        .stdin(Stdio::piped())
        .spawn()?;

    let detached = wait_for_pid(&pid_file);
    let was_live = detached.as_ref().is_ok_and(|process| process.exists());
    drop(owner.stdin.take());
    let status = wait_for_owner(&mut owner);
    let detached = detached?;
    assert!(
        was_live,
        "the detached JVM stand-in was not alive before teardown"
    );
    assert!(
        !status?.success(),
        "the long-lived foreground client was not stopped"
    );
    assert!(
        !detached.exists(),
        "the detached JVM stand-in was not collected"
    );
    Ok(())
}

#[test]
fn nonzero_launcher_exit_reaps_detached_daemon_with_parent_pipe_open() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let pid_file = directory.path().join("daemon.pid");
    let release = directory.path().join("exit-request");
    let mut owner = Command::new(env!("CARGO_BIN_EXE_moddedmc-harness"))
        .args([
            "__owned-linux-client",
            "sh",
            "-c",
            r#"setsid -f sh -c 'printf %s "$$" > "$1"; exec sleep 30' sh "$1"
i=0
while [ "$i" -lt 200 ]; do
    if [ -f "$2" ]; then exit 23; fi
    i=$((i+1))
    sleep 0.05
done
exit 24"#,
            "client",
        ])
        .arg(&pid_file)
        .arg(&release)
        .stdin(Stdio::piped())
        .spawn()?;

    // Let the launcher report a failure only after observing its actual
    // detached child alive. Keep the owner pipe open through the wait so
    // parent loss cannot masquerade as detection of the launcher failure.
    let result = (|| -> io::Result<_> {
        let detached = wait_for_pid(&pid_file)?;
        if !detached.exists() {
            return Err(io::Error::other("detached JVM stand-in was not alive"));
        }
        std::fs::write(&release, b"exit")?;
        let status = wait_for_owner(&mut owner)?;
        Ok((detached, status, owner.stdin.is_some()))
    })();
    drop(owner.stdin.take());
    if result.is_err() {
        // On a failed observation, still give our own guard a bounded chance
        // to perform its existing parent-loss cleanup. The synthetic shell
        // and detached sleep also have their own finite lifetimes.
        let _ = wait_for_owner(&mut owner);
    }
    let (detached, status, pipe_was_open) = result?;
    assert!(
        pipe_was_open,
        "the parent pipe closed before the launcher exited"
    );
    assert_eq!(
        status.code(),
        Some(23),
        "the exact launcher failure was lost"
    );
    assert!(
        !detached.exists(),
        "the live detached JVM stand-in survived launcher failure"
    );
    Ok(())
}

fn wait_for_pid(file: &Path) -> io::Result<PathBuf> {
    let deadline = Instant::now() + LIMIT;
    loop {
        match std::fs::read_to_string(file) {
            Ok(value) if !value.is_empty() => return Ok(Path::new("/proc").join(value)),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "daemon did not start",
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_for_owner(owner: &mut Child) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + LIMIT;
    loop {
        if let Some(status) = owner.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "owner did not exit",
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
