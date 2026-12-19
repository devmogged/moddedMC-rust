//! Installing the device agent on a Linux machine over SSH (docs/DEVICES.md, "Install"):
//! copy the binary for its architecture, write `agent.toml` with this user as the owner, and
//! run it as a systemd user service that keeps running without a login session.

use std::{fs::File, io::Read as _, path::PathBuf, process::Stdio};

use tokio::process::Command;

/// The local agent binary for this Linux architecture. A source checkout can
/// build it with `cargo zigbuild --release --target <triple> -p moddedmc-agent`.
fn agent_binary(triple: &str) -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("MODDEDMC_AGENT_DIR") {
        let path = PathBuf::from(dir).join(triple).join("moddedmc-agent");
        if path.exists() {
            return checked_agent_binary(path, triple);
        }
    }
    let checkout = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let path = checkout
        .join("target")
        .join(triple)
        .join("release")
        .join("moddedmc-agent");
    if path.exists() {
        checked_agent_binary(path, triple)
    } else {
        Err(format!(
            "No agent build for {triple}. Build it with: cargo zigbuild --release --target {triple} -p moddedmc-agent"
        ))
    }
}

const ELF64_HEADER_SIZE: usize = 64;

/// Reject local staging mistakes before copying any files to the device.
fn checked_agent_binary(path: PathBuf, triple: &str) -> Result<PathBuf, String> {
    if !path.is_file() {
        return Err(format!("Not a regular agent file: {}", path.display()));
    }
    let mut header = [0; ELF64_HEADER_SIZE];
    File::open(&path)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|error| format!("Could not read agent file {}: {error}", path.display()))?;
    if !matches_agent_header(&header, triple) {
        return Err(format!(
            "The agent file at {} is not a 64-bit ELF executable for {triple}. Use the agent build matching the device architecture.",
            path.display()
        ));
    }
    Ok(path)
}

fn matches_agent_header(header: &[u8; ELF64_HEADER_SIZE], triple: &str) -> bool {
    let expected_machine = match triple {
        "x86_64-unknown-linux-gnu" => 62,
        "aarch64-unknown-linux-gnu" => 183,
        _ => return false,
    };
    // ELF64, little-endian, current ident version. Type 3 allows PIE binaries.
    header.starts_with(b"\x7fELF\x02\x01\x01")
        && matches!(u16::from_le_bytes([header[16], header[17]]), 2 | 3)
        && u16::from_le_bytes([header[18], header[19]]) == expected_machine
        && u32::from_le_bytes([header[20], header[21], header[22], header[23]]) == 1
        && usize::from(u16::from_le_bytes([header[52], header[53]])) == ELF64_HEADER_SIZE
}

const UNIT: &str = "[Unit]
Description=moddedMC device agent
After=network-online.target

[Service]
ExecStart=%h/.moddedmc/bin/moddedmc-agent
Restart=on-failure

[Install]
WantedBy=default.target
";

fn command(program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command
}

async fn ssh(destination: &str, script: &str) -> Result<String, String> {
    let output = command("ssh")
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=8",
            destination,
            script,
        ])
        .output()
        .await
        .map_err(|_| "Can't run ssh. Is OpenSSH installed?".to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(stderr
            .lines()
            .last()
            .unwrap_or("ssh failed")
            .trim()
            .to_string())
    }
}

/// This machine's Tailscale login, which becomes the agent's owner.
async fn tailscale_login() -> Option<String> {
    let output = command("tailscale")
        .args(["status", "--json", "--peers=false"])
        .output()
        .await
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let user = value["Self"]["UserID"].as_u64()?;
    value["User"][user.to_string()]["LoginName"]
        .as_str()
        .map(str::to_owned)
}

/// A TOML basic string: the login is the only value that comes from outside.
fn toml_string(value: &str) -> String {
    toml::Value::String(value.to_string()).to_string()
}

