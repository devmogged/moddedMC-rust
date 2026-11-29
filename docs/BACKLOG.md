# Backlog

Pick a task, write your name and branch next to it, and move it to In progress. When it's done, move it to Done with a one-line result (numbers if there are any). Decisions behind these tasks are in [ROADMAP.md](ROADMAP.md).

Status: `todo`, `doing (<who>, <branch>)`, `done`.

## P0: foundations

Everything else depends on these.

| # | Task | Status |
| --- | --- | --- |
| F1 | Engine patch moved into commits on `devmogged/Pumpkin` (branch `moddedmc`). The engine has its own workspace and the fast `pack` profile. | done. See [STATUS.md](STATUS.md) for build times. |
| F2 | Differential harness (spec: [HARNESS.md](HARNESS.md)): run one scenario file against a real vanilla 26.3 server and against ours with the same seed and bot inputs, then diff block state, block entities, entities, inventories and selected packets. Report mismatches by position and field. | done. Verified on Windows and Linux (WSL2). See [baseline](harness-baseline.md). |
| F3 | Pack builder (spec [PACKS.md](PACKS.md)). Build the stock server binary for each target and ship the pack's mods as `.mmc` files. Cross-compile for Pi and cache builds. | doing. `moddedmc-pack build` handles local Rust mods and prebuilt files, writes `pack.lock` and caches build outputs. Next are index and git sources and a real Pi test. |
| F4 | Content model v1 per [CONTENT.md](CONTENT.md). | Step 1: frozen custom blocks, items and persistent block entities, append-only world IDs, Java carrier and item-model translation, locally generated packs, and versioned ABI tables. The Create bot rig exercises the stock protocol. A `.mmc` also ships the mod’s `data/` (recipes, loot tables, tags, loaded as built-in datapack `mod/<id>`) and its own `assets/`. Datapack tags reach gameplay tag checks for blocks and items, so tools mine mod blocks and recipes match mod items. `scripts/new-mod.ps1` scaffolds a mod that builds and passes its scenario as is. Companion view and the remaining registries follow. |
| F5 | Perf and RAM bench harness on the Pi: same seed, bot count, view distance and duration; record MSPT p50/p95/p99, RSS, disk, bytes sent per player. | todo |
| F6 | Drop-in `.mmc` ports through named, versioned ABI 1 interfaces. | done. Chunky loads before worlds, preserves progress logs and resumes from its shutdown checkpoint. Windows, seed 12345, `pack` profile, three-run medians (compiled in to drop-in). Radius 1000 (16,129 chunks) went from 28.55 s / 602 MiB to 26.30 s / 587 MiB. Radius 500 (4,225 chunks) went from 7.67 s / 476 MiB to 7.65 s / 450 MiB. Reproduce the drop-in runs with `scripts/pregen-bench.ps1 -Radius 1000 -Runs 3 -SkipJava` and repeat at radius 500. Next is the [Create interface slice](INTERFACES-PLAN.md). |

## Engine parity (buja order)

