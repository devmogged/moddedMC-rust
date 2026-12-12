# moddedMC-rust

Modded Minecraft Java 26.3 on Pumpkin, a Rust server. Players use a Fabric client with the one moddedMC companion mod installed; mods run on the server, and the companion gets each server mod's content (items, models, sounds, keybinds) from the server. A vanilla client cannot join a modded server. Server owners install mods by dropping `.mmc` (Rust) or `.jar` (Fabric) files into `mods/`. Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/MOD-ABI.md](docs/MOD-ABI.md) before changing the host, the API or a mod. [CONTRIBUTING.md](CONTRIBUTING.md) has the project rules; they apply to you too.

What we never compromise on:

- **Fast and light.** The server should start in well under a second and a mod call should cost microseconds. Measure before and after anything on a hot path (`tests/bench/`, `scripts\boot-measure.ps1`).
- **Drop-in mods.** A mod built once keeps working across server builds. Never make a drop-in mod (`api/`, `mods/*`) depend on the server's build, compiler or Pumpkin's Rust types.
- **All ports are drop-in mods.** Create, bosses, dragons and other large mods use the same stable ABI and request named interface versions before worlds load. Keep mechanics in the mod and expose generic engine operations through the host. See [docs/PORTS.md](docs/PORTS.md).
- **Simple.** Take the smallest change that solves the real problem. Do not add machinery for later.

## Rules for agents

1. **Stop only what you started.** Kill a server, bot or tunnel agent only by the PID you captured when you started it. Other servers may be running on this machine.
2. **Engine changes are commits in mmc-engine.** `engine/pumpkin` is `devmogged/mmc-engine` (our Pumpkin fork), branch `moddedmc`; in an older clone run `git submodule sync` once. Commit there (conventional commits with a scope), push the branch, open engine PRs on `devmogged/mmc-engine` (base `moddedmc`; never on the old `devmogged/Pumpkin`), then commit the new submodule pointer here. Keep engine changes generic and in the Pumpkin style so upstreamable fixes can go to Pumpkin-MC; that PR is opened by a human (through the old fork `devmogged/Pumpkin`), never an agent.
3. **The ABI is append-only.** In `api/src/abi.rs`, add new fields at the end of `HostApi` or `ModApi`; never reorder, remove or change existing ones. Update docs/MOD-ABI.md in the same change.
4. **No game files in git.** Minecraft jars, assets and downloaded mods live in the ignored `cache/`.
5. **Port the latest release.** The server is Minecraft Java 26.3. Each port follows the mod's newest release on Modrinth or CurseForge, whatever loader or Minecraft version that release targets. For a listed port, `python scripts/port-progress.py --check-releases <crate>` compares the chart pin with the newest listed stable Modrinth build across loaders. Use `--json` for file hashes and exact version IDs. Verify the release against the crate description and upstream source before changing a pin, especially for repeated version numbers or CurseForge releases. Take behaviour, data and assets from that release only (never from an older jar, such as one in a local modpack), and record the version in the crate's `description`. Don't add engine support for an older version's quirks unless a planned port's latest release needs it.
6. **PowerShell 5.1 gotchas:** a native command's stderr under `$ErrorActionPreference = 'Stop'` becomes a terminating error, so run long builds through `powershell -File` from bash or without stderr redirection; `$PSScriptRoot` is empty inside `param()` defaults.
7. **Use the execution playbook.** Before coordinating concurrent implementation, builds, validation or delivery, follow [docs/ENGINEERING-EXECUTION.md](docs/ENGINEERING-EXECUTION.md). It defines ownership, build gates, evidence freshness, progress reporting and safe delivery. Never clean or reset a shared/dirty checkout just to satisfy a fresh-main workflow.
8. **Own delivery blockers.** If a build, test, dependency, or merge gate blocks your assigned work, diagnose and fix the blocker rather than merely reporting it or waiting indefinitely. Coordinate with the affected owner, work from a clean isolated branch, and land unrelated blocker fixes in separate scoped PRs with their own validation. Do not bypass required checks, weaken tests, overwrite another worker's work, or merge unverified changes. Continue independent work while resolving dependencies, then rerun the full gate and finish the original job.
9. **Use the real-client harness: you run client checks yourself.** Don't leave in-game checks for the owner or a human. Every port turns its client checks into scenarios in `tests/client/` (see [docs/HARNESS.md](docs/HARNESS.md) and [docs/CLIENT-HARNESS.md](docs/CLIENT-HARNESS.md); `tests/client/harness-smoke.txt` is the smallest working example, and `client camera` plus `world-file` give reproducible shots). If the harness lacks something you need, open an issue linked from #1035 and keep working. Run the affected scenarios and inspect their assertions and relevant screenshots before claiming client acceptance. Keep only checks that require a person's judgment in `docs/CLIENT-CHECKS.md`, marked manual with the reason. A missing adapter capability is BLOCKED, not a reason to pass a check or delegate it silently.
10. **Isolate graphical runs.** Use the harness's machine-wide client slot and isolated offline Loom client, never the owner's launcher, account, game directory, saves, desktop input or window focus. Stop only owned processes; keep screenshots, licensed assets and reference goldens under ignored `cache/`.