#[tauri::command]
pub async fn install_agent(destination: String) -> Result<String, String> {
    let destination = destination.trim().to_string();
    if destination.is_empty()
        || destination.starts_with('-')
        || destination.contains(char::is_whitespace)
    {
        return Err("That isn't an SSH destination.".into());
    }
    let system = ssh(&destination, "uname -sm")
        .await
        .map_err(|e| format!("Can't log in to {destination} with a key: {e}"))?;
    let triple = match system.as_str() {
        "Linux aarch64" => "aarch64-unknown-linux-gnu",
        "Linux x86_64" => "x86_64-unknown-linux-gnu",
        other => {
            return Err(format!(
                "{destination} runs {other}; the agent installs on Linux only."
            ));
        }
    };
    let binary = agent_binary(triple)?;

    ssh(
        &destination,
        "mkdir -p ~/.moddedmc/bin ~/.config/systemd/user",
    )
    .await?;
    let output = command("scp")
        .args(["-q", "-o", "BatchMode=yes"])
        .arg(&binary)
        .arg(format!("{destination}:.moddedmc/bin/moddedmc-agent.new"))
        .output()
        .await
        .map_err(|_| "Can't run scp. Is OpenSSH installed?".to_string())?;
    if !output.status.success() {
        return Err(format!(
            "Copying the agent failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }

    // An existing agent.toml stays: it may name a different owner on purpose.
    let config = match tailscale_login().await {
        Some(login) => format!(
            "test -e ~/.moddedmc/agent.toml || printf 'owner = %s\\nport = 25599\\nservers_root = \"%s\"\\n' '{}' \"$HOME/.moddedmc/servers\" > ~/.moddedmc/agent.toml",
            toml_string(&login).replace('\'', "")
        ),
        None => String::from(":"),
    };
    let script = format!(
        "set -e
cd ~/.moddedmc/bin && chmod +x moddedmc-agent.new && mv moddedmc-agent.new moddedmc-agent
{config}
cat > ~/.config/systemd/user/moddedmc-agent.service <<'UNIT'
{UNIT}UNIT
loginctl enable-linger \"$USER\" 2>/dev/null || echo no-linger
systemctl --user daemon-reload
systemctl --user enable moddedmc-agent >/dev/null 2>&1
systemctl --user restart moddedmc-agent"
    );
    let result = ssh(&destination, &script).await?;
    Ok(if result.contains("no-linger") {
        "Installed. It stops when you log out there: run `sudo loginctl enable-linger $USER` once."
            .into()
    } else {
        "Installed and running.".into()
    })
}

#[cfg(test)]
mod agent_binary_tests {
    use super::{ELF64_HEADER_SIZE, checked_agent_binary, matches_agent_header};

    const X64: &str = "x86_64-unknown-linux-gnu";
    const ARM64: &str = "aarch64-unknown-linux-gnu";

    fn elf(kind: u16, machine: u16) -> [u8; ELF64_HEADER_SIZE] {
        let mut header = [0; ELF64_HEADER_SIZE];
        header[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        header[16..18].copy_from_slice(&kind.to_le_bytes());
        header[18..20].copy_from_slice(&machine.to_le_bytes());
        header[20..24].copy_from_slice(&1u32.to_le_bytes());
        header[52..54].copy_from_slice(&64u16.to_le_bytes());
        header
    }

    #[test]
    fn accepts_matching_executable_and_pie_headers() {
        for kind in [2, 3] {
            assert!(matches_agent_header(&elf(kind, 62), X64));
            assert!(matches_agent_header(&elf(kind, 183), ARM64));
        }
    }

    #[test]
    fn rejects_the_wrong_architecture_and_foreign_or_unknown_targets() {
        assert!(!matches_agent_header(&elf(2, 62), ARM64));
        assert!(!matches_agent_header(&elf(3, 183), X64));
        assert!(!matches_agent_header(&elf(2, 62), "x86_64-pc-windows-gnu"));
    }

    #[test]
    fn rejects_non_executable_or_unsupported_elf_headers() {
        assert!(!matches_agent_header(&[0; ELF64_HEADER_SIZE], X64));
        assert!(!matches_agent_header(&elf(1, 62), X64));
        let mut header = elf(2, 62);
        header[4] = 1;
        assert!(!matches_agent_header(&header, X64));
        header[4] = 2;
        header[5] = 2;
        assert!(!matches_agent_header(&header, X64));
    }
    #[test]
    fn rejects_inconsistent_main_version_or_header_size() {
        let mut header = elf(2, 62);
        header[20..24].copy_from_slice(&2u32.to_le_bytes());
        assert!(!matches_agent_header(&header, X64));

        header[20..24].copy_from_slice(&1u32.to_le_bytes());
        header[52..54].copy_from_slice(&63u16.to_le_bytes());
        assert!(!matches_agent_header(&header, X64));
    }

    #[test]
    fn rejects_a_regular_file_with_every_truncated_elf64_header_length() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("moddedmc-agent");
        let correct = elf(3, 183);
        for length in 20..ELF64_HEADER_SIZE {
            std::fs::write(&path, &correct[..length])?;
            let result = checked_agent_binary(path.clone(), ARM64);
            assert!(
                matches!(result, Err(ref error) if error.contains("Could not read agent file")),
                "the incomplete {length}-byte header was not rejected: {result:?}"
            );
        }
        std::fs::write(&path, correct)?;
        assert_eq!(checked_agent_binary(path.clone(), ARM64), Ok(path));
        Ok(())
    }
}
