# Devices: the agent and how the app reaches it

Every machine that hosts servers (the laptop, the Pi, a LAN box) runs **`moddedmc-agent`**, a small daemon. The desktop app talks only to agents, including the one on its own machine, so local and remote servers work the same way. This follows T3 Code's model: each machine runs its own server, and the app keeps an ordered list of routes to it and uses the first one that works.

## Trust (no tokens)

Only the owner controls servers. The agent decides who the caller is from how they arrived:

| Route | How the app connects | Who is trusted |
| --- | --- | --- |
| Local | `http://127.0.0.1:25599` | Anyone on loopback (it's this machine). |
| SSH | The app opens `ssh -N -L <port>:127.0.0.1:25599 <host>` with the user's own SSH config and keys, then uses the loopback route. | Loopback, as above. Whoever can SSH in already owns the box. |
| Tailscale | `http://<tailnet name or 100.x address>:25599` | The agent asks the local `tailscale` daemon who the peer is (`tailscale whois --json <ip>`). It accepts only the owner's Tailscale login (`owner` in `agent.toml`, set to this device's own login on first run). Friends sharing the node can play but cannot control. |

The agent listens on loopback and on its tailnet address only, never on `0.0.0.0`, so a plain LAN can't reach it. LAN-only machines (no Tailscale) are reached over SSH.

## Layout on a device

```
~/.moddedmc/
  agent.toml              owner login, listen port, servers root, find_in (folders holding servers the agent didn't make)
  external.json           folders external servers ran in, so they still show once stopped
  servers/<name>/         one folder per server: the pack server binary, mods/, config/, world/
    server.json           pack id and version, target, created, last started
    stats.json            written by the pack server every 2 s (MSPT, TPS, players) when started with MODDEDMC_STATS=1
    pumpkin.toml          the server's config; the agent sets only the Java port (from server.json) and, on create, offline mode, telemetry off and no Bedrock listener
  builds/<pack>-<hash>/   pack builds pushed by the app (binary + pack.lock), shared by servers
  backups/blobs/          chunks of backed-up files, zstd, named by SHA-256, shared by every server
  backups/snapshots/<name>/<id>.json  one manifest per backup: each file's chunk list
  backups/schedules.json  automatic backups per server: interval and how many to keep
```

## API (HTTP + JSON, one WebSocket per console)

