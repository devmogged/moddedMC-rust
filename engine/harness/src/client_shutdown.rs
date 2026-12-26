//! Strict, bounded teardown for the owned graphical-client launcher.
use std::time::Duration;

use serde_json::json;

use crate::{client_process::OwnedLauncher, client_wire::Wire};

const SHUTDOWN_REQUEST_MS: u64 = 30_000;
const SHUTDOWN_EXIT_GRACE: Duration = Duration::from_secs(30);

/// This is deliberately the only wire request made during teardown.
///
/// An optional metric request that times out can invalidate the control stream.
/// Never replay an ambiguous shutdown; wait for exit and clean up only the owned launcher.
pub fn shutdown_owned_client(launcher: &mut OwnedLauncher, wire: &mut Wire) -> Result<(), String> {
    shutdown_with_deadlines(launcher, wire, SHUTDOWN_REQUEST_MS, SHUTDOWN_EXIT_GRACE)
}

fn shutdown_with_deadlines(
    launcher: &mut OwnedLauncher,
    wire: &mut Wire,
    request_ms: u64,
    exit_grace: Duration,
) -> Result<(), String> {
    let acknowledgement = wire
        .request("shutdown", &json!({}), request_ms)
        .map_err(|error| format!("client shutdown request failed: {error}"))
        .and_then(|reply| {
            if reply.status == "PASS" && reply.result["exiting"].as_bool() == Some(true) {
                Ok(())
            } else {
                Err("client did not acknowledge shutdown".into())
            }
        });
    let acknowledgement_detail = acknowledgement
        .as_ref()
        .err()
        .map_or_else(String::new, |error| format!("; {error}"));

    match launcher.wait(exit_grace) {
        Ok(status) if status.success() => acknowledgement,
        Ok(status) => Err(format!(
            "client launcher exited unsuccessfully: {status}{acknowledgement_detail}"
        )),
        Err(wait_error) => match launcher.terminate() {
            Ok(()) => Err(format!(
                "client launcher did not stop after shutdown and was terminated: {wait_error}{acknowledgement_detail}"
            )),
            Err(cleanup_error) => Err(format!(
                "client launcher did not stop after shutdown: {wait_error}; owned cleanup failed: {cleanup_error}{acknowledgement_detail}"
            )),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        error::Error,
        fs,
        io::{BufRead as _, BufReader, Write as _},
        net::TcpListener,
        path::PathBuf,
        process::Command,
        thread,
        time::Instant,
    };

    type TestResult<T> = Result<T, Box<dyn Error + Send + Sync>>;
    const SIGNAL: &str = "MMC_SHUTDOWN_FIXTURE_SIGNAL";
    const MODE: &str = "MMC_SHUTDOWN_FIXTURE_MODE";

    #[derive(Clone, Copy)]
    enum Response {
        Accepted,
        Invalid,
        Refused,
        Dropped,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ExitMode {
        Clean,
        Failed,
        Stuck,
    }

    // The only spawned executable in these fixtures is this test binary itself.
    // It exits immediately when invoked as an ordinary unit test.
    #[test]
    fn fixture_child() -> TestResult<()> {
        let Some(signal) = std::env::var_os(SIGNAL) else {
            return Ok(());
        };
        let signal = PathBuf::from(signal);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !signal.is_file() {
            if Instant::now() >= deadline {
                return Err("synthetic child timed out".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
        if std::env::var(MODE).is_ok_and(|mode| mode == "failed") {
            return Err("synthetic child reported failure".into());
        }
        Ok(())
    }

    fn exercise(response: Response, mode: ExitMode) -> TestResult<(Result<(), String>, bool)> {
        let directory = tempfile::tempdir()?;
        let signal = directory.path().join("exit");
        let mut child = Command::new(std::env::current_exe()?);
        child
            .args(["--exact", "client_shutdown::tests::fixture_child"])
            .env(SIGNAL, &signal)
            .env(
                MODE,
                if mode == ExitMode::Failed {
                    "failed"
                } else {
                    "clean"
                },
            );
        let mut launcher = OwnedLauncher::spawn(child, &directory.path().join("child.log"))?;

        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let mut wire = Wire::connect(listener.local_addr()?.port(), Duration::from_secs(1))?;
        // The connection has already completed, so accept cannot wait for a new peer.
        let (mut peer, _) = listener.accept()?;
        peer.set_read_timeout(Some(Duration::from_secs(2)))?;
        peer.set_write_timeout(Some(Duration::from_secs(2)))?;
        let worker = thread::spawn(move || -> TestResult<()> {
            let mut line = String::new();
            BufReader::new(peer.try_clone()?).read_line(&mut line)?;
            let request: serde_json::Value = serde_json::from_str(&line)?;
            // In particular, no frame_stats or jvm_stats request can precede shutdown.
            assert_eq!(request["id"], "1");
            assert_eq!(request["command"], "shutdown");
            assert_eq!(request["args"], json!({}));
            assert_eq!(request["timeout_ms"], 1000);

            // Model a delayed response without a real Minecraft process or GUI.
            thread::sleep(Duration::from_millis(40));
            let reply = match response {
                Response::Accepted => Some(json!({
                    "id": "1", "status": "PASS", "result": {"exiting": true}
                })),
                Response::Invalid => Some(json!({
                    "id": "1", "status": "PASS", "result": {"exiting": false}
                })),
                Response::Refused => Some(json!({
                    "id": "1", "status": "FAIL", "result": {},
                    "error": {"code": "TEST", "message": "synthetic refusal"}
                })),
                Response::Dropped => None,
            };
            if let Some(reply) = reply {
                serde_json::to_writer(&mut peer, &reply)?;
                peer.write_all(b"\n")?;
            }
            drop(peer);
            if mode != ExitMode::Stuck {
                fs::write(signal, b"exit")?;
            }
            Ok(())
        });

        let grace = if mode == ExitMode::Stuck {
            Duration::from_millis(150)
        } else {
            Duration::from_secs(3)
        };
        let result = shutdown_with_deadlines(&mut launcher, &mut wire, 1000, grace);
        worker
            .join()
            .map_err(|_| "synthetic loopback peer panicked")??;
        Ok((result, launcher.exited()?.is_some()))
    }

    #[test]
    fn delayed_shutdown_ack_and_clean_exit_pass() -> TestResult<()> {
        let (result, exited) = exercise(Response::Accepted, ExitMode::Clean)?;
        assert!(result.is_ok(), "{result:?}");
        assert!(exited);
        Ok(())
    }

    #[test]
    fn invalid_or_refused_ack_does_not_pass_even_with_clean_exit() -> TestResult<()> {
        for response in [Response::Invalid, Response::Refused, Response::Dropped] {
            let (result, exited) = exercise(response, ExitMode::Clean)?;
            assert!(result.is_err());
            assert!(exited);
        }
        Ok(())
    }

    #[test]
    fn unclean_launcher_exit_is_still_a_failure() -> TestResult<()> {
        let (result, exited) = exercise(Response::Accepted, ExitMode::Failed)?;
        assert!(result.is_err_and(|error| error.contains("exited unsuccessfully")));
        assert!(exited);
        Ok(())
    }

    #[test]
    fn acknowledged_but_stuck_owned_process_is_terminated_and_fails() -> TestResult<()> {
        let (result, exited) = exercise(Response::Accepted, ExitMode::Stuck)?;
        assert!(result.is_err_and(|error| error.contains("was terminated")));
        assert!(exited);
        Ok(())
    }
}
