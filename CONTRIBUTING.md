# Contributing

[Search issues](https://github.com/devmogged/moddedMC-rust/issues) and [open PRs](https://github.com/devmogged/moddedMC-rust/pulls) first. If someone is working on the same problem, test their change and share your results. Report security issues [privately](.github/SECURITY.md).

- **Bugs** — Use the bug form. Include the build, mod versions, steps to reproduce, expected and actual behavior, and relevant logs. For conversion failures, identify the exact Fabric JAR.
- **Proposals** — Open an Idea and wait for maintainer approval before adding features, ABI functions, dependencies, engine features or changing the architecture or `.mmc` format.
- **Fixes** — Keep each PR to one problem. Include the tests, scripts and documentation the fix needs. Submit unrelated cleanup separately.

## Setup

Follow [Build from source](README.md#build-from-source) for the Windows setup and smoke test. The repo pins Rust in [rust-toolchain.toml](rust-toolchain.toml). See the [Fabric converter](recompiler/README.md) for its JDK, Gradle and Clang requirements.

## Project rules

- Read the [architecture](docs/ARCHITECTURE.md) and [ABI](docs/MOD-ABI.md) before changing the host, API or a mod. [Ports](docs/PORTS.md) ship independently as `.mmc` files. Keep Pumpkin dependencies out of `api/`, `mods/` and `recompiler/fabric-host`.
- Preserve existing field offsets. Append fields to `HostApi` or `ModApi` in `api/src/abi.rs`, update the ABI reference and run `python scripts/abi-index.py`. Breaking changes require approval and an `ABI_VERSION` bump. Use named, versioned interfaces for generic engine operations.
- Keep panics from crossing the C boundary. Explain each unsafe block with a `// SAFETY:` comment. Mark known limits with `shortcut: <limit>, <when to upgrade>`.
- Make generic Pumpkin changes in `engine/pumpkin`. Push the engine branch and open its PR against [mmc-engine](https://github.com/devmogged/mmc-engine) on `moddedmc` before updating the submodule pointer here.
- Keep game files, downloaded mods, restricted assets and test captures out of Git. Use ignored `cache/`. Contributions follow the license of the files changed. Check the [root workspace](Cargo.toml), [engine](engine/Cargo.toml) and each port’s manifest and notices.

## Verify your change

Use `.\scripts\check.ps1 -Changed` locally for root formatting, strict Clippy and tests. For host or engine changes, also run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets` and `cargo test --workspace` in `engine/`. For the desktop app, run `npm run check` in `app/`, and `cargo clippy --all-targets` and `cargo test` in `app/src-tauri/`. CI runs these on Windows when `app/` changes.

| Change | Evidence to include |
| --- | --- |
| Logic | A regression test that fails before the fix and passes after it. |
| Gameplay | A [scenario](tests/scenarios/) run with `.\scripts\scenario.ps1` and relevant log lines. |
| Client or port | Run affected [real-client scenarios](tests/client/) using the [isolated client](docs/CLIENT-HARNESS.md). Report assertions and what you saw in the screenshots. |
| Performance | Before and after numbers from [benchmarks](tests/bench/) or `.\scripts\boot-measure.ps1` on the same machine in the same session. |
| Fabric compatibility | Run the same [oracle](tests/oracle/) on Fabric and moddedMC. |

Use the harness’s single graphical slot and isolated offline profile. Leave the owner’s launcher, account, saves and desktop input alone. Stop only processes you started, by recorded PID.

## Open a pull request

Use the [template](.github/pull_request_template.md) and a scoped title such as `fix(host): preserve counter state after restart`. Link the issue and any approval. Include exact commands, results and skipped checks. Attach screenshots or video to the PR. Review and take responsibility for every line, including assisted work. Use your own name without agent attribution or co-author lines.

Keep at most three PRs open. Resolve conflicts promptly. Inactive conflicting PRs may close after seven days. The required **Check** runs applicable jobs. Outside contributions need maintainer review of the current head. Be kind, respond to feedback and avoid repeated pings.