| # | Task | Status |
| --- | --- | --- |
| E1 | Audit Pumpkin against vanilla 26.3: list every missing or partial system, with the vanilla classes involved. Output `docs/parity.md`. | done (first pass, breadth): [parity.md](parity.md). Nearly every vanilla command, entity type, structure, feature and screen exists; `sequence` and `template` features now place (desert wells, deep dark and ancient city sculk, sulfur pools and springs). Fidelity is F2's job. |
| E2 | Datapack worldgen: load custom biomes, noise settings, density functions, features, structures from datapacks (Terralith, Tectonic, Incendium, Nullscape are datapacks). Harness against vanilla with the same datapacks. | planned: [E2-PLAN.md](E2-PLAN.md), stages E2a to E2e. |
| E3 | Worldgen determinism across x86_64 and aarch64 (no platform-dependent float paths). Byte-identical chunks on both. | todo |
| E4 | Lighting parity. | todo |
| E5 | Mobs: AI goals and brains per Pumpkin's planned design, spawning, loot. | todo |
| E6 | Villagers, trading, raids. | todo |
| E7 | Redstone with vanilla update order. | todo |
| E8 | Nether, End, portals, dragon fight. | todo |
| E9 | Enchanting, brewing, anvils, smithing. | todo |
| E10 | Advancements, statistics, remaining commands. | todo |
| E11 | Faster chunk generation (the Chunky port and every player wait on it). Generation is CPU bound and scales: 2,601 chunks take 44.3 s on one generation thread and 4.9 s on 16 (9x); all 32 hardware threads add only 12% (SMT). Per chunk, one thread: noise 5.9 ms, surface 2.7 ms, features 2.1 ms, lighting 0.9 ms, carvers 0.5 ms, structure references 0.29 ms, biomes 0.27 ms. With 16 threads structure references takes 2.1 ms (7x), so it contends on a lock; the others slow 1.3 to 1.4x (SMT and memory). Surface is slow because it also evaluates the ore-vein density volume for the whole chunk (vanilla does veins inside the noise pass), so density functions are about 8.6 of the 12.9 ms. Targets, biggest first: density-function evaluation for noise and veins (batch or SIMD evaluation, shared interpolation between neighbours), then the structure-references wait (threads block on a shared `OnceLock` while one computes a jigsaw start; about 8% at 16 threads). Report chunks/s on the laptop and the Pi before and after, checked against the vanilla chunk dumps in `pumpkin-world`. | todo |

## World and storage

| # | Task | Status |
| --- | --- | --- |
| W1 | Measure `pump`, Anvil and Linear on a real pregenerated world (size, write speed, load speed). | todo. First number: 16,129 chunks pregenerated with seed 12345 take 376 MB as `pump` against 197 MB of vanilla Anvil. |
| W2 | Compact format: palette packing, zstd with a trained dictionary, per-chunk content hash. | todo |
| W3 | Content-addressed chunk store with incremental, deduplicated snapshots; restore any point. | doing (claude): the agent's backups are a content-addressed store of FastCDC chunks of whole files, format-agnostic. Next: measure dedup on a real pregenerated world (W1), and cut by chunk instead of by bytes if region rewrites defeat it. |
| W4 | Lossless Anvil export and import (modded content round-trips through stand-ins plus data). | todo |
| W5 | Chunky port: parallel pregen on all cores, radius or shape, pause and resume, progress to the app. | doing (claude): `mods/chunky` (`packs/pregen`): `/chunky center\|radius\|shape square\|circle\|start\|pause\|continue\|cancel\|progress`, Chunky's selection and progress lines. Historical compiled-in results against Fabric 26.3 + Chunky 1.5.66 (-Xmx4G), seed 12345, laptop (16 cores, 32 threads), `pack` profile: radius 500 (4,225 chunks) 7.4 s / 495 MB peak vs 32.8 s / 2,674 MB; radius 1000 (16,129 chunks) 29.7 s / 589 MB vs 105.6 s / 2,263 MB, so 3.6 to 4.4 times faster at a quarter of the RAM (Java runs vary: 26.6 to 32.8 s at radius 500). See F6 for the drop-in comparison. Vanilla feature-generation parity is tracked in E2. The agent drives it (`/v1/servers/<name>/pregen`) and the app has a Pregen tab with live progress. A stopping server saves the task, and `/chunky continue` resumes it after a restart. Next: Pi numbers (E11 is parked: the owner wants everything working first). |
| W6 | Untouched-chunk elision (only after E3 proves determinism). | todo |

## Client companion and network