| Method | Path | What |
| --- | --- | --- |
| GET | `/v1/device` | Name, OS, arch, CPU count and load (`cpu_percent`, since the previous request), RAM, disk free and total (the disk holding the servers), agent version, Tailscale name. |
| GET | `/v1/servers` | Every server folder: name, pack, state (`stopped`, `starting`, `running`, `stopping`, `crashed`), PID, port, players online. Also lists Minecraft servers running on the machine that the agent didn't start: a Java (`*.jar` or `nogui`) or Pumpkin process with a listening TCP port that answers the status ping, marked `external: true` with `program` and `folder`. Scanned at most every 10 s. Stopped external servers are listed too: folders an external server was seen running in (kept in `external.json`), and subfolders with a `server.properties` in the `find_in` folders of `agent.toml`. |
| POST | `/v1/servers` | Create a server: `{name, exe, port, pack}`. A new folder gets a `pumpkin.toml` with that port, offline mode, telemetry off and no Bedrock listener. |
| PUT | `/v1/servers/<name>/port` | `{"port": 25570}` sets the Java port for the next start. Stop the server before changing it. |
| DELETE | `/v1/servers/<name>` | Permanently removes a stopped managed server's folder, backups and backup schedule. Shared builds and other servers' backups are retained. |
| POST | `/v1/servers/<name>/start`, `/stop`, `/restart` | Starting on an occupied Java port returns 409. The message appears as `start_error` on the stopped server. `stop` sends `stop` on the console and waits; kill only after a timeout. |
| GET | `/v1/servers/<name>/stats` | Now: state, RSS, CPU, uptime, and `health` (MSPT mean and max over the last 100 ticks, TPS, tick rate, players) for pack servers. Planned: `?window=60` time series with p95/p99, chunks loaded, network bytes. |
| WS | `/v1/servers/<name>/console` | Log lines out (with the last 500 on connect), console commands in. |
| POST | `/v1/builds/<pack>-<key>` | Upload a pack build: a zip of a `moddedmc-pack` output folder (up to 1 GiB). An id that is already there returns 200 at once. |
| GET | `/v1/builds` | Uploaded builds: id, pack, version. |
| POST | `/v1/servers/<name>/deploy` | `{build}`: a stopped server runs that build from now on, and its `mods/*.mmc` are replaced with the build's. |
| GET | `/v1/servers/<name>/mods` | Drop-in mods in `mods/`: file, id and version from `mod.json`, size. |
| PUT | `/v1/servers/<name>/mods/<file>`, DELETE likewise | Add (an `.mmc` with a `mod.json`, up to 256 MiB) or remove a drop-in mod. Stopped servers only. |
| POST | `/v1/servers/<name>/backups`, GET likewise | Take and list backups of the server folder (all of it but `logs/`, `stats.json`, `session.lock` and dotfiles). Files are cut into content-defined chunks (FastCDC, about 64 KiB) stored once each, so a backup costs only what changed. A running server gets `save-off`, `save-all flush` (the agent waits for "Saved the game") and `save-on` around it. |
| POST | `/v1/servers/<name>/backups/<id>/restore` | Stopped servers only: the folder goes back to that backup, chunk hashes checked, files it didn't have removed. |
| DELETE | `/v1/servers/<name>/backups/<id>` | Removes the backup and any chunks no other backup uses. |
| PUT | `/v1/servers/<name>/backups/schedule`, GET likewise | `{"every_minutes": 360, "keep": 8}` or `null` (off). While the server runs, the agent backs it up every interval and keeps the newest `keep` automatic backups (`"scheduled": true` in the list). Backups taken by hand are never removed by retention. |
| POST | `/v1/servers/<name>/pregen` | Start pregeneration on a running server whose pack has `port-chunky`: `{radius, center_x, center_z, circle}`. 409 when the server doesn't answer `chunky start` (no port, or a task is running). |
| GET | `/v1/servers/<name>/pregen` | Progress read from the port's `[Chunky]` lines: state (`idle`, `running`, `paused`, `finished`, `cancelled`), world, chunks, percent, ETA, chunks per second. |
| POST | `/v1/servers/<name>/pregen/pause`, `/continue`, `/cancel` | Control the running task. |

Stats come from the server itself: pack servers started with `MODDEDMC_STATS=1` write `stats.json` every two seconds (`engine/moddedmc-host/src/live_stats.rs`). The agent never polls with game commands.

The server list also reports `update_pending`: true for a running managed server when the executable it would start next differs from its launch file (size or modification time). Installing a new runtime swaps a freshly written executable into place; the agent checks only file metadata when polling and clears the flag after restarting. Stopped or external servers and older agent responses default to false.

## Run from source

