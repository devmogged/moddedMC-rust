# Contributing

moddedMC-rust is a small experimental project with a clear goal: modded Minecraft on a fast, light Rust server, where installing a mod is "drop a file in `mods/`". We like contributors. Every PR gets reviewed, and one that follows the rules below and works gets merged. Read this first so yours is one of them.

## What helps most

- **Bug reports with a reproduction.** A crash, a regression, a mod that misbehaves, a real performance problem. Use the bug report form.
- **Bug fixes.** One problem per PR, with proof (see below).
- **Mods.** New Rust mods in `mods/` that exercise the mod API, and reports of Fabric JARs that fail to convert (name the mod and version, attach the server log).
- **Duplicates and dead ends.** Link duplicates to the original. If an open issue no longer happens on `main`, say so and give the commit.

A +1 on an existing PR is always better than another PR. Search open issues and PRs before you start. If one covers your problem, test it and comment with what you saw.

## Ask first

Open an issue with the **Idea** form and wait for a yes before you write code for:

- New features or new ABI functions
- Changes to the mod ABI (`api/src/abi.rs`) or the `.mmc` format
- Engine changes beyond bug fixes (commits in `devmogged/mmc-engine`)
- Architecture changes (new crates, new runtimes, new loaders, new platforms)
- New dependencies

Unrequested PRs of this kind are closed, however good the code is.

## Rules for a PR

**Fix one problem.** Include every change that fix needs: API, host, mods, scripts, tests and docs. Cleanup, refactors and a second fix go in their own PRs.

**Bring evidence.** Give the reproduction, commands run and observed results. Show before/after for behavior or performance changes. Attach screenshots or videos to the PR; never commit them. "Tests pass" is not evidence. Depending on the change:

- Logic bugs: a failing test first (in the existing test module where one fits), then the fix.
- Gameplay or server behavior: a scenario under `tests/scenarios/` that fails before and passes after, run with `scripts\scenario.ps1`. Paste the relevant log lines.
- Client behavior: a real-client scenario under `tests/client/` using the isolated 26.3 client. Test resource-pack loading, actual model/renderer resolution, animation, menus, input, sounds and particles as applicable. Include the report and relevant screenshot observations; protocol-only checks do not prove visual parity. See [docs/HARNESS.md](docs/HARNESS.md) and [docs/CLIENT-HARNESS.md](docs/CLIENT-HARNESS.md).
- Performance: before and after numbers from `tests/bench/` or `scripts\boot-measure.ps1`, on the same machine in the same session.
- Fabric compatibility: the oracle (`tests/oracle/`) passing on both a real Fabric server and ours.

**Own every line.** Code written with a coding agent is welcome, but you are responsible for all of it: read it, run it, and be ready to explain it. Commits and PRs carry your name only; no co-author or "generated with" lines.

**Keep it small and current.** You can have 3 open PRs; a fourth is closed. A PR that conflicts with `main` and sees no activity for 7 days is closed.

**Use a plain title** that says what changed for a user, e.g. `fix(host): broken counters no longer drop their state`.

## Project rules

