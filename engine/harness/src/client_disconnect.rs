//! A warm client can be reused only after an acknowledged disconnect.
use serde_json::json;

use crate::client_wire::{Reply, Wire};

const DISCONNECT_TIMEOUT_MS: u64 = 30_000;

pub fn require_disconnected(reply: &Reply) -> Result<(), String> {
    if reply.status == "PASS" && reply.result["connected"].as_bool() == Some(false) {
        Ok(())
    } else {
        Err("client did not acknowledge a disconnected state".into())
    }
}

/// Send a single disconnect request. The caller must not reuse the client on failure.
pub fn disconnect_for_reuse(wire: &mut Wire) -> Result<(), String> {
    disconnect_with_timeout(wire, DISCONNECT_TIMEOUT_MS)
}

fn disconnect_with_timeout(wire: &mut Wire, timeout_ms: u64) -> Result<(), String> {
    let reply = wire
        .request("disconnect", &json!({}), timeout_ms)
        .map_err(|error| format!("client disconnect request failed: {error}"))?;
    require_disconnected(&reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        error::Error,
        io::{BufRead as _, BufReader, Write as _},
        net::{Shutdown, TcpListener},
        thread,
        time::Duration,
    };

    type TestResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

    fn exercise(response: Option<serde_json::Value>) -> TestResult<Result<(), String>> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let mut wire = Wire::connect(listener.local_addr()?.port(), Duration::from_secs(1))?;
        let (mut peer, _) = listener.accept()?;
        peer.set_read_timeout(Some(Duration::from_secs(3)))?;
        peer.set_write_timeout(Some(Duration::from_secs(3)))?;
        let worker = thread::spawn(move || -> TestResult<()> {
            let mut reader = BufReader::new(peer.try_clone()?);
            let mut line = String::new();
            reader.read_line(&mut line)?;
            let request: serde_json::Value = serde_json::from_str(&line)?;
            assert_eq!(request["id"], "1");
            assert_eq!(request["command"], "disconnect");
            assert_eq!(request["args"], json!({}));
            assert_eq!(request["timeout_ms"], 1000);

            if let Some(mut response) = response {
                response["id"] = request["id"].clone();
                serde_json::to_writer(&mut peer, &response)?;
                peer.write_all(b"\n")?;
                // The caller drops its wire after this one acknowledged or refused request.
                // A replay would be a second line instead of EOF.
                line.clear();
                assert_eq!(
                    reader.read_line(&mut line)?,
                    0,
                    "disconnect request replayed"
                );
            } else {
                peer.shutdown(Shutdown::Both)?;
            }
            Ok(())
        });

        let result = disconnect_with_timeout(&mut wire, 1000);
        drop(wire);
        worker
            .join()
            .map_err(|_| "synthetic disconnect peer panicked")??;
        Ok(result)
    }

    #[test]
    fn disconnected_ack_allows_reuse() -> TestResult<()> {
        let result = exercise(Some(json!({"status":"PASS","result":{"connected":false}})))?;
        assert!(result.is_ok());
        Ok(())
    }

    #[test]
    fn pass_without_explicit_disconnected_state_does_not_allow_reuse() -> TestResult<()> {
        for result in [
            json!({}),
            json!({"connected":true}),
            json!({"connected":"false"}),
        ] {
            let actual = exercise(Some(json!({"status":"PASS","result":result})))?;
            assert!(actual.is_err_and(|error| error.contains("disconnected state")));
        }
        Ok(())
    }

    #[test]
    fn refusal_or_transport_loss_does_not_allow_reuse() -> TestResult<()> {
        for status in ["FAIL", "BLOCKED", "MANUAL_REVIEW"] {
            let refused = exercise(Some(json!({
                "status":status,"result":{"connected":false},
                "error":{"code":"TEST","message":"synthetic refusal"}
            })))?;
            assert!(refused.is_err_and(|error| error.contains("disconnected state")));
        }
        let dropped = exercise(None)?;
        assert!(dropped.is_err_and(|error| error.contains("disconnect request failed")));
        Ok(())
    }
}