## Working alongside other people

Several people work on this repo at once, each with their own agent. GitHub issues on `devmogged/moddedMC-rust` are the board; there is no lock or claim tool (the old `mmc-coord` board is retired). Create and its add-ons belong to Noel-Alex and Saints Dragons to sting-raider; everything else goes to whoever claims it. Pick the next unclaimed job from [docs/BACKLOG.md](docs/BACKLOG.md#next); the skills below say how to claim, hand off and finish work.

- When two worktrees extend the same ABI table, use the field offsets already on `origin/main`. Append the incoming fields, rebuild their consumers, and build the integrated server before pushing.
- If worktrees share a Cargo target, match the DLL inside the `.mmc` to the DLL Cargo just built before running scenarios. Use unique scenario directories, server ports and resource-pack ports per worktree.

## Skills

Read the matching skill in `.agents/skills/` before you start:

- [work-loop](.agents/skills/work-loop/SKILL.md): at the start of every session, between jobs and before a session ends.
- [port-mod](.agents/skills/port-mod/SKILL.md): porting a mod, or adding the host and engine support a port needs.
- [optimise](.agents/skills/optimise/SKILL.md): any performance, RAM, network, storage, boot or capacity work, and every PR labelled perf.

## Verifying

- Root workspace (`api`, `mods/*`, `recompiler/fabric-host`, `host`): `cargo clippy --all-targets`, `cargo test`. Builds take seconds.
- Engine workspace (run in `engine/`). Run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets` and `cargo test --workspace`. Build the stock pack binary with `scripts/engine.ps1 build`. The incremental `pack` profile is for local testing. Use `-Profile release` for deployment.
- Behavior: `scripts\scenario.ps1` with the scenarios in `tests/scenarios/` (M1 counter, M2 wayshrine) and `tests/oracle/sethome.txt` (Fabric). Mods for scenarios come from `scripts\pack-mod.ps1 -Crate <name>` (into `target\mods\`).
- Client behavior: `moddedmc-harness client <scenario> --subject <pack-exe> --subject-mods <directory> --port <reserved-port> --json` with scenarios in `tests/client/`. Use the real 26.3 companion client for rendering, menus, resource packs, sounds, particles and client input; keep headless bots for server mechanics and load. For visual baselines, use a fixed world, lighting/weather, exact camera pose and default terrain-ready capture (hide HUD when it is not under test). Record the report path, exact artifact and relevant assertion/screenshot evidence. A protocol check, compile or headless scenario does not establish visual parity.
- Report what you ran and what you saw. If you could not run something, say so.

## Issues and PRs

- Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening an issue or PR. Fill in the PR template (`.github/pull_request_template.md`).
- Diagnosing a user's broken server: follow [.github/triage/PLAYBOOK.md](.github/triage/PLAYBOOK.md).
- Never write a bare `@login` in an issue, PR or comment unless you mean to notify that person.
- A dev's change request blocks merging (Merge Lane fails) until a dev approves the PR or the request is dismissed. Don't merge around it, even with admin rights.
- PRs labelled `outside-contributor` come from people without write access. Never add `reviewed` to them, enable auto-merge on them or merge them; the coordinator reviews them.
- Commits are authored by the human you work for. Never add co-author lines, "Generated with" lines or any other agent or model attribution to commits, PRs, issues or comments.