| # | Task | Status |
| --- | --- | --- |
| C1 | Companion skeleton (Fabric 26.3): handshake channel, capability flags, version check. | implemented: [protocol 1](COMPANION.md), tested with a headless bot and codec tests. Real-client check pending. |
| C2 | Content-hashed asset delivery: pack manifest, one-time download, delta updates, offline install from Join. | implemented: manifest and verified hash cache tested with Create and offline cache tests. Real-client pack reload pending. |
| C3 | Client chunk cache by hash. | todo |
| C4 | zstd with trained dictionary as a negotiated packet compression. | todo |
| C5 | Data-driven renderers: block models, rotating kinetic parts, belts, moving contraptions, animated entity rigs (GeckoLib-format models and animations). | todo |
| C6 | Data-driven GUIs, HUD elements, keybinds, particles. | todo |
| C7 | Server send scheduling: nearest chunks first, uplink rate shaping, view-based entity updates. | todo |

## App, agent, join

| # | Task | Status |
| --- | --- | --- |
| A1 | Device agent ([DEVICES.md](DEVICES.md)): runs on a device, lists installed and running servers, installs pack builds, start and stop, console stream, stats (MSPT, RSS, players, disk), backups. Listens on loopback and tailnet, trusts the owner's Tailscale identity; LAN through SSH. | doing (claude): `agent/` has device info, server folders, start/stop/restart, stats (RSS, CPU, MSPT, TPS, players from the pack server's `stats.json`), console WebSocket (plain text), owner check, `pumpkin.toml` port and offline-mode seeding, build upload and deploy, external (not agent-started) servers, running or stopped (remembered folders and `find_in`), SSH install from the app, per-server drop-in mods, backups (FastCDC chunks in a shared store, restore, delete with GC; a running server saves first), scheduled backups with retention (automatic backups only; manual ones stay). Next: a real-Pi install test. |
| A2 | Desktop app (Tauri 2 + React); being rebuilt per [APP-REVAMP.md](APP-REVAMP.md): devices, servers, mod browser, pack editor, deploy, console, stats, backups, pregen. Design with the impeccable skill. | doing: `app/` has the device list (local, Tailscale, SSH tunnels), server rows with live state, tick-health bars and player counts, start/stop/restart, console, performance (RSS, CPU), Join list with server-list pings, mod index, deploy a build folder, a Packs section (add a `pack.toml`, build each target with `moddedmc-pack` and its streamed output, deploy the build to a stopped server on any device), uploaded builds per device, a Mods tab per server (add or remove `.mmc` files while stopped), a Backups tab (back up, restore, remove, automatic backups: off, hourly, every 6 hours or daily, and how many to keep), a Pregen tab (radius, center, shape, live progress, pause, cancel). UI1 adds icon-derived server colours, live telemetry, performance charts, a pregeneration view, Ctrl+K and completion notifications. Device RAM usage is measured. CPU load and disk usage require more agent telemetry. Packs can be edited: add a `.mmc` or a mod crate folder, remove a mod (the `pack.toml` keeps its comments). Next: companion install for Join. |
| A3 | Join in the app: detect launchers, install the companion profile and assets, add the server to the server list, export a ZIP if needed. | implemented: official launcher, Prism and MultiMC layouts, scratch backup and retry tests, and headless Edge mock. Real launcher play test pending. |
| A4 | Brand: name, favicon, app icon, server-list icon (owner decides the name). | doing (sting-raider): the app icon is Pumpkin's logo (pumpkinmc.org/assets/icon.svg) with a green MODDED banner (`app/app-icon.png`, sizes from `npx tauri icon`). The app revamp ([APP-REVAMP.md](APP-REVAMP.md)) uses it for the splash and tray. |

## Ports