- **Engine changes are commits in `devmogged/mmc-engine`** (branch `moddedmc`, checked out at `engine/pumpkin`). Commit and push there and open engine PRs there (base `moddedmc`); the old `devmogged/Pumpkin` fork is retired. Then update the submodule pointer here. We merge upstream Pumpkin often, so keep engine changes small, generic and in the Pumpkin style, and put big new systems in new crates.
- **The mod ABI is a promise.** Mods built today must load on tomorrow's server. In `api/src/abi.rs`: append new fields to the end of `HostApi` and `ModApi`, never reorder, remove or change existing ones. A breaking change bumps `ABI_VERSION` and needs a maintainer's yes first. Update [docs/MOD-ABI.md](docs/MOD-ABI.md) in the same PR.
- **Drop-in mods stay outside the server build.** Crates in `api/`, `mods/` and `recompiler/fabric-host` must not depend on Pumpkin crates. Everything they need goes through the ABI.
- **All ports use named ABI interfaces.** Add generic engine hooks in the fork and expose them through versioned C tables in the host. Ports stay in the root workspace and ship as `.mmc`. See [docs/PORTS.md](docs/PORTS.md).
- **No panics across the boundary.** Host functions must not unwind into a mod, and SDK callbacks catch panics before returning to the server.
- **Unsafe code needs a `// SAFETY:` comment** saying why it is sound. The engine workspace's lints enforce this; follow it everywhere.
- **No copyrighted game files in git.** Minecraft jars, Mojang assets and downloaded mod jars stay in the ignored `cache/`.
- **Client test isolation.** Use the harness's single graphical slot, offline test username and isolated game directory. Never touch the owner's launcher, account, saves or focus. Keep screenshots and reference goldens under ignored `cache/`, not in commits.
- **Mark shortcuts.** A known limit gets a code comment `shortcut: <the limit>, <when to upgrade>`.
- **Licenses.** `engine/` and `patches/` are GPL-3.0 (Pumpkin's license). The SDK and most other crates are MIT OR Apache-2.0. Chunky retains its GPL-3.0-only license from the engine workspace. By contributing you agree your contribution is licensed under the license of the files it changes.

## Setup

Windows with PowerShell is the tested platform. You need Rust (the version in `rust-toolchain.toml`), git, and for the Fabric converter a JDK 25, Gradle and LLVM clang (see [recompiler/README.md](recompiler/README.md)).

```powershell
git submodule update --init
$env:PUMPKIN_MINECRAFT_SERVER_JAR = "<path to the 26.3 server.jar>"   # Pumpkin's build reads vanilla data from it
scripts\engine.ps1 build                    # the server and the test client (pack profile; -Profile release to deploy)
scripts\pack-mod.ps1 -Crate counter         # build a mod -> target\mods\counter.mmc
scripts\scenario.ps1 -Scenario tests\scenarios\m1-counter.txt -RunDir run\m1 -Fresh
```

Before you push:

- `scripts\check.ps1`, the root CI gate (rustfmt, Clippy with warnings denied and tests); locally use `-Changed`.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets` and `cargo test --workspace` in `engine/` if you touched the host or the engine.
- The scenarios your change can affect.
- For each port, convert client checks into scenarios and run the affected ones with `moddedmc-harness client <scenario> --subject <pack-exe> --subject-mods <directory> --port <reserved-port> --json`. Only checks that genuinely require human judgment remain in [docs/CLIENT-CHECKS.md](docs/CLIENT-CHECKS.md), explicitly marked manual with a reason. Missing automation is BLOCKED; record the limitation and follow up instead of treating it as PASS.

Only stop processes you started, by the PID you captured when you started them. Never kill servers or agents by name: other servers may be running on the same machine.

## How issues and PRs are handled

Automation does the bookkeeping, so maintainers can spend their time on review:

- **Labels.** Issues get `needs-triage`; PRs get `area:*`, `abi` for ABI changes and `size:*` from changed lines (lock/generated files excluded, tests excluded in mixed PRs). The test-delta comment reports tests added/removed; deleting tests to pass CI gets a PR rejected. Labels live in `.github/workflows/labels.yml`.
- **Opt-in checks.** `preview` builds downloadable Windows server and mods; `perf` also compares boot time against main. Only maintainers may apply `agent-context-increase` when AGENTS.md, skills or required docs grow.
- **Ideas.** An `idea` issue becomes `accepted` when a maintainer agrees; only then is a PR for it welcome.
- **Needs more info.** An issue labeled `needs more info` is closed 7 days later if the reporter does not answer. Answer and it is reopened.
- **PR limits.** Authors outside [.github/TRIAGE_EXEMPTIONS.td](.github/TRIAGE_EXEMPTIONS.td) can have 3 open PRs; a fourth is closed. A PR that conflicts with `main` gets `needs-rebase` and is closed after 7 days without activity. These run in dry-run mode until the repository variable `PR_LIMITS_ENFORCE` is `true`.
- **CI.** `Check` is the sole required check; jobs a PR cannot affect are skipped. Use the merge queue, or auto-merge with merge commits (`gh pr merge --auto --merge`) when no queue is configured. Reproduce Windows-only failures with the Windows Tests workflow.
- **Triage with an agent.** [.github/triage/PLAYBOOK.md](.github/triage/PLAYBOOK.md) tells a coding agent how to diagnose a broken server and write a good issue. Point your agent at it.

- **Reviews.** A maintainer reviews the current head of every PR from someone outside the team (Merge Lane holds it with `outside-contributor` until then). A good PR is approved and merged; one that needs work gets a specific comment saying what to change. Push the fix and it is reviewed again. Requesting a review is welcome, and pinging is not needed. Each push clears the approval, so don't merge `main` into your branch unless it conflicts.

## Conduct and bans

Be kind and specific. If you spam the project with automation, or make maintainers' lives harder (repeated pings, fights over a closed PR, second accounts to get around a limit), you will be blocked.

## Security

Report security problems privately: see [SECURITY.md](.github/SECURITY.md). Do not open a public issue for them.