After [building the server](../README.md#build-from-source), run these commands from the repository root in PowerShell for command-line hosting.

```powershell
cargo build -p moddedmc --release
.\target\release\moddedmc.exe run --dir myserver --server engine\target\pack\pack-dev.exe --tunnel playit
```

Put mods in `myserver\mods`. Link Playit once with `playit` or use `--tunnel tailscale` for the tailnet address. The console prints the join address. Telemetry starts off in new server folders.

A Playit tunnel forwards only the Java game port. With a host and Companion from a current matching source revision, leave `MODDEDMC_PACK_URL` and `MODDEDMC_PACK_TRANSPORT` unset (not blank) to use automatic in-game asset delivery where supported. The adjacent HTTP listener still has to bind on the host; it need not be publicly exposed for matching clients. By default reserve the Java port and its successor locally. In direct command-line hosting you can change the listener with `MODDEDMC_PACK_BIND`; the desktop's adjacent-port preflight still expects the default pair.

For a public pack URL, an older compatible Companion without game transport, or a pack above the applicable game-delivery limits, follow the [HTTP fallback and troubleshooting guide](COMPANION.md#resource-packs-through-a-single-game-tunnel). A printed Playit address confirms the game route, not that a matching client has finished downloading and applying its required pack.

For desktop development, start the local agent from the repository root.

```powershell
cargo build -p moddedmc-agent --release
.\target\release\moddedmc-agent.exe
```

In a second terminal with Node.js installed, run `cd app`, `npm install` and `npm run tauri dev`. Use `npm run dev` for the browser preview with sample data.

## Install

### This PC

The desktop app starts the agent installed on this PC. The Windows installer includes the signed Playit daemon, which starts when needed for a tunnel. Playit still requires the user's sign-in and approval.

### Another Linux machine over SSH

**Settings → Devices → Add** saves a connection to an existing agent. It does not copy or start the agent, even if the device is unreachable. The source tree has a Linux SSH installer command in `app/src-tauri/src/install.rs`, but Settings does not offer it. Linux release binaries are tracked in [#2636](https://github.com/devmogged/moddedMC-rust/issues/2636).

For a first connection, build and start the agent from the source checkout on the Linux machine:

```sh
cargo build --release -p moddedmc-agent
./target/release/moddedmc-agent
```

Keep that process running while connecting. In the desktop app, open **Settings → Devices**, enter a name, select **SSH**, enter `user@host` (or an SSH config alias), and choose **Add**. The connection requires working non-interactive SSH login and expects the agent on the remote machine's loopback port `25599` by default. You do not need to expose the agent port to the network.

Pack builds are made on the laptop and pushed.

After a local runtime update, the app restarts the replaced agent if none of its managed servers are active. At launch it also compares the running agent's version with the installed release and restarts an older idle agent. If managed servers are starting, running or stopping, or the app cannot confirm their state, it leaves the agent running and retries at the next launch.

Local runtime updates skip programs whose SHA-256 already matches. If the installed program matches a patch base in the release manifest, the app downloads the zstd patch and verifies the reconstructed program before swapping it in. If the patch is unavailable or fails, it downloads the full gzip copy, then the plain executable if necessary. Older releases without patch or gzip metadata still install.

## Before a Windows release rehearsal

Freeze the previous stable release and the draft or prerelease candidate in separate, empty directories under `cache/`. For each, save the unmodified JSON from `gh api repos/devmogged/moddedMC-rust/releases/<release-id>` **outside** its download directory. Download the release's attachments only, not GitHub's source archives. Use UTF-8 without a BOM for the API responses and keep the downloaded files byte-for-byte intact.

```sh
node .github/scripts/release-assets.mjs cache/previous.json cache/previous cache/candidate.json cache/candidate > cache/assets.json
```

With only the first two arguments this checks the previous stable release alone. Check the exit status before using the output. The check compares every file to GitHub's SHA-256 and byte count, matches the installer and signature sidecar to the updater URLs and signatures, and verifies both Windows programs against `runtime.json`. It expands gzip downloads and reconstructs any candidate deltas against the previous executables (requires `zstd` on PATH). Only the v0.1.0 baseline may omit the companion and gzip copies. If a Companion is present, the preflight uses Python 3 (`python` on PATH) to read its packaged Fabric manifest and client entrypoint header without unpacking or running the JAR. This is a structural check, not a Fabric install or join. The bundle ID binds the release ID, tag and sorted file names, sizes and hashes. Recheck the same inputs after testing; a changed ID needs a new run.

This checks **assets only**. It neither verifies the installer signature cryptographically nor installs, launches or promotes a release. Keep the normal updater signature checks. Record both bundle IDs, hashes, build and test run IDs alongside the following evidence for [#2894](https://github.com/devmogged/moddedMC-rust/issues/2894):

1. Install into a clean Windows profile from the candidate assets only. Verify the runtime hashes, join with the matching companion, play, save and check the inventory and world after a cold restart. A server-list ping is not a join.
2. In a separate profile, make a world on the previous release. Stop the server, take an agent backup, record its ID and retain an independent compatible copy with the old release. Update in place and check the same world and inventory.
3. On a disposable stopped server, time the [restore request](#api-http--json-one-websocket-per-console), then boot the **old release with its matching saved copy** and verify the saved state. Rolling back only the executable is not a restore. Missing required mods must be rejected without changing the save ([#2893](https://github.com/devmogged/moddedMC-rust/issues/2893)).