| # | Mod (latest version) | Status |
| --- | --- | --- |
| P1 | Create: kinetics, contraptions, fluids and trains. MIT code, reserved assets. | P1a: [Create .mmc](../mods/create) has shaft, small and large cogs and a creative motor. The bot verified placement, signed 2:1 and 1:1 gear transmission, a 24 RPM setting surviving restart, and stopping after a break. Andesite alloy, the shaft, cogwheel and alloy recipes, kinetic block loot tables and mineable tags load from the Create 6.0.10 (1.21.1) jar’s data (`tests/scenarios/create-data.txt`). In a no-player rig with 256 shafts and 24 checked transitions, median active process CPU across three runs was 0.234 s on moddedMC 26.3 and 0.844 s on Java Create 6.0.8 (Minecraft 1.20.1); re-measure against 6.0.10 on 1.21.1, the latest release. Stock-client visual capture is open. P1b: `mods/create/src/kinetics.rs` ports `RotationPropagator`, `KineticNetwork` and the kinetic block entity lifecycle from 6.0.10 (sources, networks, stress capacity and impact, overstress, conflict and overspeed breaks, flicker), and adds the gearbox, clutch, gearshift, andesite encased shaft, andesite casing and turntable (impact 4) with their 6.0.10 recipes and loot. Seven unit tests and `tests/scenarios/p1b-create.txt` (gearbox signs, redstone gearshift and clutch, 17 turntables overstressing a 1 RPM motor and recovering at 16, the placed shaft breaking between opposite lines, all after restart) pass, as do P1a and create-data. In-process, 24 reversals of a 256-shaft line plus 240 ticks take 58 ms and steady ticking 24 µs per tick; the process-level bench (`tests/bench/p1-create-shafts.txt`) is within noise of P1a. P1c stage 1: `moddedmc:interaction` v1 (content items used on blocks) and the mechanical belt: the connector joins two shafts, `initBelt` chains the segments, they turn with their pulleys, and breaking one turns the chain back into shafts (`tests/scenarios/p1c-belt.txt`, two unit tests). P1c stage 2: the entities movement extension and `BeltMovementHandler`: belts carry mobs, with slowness, centring, slopes and the slow-belt blocking check (the scenario carries an armor stand two blocks). P1c stage 3: `moddedmc:item_stacks` and `moddedmc:displays` v1 and `BeltInventory`: belts pick up item entities, carry them drawn as item displays, hand them to the next belt, wait at a solid block and eject them into the air (the scenario picks up, draws and ejects an ingot stack). Block use (`moddedmc:interaction` block use extension) and `moddedmc:effects` v1: an empty hand takes items off a belt, with Create's pickup sound (the scenario checks it). Next: depots, funnels, chutes and processing. |
| P2 | Saints Dragons 0.9.88 (1.20.1): rideable flying dragons, GeckoLib models. Code MIT, assets ARR. | doing (sting-raider, main): plan in [P2-DRAGONS.md](P2-DRAGONS.md). P2a is Cindervane end to end. Step 1: `moddedmc:mobs` v1 registers mob types carried by a vanilla mob, with base attributes and up to 64 KiB of mod state saved in the entity's custom data; `mods/saints-dragons` registers Cindervane (80 health, 4 armor, ravager carrier for now) and `tests/scenarios/p2a-dragons.txt` finds it with its state before and after a restart. Step 2: `moddedmc:mob_ai` v1 gives mod mob types goals that attach whenever a mob joins a world (an entity-added hook in the fork), with walking, looking and targets; Cindervane drops the ravager's goals and runs its brain's idle look and ground wander, checked before and after a restart. Next: damage and death. |
| P3 | L_Ender's Cataclysm (latest). | todo |
| P4 | Legendary Monsters (latest). | todo |
| P5 | Create addons from buja: New Age, Create Addition, Enchantment Industry, Central Kitchen, Steam 'n' Rails, Ultimate Factory, More Recipes, Copper and Zinc, Recycle. | todo |
| P6 | Rest of buja: triage into port, already vanilla, client-only (not needed), library (not needed). | todo |

### P1 Create scale benchmarks

Windows 11 on an i9-13900HX with 32 logical CPUs. Release server and Create archive from
`682eb404`, with the benchmark bot counter and Pumpkin `70453d595`. One stationary
26.3 bot, seed `20261126`, view distance 4, no Java packet compression. The MSPT readings
come from a complete 1,200-tick window after setup. RSS is the working set at the end of
the 60-second sample. CPU is server process time divided by wall time and 32 logical CPUs.
The bot counts TCP payload bytes including Minecraft packet framing.

