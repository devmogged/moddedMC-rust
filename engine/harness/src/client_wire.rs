//! Bounded v1 client control connection. Mutating requests are never replayed.
use std::{
    io::{BufRead as _, BufReader, Write as _},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};

const MAX_LINE: usize = 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct Reply {
    pub id: String,
    pub status: String,
    pub result: Value,
    pub error: Option<WireError>,
}

#[derive(Debug, Deserialize)]
pub struct WireError {
    pub code: String,
    pub message: String,
}

pub struct Wire {
    stream: BufReader<TcpStream>,
    next_id: u64,
    valid: bool,
}

impl Wire {
    pub fn connect(port: u16, timeout: Duration) -> Result<Self, String> {
        let stream = TcpStream::connect_timeout(
            &SocketAddrV4::new(Ipv4Addr::LOCALHOST, port).into(),
            timeout,
        )
        .map_err(|error| format!("client connection: {error}"))?;
        Ok(Self {
            stream: BufReader::new(stream),
            next_id: 1,
            valid: true,
        })
    }

    pub fn hello(&mut self, token: &str) -> Result<Reply, String> {
        let reply = self.request("hello", &json!({"protocol":1,"token":token}), 3000)?;
        if reply.status != "PASS" || reply.result["protocol"] != 1 {
            self.valid = false;
            return Err("client rejected protocol handshake".into());
        }
        Ok(reply)
    }

    pub fn request(
        &mut self,
        command: &str,
        args: &Value,
        timeout_ms: u64,
    ) -> Result<Reply, String> {
        self.request_with(command, args, timeout_ms, || Ok(()))
    }

    /// The hook runs after the request is written, while the client is
    /// processing it. Used for bounded server advancement.
    pub fn request_with(
        &mut self,
        command: &str,
        args: &Value,
        timeout_ms: u64,
        after_send: impl FnOnce() -> Result<(), String>,
    ) -> Result<Reply, String> {
        if !self.valid {
            return Err("client connection is no longer usable".into());
        }
        if !(1..=300_000).contains(&timeout_ms) || !args.is_object() {
            return Err("invalid client request arguments or timeout".into());
        }
        let result = self.exchange(command, args, timeout_ms, after_send);
        if result.is_err() {
            self.valid = false;
            let _ = self.stream.get_ref().shutdown(std::net::Shutdown::Both);
        }
        result
    }

    fn exchange(
        &mut self,
        command: &str,
        args: &Value,
        timeout_ms: u64,
        after_send: impl FnOnce() -> Result<(), String>,
    ) -> Result<Reply, String> {
        let id = self.next_id.to_string();
        self.next_id += 1;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms + 2000);
        let mut bytes = serde_json::to_vec(&json!({
            "id":id,"command":command,"args":args,"timeout_ms":timeout_ms
        }))
        .map_err(|_| "cannot encode client request")?;
        if bytes.len() >= MAX_LINE {
            return Err("client request exceeds 1 MiB".into());
        }
        bytes.push(b'\n');
        let socket = self.stream.get_mut();
        socket
            .set_write_timeout(Some(remaining(deadline)?))
            .and_then(|()| socket.write_all(&bytes))
            .map_err(|error| format!("client request write: {error}"))?;
        after_send()?;
        let mut response = Vec::new();
        loop {
            self.stream
                .get_ref()
                .set_read_timeout(Some(remaining(deadline)?))
                .map_err(|error| error.to_string())?;
            let chunk = self
                .stream
                .fill_buf()
                .map_err(|error| format!("client reply: {error}"))?;
            if chunk.is_empty() {
                return Err("client disconnected before replying".into());
            }
            let end = chunk.iter().position(|byte| *byte == b'\n');
            let count = end.map_or(chunk.len(), |index| index + 1);
            if response.len() + count > MAX_LINE {
                return Err("client reply exceeds 1 MiB".into());
            }
            response.extend_from_slice(&chunk[..count]);
            self.stream.consume(count);
            if end.is_some() {
                break;
            }
        }
        // Do not include arbitrary wire data in errors; it could contain the token.
        let reply: Reply =
            serde_json::from_slice(&response).map_err(|_| "malformed client reply")?;
        if reply.id != id
            || !reply.result.is_object()
            || !matches!(
                reply.status.as_str(),
                "PASS" | "FAIL" | "BLOCKED" | "MANUAL_REVIEW"
            )
            || (reply.status != "PASS" && reply.error.is_none())
        {
            return Err("invalid client reply id, status, result or error".into());
        }
        Ok(reply)
    }
}

fn remaining(deadline: Instant) -> Result<Duration, String> {
    let duration = deadline.saturating_duration_since(Instant::now());
    if duration.is_zero() {
        Err("client reply deadline exceeded".into())
    } else {
        Ok(duration)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::{net::TcpListener, thread};

    #[test]
    fn fake_client_handshake_and_request() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let fake = thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(socket);
            for (command, result) in [
                ("hello", json!({"protocol":1,"capabilities":["ping"]})),
                ("ping", json!({"connected":true})),
            ] {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let request: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["command"], command);
                if command == "hello" {
                    assert_eq!(request["args"]["token"], "test-secret");
                } else {
                    assert!(request["args"].get("token").is_none());
                }
                writeln!(
                    reader.get_mut(),
                    "{}",
                    json!({
                        "id":request["id"],"status":"PASS","result":result
                    })
                )
                .unwrap();
            }
        });
        let mut wire = Wire::connect(port, Duration::from_secs(2)).unwrap();
        wire.hello("test-secret").unwrap();
        let reply = wire.request("ping", &json!({}), 1000).unwrap();
        assert_eq!(reply.result["connected"], true);
        fake.join().unwrap();
    }

    #[test]
    fn wrong_reply_id_invalidates_connection() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let fake = thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(socket);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            writeln!(
                reader.get_mut(),
                "{}",
                json!({
                    "id":"wrong","status":"PASS","result":{}
                })
            )
            .unwrap();
        });
        let mut wire = Wire::connect(port, Duration::from_secs(2)).unwrap();
        assert!(wire.request("ping", &json!({}), 1000).is_err());
        assert!(wire.request("ping", &json!({}), 1000).is_err());
        fake.join().unwrap();
    }
}