| Workload | p50 MSPT | p95 MSPT | p99 MSPT | RSS (MiB) | CPU | Bytes per bot in 60 s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1,000 windmill blocks at 1 RPM | 4.124 | 8.381 | 16.245 | 421.6 | 0.15% | 44,821,615 |
| 1,000 windmill blocks at 1 RPM with interpolation | 3.571 | 7.248 | 13.980 | 421.6 | 0.15% | 11,499,835 |
| 304 factory blocks at 32 RPM, eight belts carrying items | 3.023 | 5.882 | 11.376 | 422.1 | 0.12% | 3,583,256 |
| Ten scheduled carriages on a four-curve loop | 3.834 | 5.630 | 10.340 | 405.2 | 0.31% | 726,931 |

From the repository root, use the release binaries and rebuilt Create archive.

```powershell
$env:CARGO_TARGET_DIR = 'N:\mmc-target\shared'
scripts\engine.ps1 build -Profile release
scripts\pack-mod.ps1 -Crate create
$env:MODDEDMC_TICK_STATS = '1200'
$env:MODDEDMC_BOT_BENCH = '1'
$bin = Join-Path $env:CARGO_TARGET_DIR 'release'
foreach ($rig in 'windmill-1000', 'factory-304', 'train-10') {
    $name = "p1-create-$rig"
    scripts\scenario.ps1 -Scenario "tests\bench\$name.txt" -RunDir "run\$name" -Seed 20261126 -Fresh -Keep -Exe "$bin\pack-dev.exe" -BotExe "$bin\moddedmc-bot.exe"
}
```

SHA-256 for the measured artifacts

- Server `3c23ba497325c1d68815ce2e7184031fbd034ac1c3d90579eaafcf4a44adb78a`
- Bot `3a7850f231bf5117003ea5971c5e92bf33d9bba6d744fbf9ffe0938a30e7d566`
- Create archive `689ebd892f6bfc0a2406edcd20d8e6bb723e5c026534a525fe1458c03000ff3d`

A separate four-second pack-profile capture contained 82,016 Set Entity Data packets,
99.3% of the captured payload. Skipping unchanged display poses saves traffic while a
contraption is parked. At steady 1 RPM every display changes each tick. Longer display
interpolation can send fewer updates for a fixed-axis windmill, with a small chord error
between endpoints and a brief lead for players who start tracking it mid-rotation. A
companion renderer could send the block palette once and then send one pose per
contraption, with client work for rendering and the join and unload lifecycle.

At 1 RPM the windmill sends up to four ticks of rotation in each display update. The
server still advances collision every tick and sends a correction on speed changes or
stalls. The interval shrinks for faster or wider windmills to keep the predicted
endpoint within half a block of the current position. Windmills with interactive parts
and separate item displays keep their per-tick updates.

The interpolated run used the same release server and bot binaries with the updated
Create archive from `94a3f6a9` plus the interpolation change. That base adds stationary
Create content since the first sample. The rig uses none of those blocks. Both runs
tracked 1,000 displays. The bot received 74% fewer bytes per minute, with the same
measured RSS and CPU. The sample does not establish a CPU or tick-time improvement.
See the [client checklist](CLIENT-CHECKS.md#create-windmill-display-interpolation-benchmark-6b6df2ab)
for visual checks. The updated archive SHA-256 was
`9ceecd9c581d0708cdd845c8f43a931681f7a220f1ba712e21b1dd27b017866a`.

A cross-version Java baseline remains open. The 26.3 bot cannot join the NeoForge
1.21.1 Create 6.0.10 reference server with the same workload and viewer.

## Done

| # | Result |
| --- | --- |
| M1 | One custom block end to end (see STATUS.md). |
| M2 | Wayshrine hand port. |
| M3 | Unchanged Fabric JAR on Pumpkin via TeaVM (kept as research; 83% of mods use Mixin, so ports are the path). |
| M4 | `moddedmc` host app with playit and Tailscale tunnels. |
